//! Each subscribed feed's icon, found on a tick of its own and stored as offprint's own small PNG.
//!
//! Where to look is a table of rules, and how to try a candidate is the engine: a rule only names
//! candidate URLs, and `discover` alone fetches, re-encodes and judges them.

pub mod image;
pub mod links;

use std::convert::Infallible;
use std::time::Instant;

use laravel::db;
use laravel::prelude::*;
use laravel::task;
use laravel::time::{SignedDuration, Timestamp};
use url::Url;

use self::image::Icon;
use super::{child, outbound};
use crate::models::Feed;

/// The side of a stored icon. The web sidebar draws icons at 16 CSS px, so 64 px stays sharp up to 4x.
pub const TARGET_PX: u32 = 64;
const BATCH_SIZE: i64 = 10;
const CONCURRENT_CHECKS: usize = 4;
const MAX_FETCHES: usize = 6;
/// The longest one check takes, its fetches and the icon reader's runs together.
const CHECK_TIME: SignedDuration = SignedDuration::from_secs(30);

/// A place a feed's icon may be found.
pub enum Rule {
    /// The icon the feed declares.
    Declared,
    /// `/favicon.ico` at the origin of the feed's site, or else of the feed itself.
    Favicon,
}

/// The rules a check follows, in the order it tries them. Leaving one out turns it off.
const RULES: &[Rule] = &[Rule::Declared, Rule::Favicon];

impl Rule {
    async fn candidates(&self, search: &mut Search<'_>) -> Vec<Url> {
        let feed = search.feed;
        let named = match self {
            Self::Declared => feed.declared_icon.as_deref().and_then(|icon| Url::parse(icon).ok()),
            Self::Favicon => feed
                .site_url
                .as_deref()
                .and_then(|site| Url::parse(site).ok())
                .or_else(|| Url::parse(&feed.url).ok())
                .and_then(|site| site.join("/favicon.ico").ok()),
        };

        named.into_iter().collect()
    }
}

struct Search<'a> {
    feed: &'a Feed,
    deadline: Timestamp,
    fetches_left: usize,
    tried: Vec<Url>,
}

impl Search<'_> {
    fn time_left(&self) -> SignedDuration {
        self.deadline
            .duration_since(laravel::now().timestamp())
            .max(SignedDuration::ZERO)
    }

    fn take_fetch(&mut self) -> bool {
        if self.fetches_left == 0 || self.time_left().is_zero() {
            return false;
        }
        self.fetches_left -= 1;

        true
    }
}

/// The server's icon tick: claim a batch of feeds whose icon is due, check them, and store what they
/// find. Its log line names no feed, because a feed's URL can carry its subscriber's credentials.
pub async fn refresh_due_icons() -> laravel::Result<()> {
    let started = Instant::now();
    let due = claim().await?;
    if due.is_empty() {
        return Ok(());
    }

    let Ok(checked) = task::map(due, CONCURRENT_CHECKS, async |feed| {
        Ok::<_, Infallible>(check(&feed).await)
    })
    .await;
    let feeds = checked.len();
    let found = checked.iter().filter(|check| matches!(check, Ok(true))).count();
    let failed = checked.iter().filter(|check| check.is_err()).count();
    for error in checked.into_iter().filter_map(Result::err) {
        laravel::report(error);
    }
    tracing::info!(
        feeds,
        found,
        failed,
        duration_ms = started.elapsed().as_millis() as u64,
        "Checked due feed icons"
    );

    Ok(())
}

/// Take up to `BATCH_SIZE` feeds whose icon is due, earliest first, and make each due again in 48 hours,
/// so a check that crashes or never ends can't make its feed loop. A feed is due once it has a subscriber
/// and has been fetched. Feeds another server is claiming are skipped, so no two servers check one feed.
async fn claim() -> laravel::Result<Vec<Feed>> {
    let now = laravel::now().timestamp();
    let retry_at = now + 48.hours();

    db::query!(
        "WITH due AS (
             SELECT id FROM feeds
             WHERE icon_due_at <= {now} AND last_fetched_at IS NOT NULL
                   AND EXISTS (SELECT 1 FROM subscriptions WHERE subscriptions.feed_id = feeds.id)
             ORDER BY icon_due_at, id
             LIMIT {BATCH_SIZE}
             FOR UPDATE SKIP LOCKED
         )
         UPDATE feeds SET icon_due_at = {retry_at} FROM due WHERE feeds.id = due.id
         RETURNING feeds.*"
    )
    .update_returning_all_as()
    .await
}

async fn check(feed: &Feed) -> laravel::Result<bool> {
    let icon = discover(feed, RULES).await;
    store(feed.id, icon.as_ref()).await?;

    Ok(icon.is_some())
}

/// Try the candidates each of `rules` names, in order, each URL once, and answer the first icon whose
/// source is 64 px or more on its short side, or else the one with the longest short side. A candidate
/// that can't be fetched or is refused is a miss. Once the check's fetches or time run out, it answers
/// the best icon so far.
pub async fn discover(feed: &Feed, rules: &[Rule]) -> Option<Icon> {
    let mut search = Search {
        feed,
        deadline: laravel::now().timestamp() + CHECK_TIME,
        fetches_left: MAX_FETCHES,
        tried: Vec::new(),
    };
    let mut best: Option<Icon> = None;

    for rule in rules {
        for candidate in rule.candidates(&mut search).await {
            if search.tried.contains(&candidate) {
                continue;
            }
            if !search.take_fetch() {
                return best;
            }
            search.tried.push(candidate.clone());
            let Some(icon) = attempt(&candidate, &search).await else {
                continue;
            };

            if short_side(&icon) >= TARGET_PX {
                return Some(icon);
            }
            if best.as_ref().is_none_or(|kept| short_side(&icon) > short_side(kept)) {
                best = Some(icon);
            }
        }
    }

    best
}

async fn attempt(url: &Url, search: &Search<'_>) -> Option<Icon> {
    let body = outbound::get_image(url, search.time_left()).await.ok()?;

    task::timeout(search.time_left(), child::icon(&body)).await.ok()?.ok()
}

fn short_side(icon: &Icon) -> u32 {
    icon.width.min(icon.height)
}

/// Store the icon a check found, and make the feed due again in 30 days when it has an icon, from this
/// check or an earlier one. A feed with none keeps the 48 hours its claim gave it, and a check that found
/// nothing leaves a stored icon as it is.
async fn store(feed_id: i64, icon: Option<&Icon>) -> laravel::Result<()> {
    if let Some(icon) = icon {
        db::query!(
            "INSERT INTO feed_icons (feed_id, png) VALUES ({feed_id}, {icon.png})
             ON CONFLICT (feed_id) DO UPDATE SET png = EXCLUDED.png"
        )
        .insert()
        .await?;
    }

    let recheck_at = laravel::now().timestamp() + (30 * 24).hours();
    db::query!(
        "UPDATE feeds SET icon_due_at = {recheck_at}
         WHERE id = {feed_id} AND EXISTS (SELECT 1 FROM feed_icons WHERE feed_id = {feed_id})"
    )
    .update()
    .await?;

    Ok(())
}
