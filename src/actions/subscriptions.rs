use std::collections::HashSet;

use laravel::db;
use laravel::prelude::*;
use laravel::time::{Span, Timestamp};
use url::Url;

use crate::actions::feeds::{self, InRequest, Polling, outbound};
use crate::actions::folders::{self, FolderName};
use crate::actions::{DEADLOCK_ATTEMPTS, sql_text};
use crate::models::{FailureKind, Feed, Subscription};

/// One of the account's subscriptions, with its feed's polling state.
#[derive(Debug, db::FromRow)]
pub struct Listing {
    pub feed_id: i64,
    pub title: String,
    pub url: String,
    pub site_url: Option<String>,
    pub folder: Option<String>,
    pub last_fetched_at: Option<Timestamp>,
    pub next_fetch_at: Timestamp,
    pub refresh_requested_at: Option<Timestamp>,
    pub last_refresh_at: Option<Timestamp>,
    pub failure_kind: Option<FailureKind>,
    pub failing_since: Option<Timestamp>,
}

impl Listing {
    pub fn polling(&self) -> Polling {
        Polling {
            last_fetched_at: self.last_fetched_at,
            next_fetch_at: self.next_fetch_at,
            refresh_requested_at: self.refresh_requested_at,
            last_refresh_at: self.last_refresh_at,
            failure_kind: self.failure_kind,
            failing_since: self.failing_since,
        }
    }
}

pub async fn list(user_id: i64) -> laravel::Result<Vec<Listing>> {
    listings(user_id, None).await
}

/// The account's subscription to one feed, as [`list`] lists it.
pub async fn find(user_id: i64, feed_id: i64) -> laravel::Result<Option<Listing>> {
    Ok(listings(user_id, Some(feed_id)).await?.pop())
}

async fn listings(user_id: i64, feed_id: Option<i64>) -> laravel::Result<Vec<Listing>> {
    db::query!(
        "SELECT s.feed_id, COALESCE(s.title, f.title) AS title, f.url, f.site_url, fo.name AS folder,
                f.last_fetched_at, f.next_fetch_at, f.refresh_requested_at, f.last_refresh_at, f.failure_kind,
                f.failing_since
         FROM subscriptions s
         JOIN feeds f ON f.id = s.feed_id
         LEFT JOIN folders fo ON fo.id = s.folder_id
         WHERE s.user_id = {user_id} AND ({feed_id}::bigint IS NULL OR s.feed_id = {feed_id})
         ORDER BY fo.name NULLS FIRST, COALESCE(s.title, f.title), s.feed_id"
    )
    .select_as()
    .await
}

/// A URL an account may subscribe to: a public `http` or `https` URL with no NUL, short enough for the
/// unique index on `feeds.url`. Only trimming normalizes it, so the full URL, query string included,
/// names the shared feed.
#[derive(Debug, PartialEq, Eq)]
pub struct FeedUrl(String);

impl FeedUrl {
    pub fn parse(raw: &str) -> Option<Self> {
        let url = sql_text(raw.trim()).filter(|url| url.len() <= Feed::MAX_URL_BYTES)?;
        outbound::check(&Url::parse(url).ok()?).ok()?;

        Some(Self(url.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The account's subscription to a feed, as quickadd and the browser's add report it.
#[derive(Debug)]
pub struct Subscribed {
    pub feed_id: i64,
    pub title: String,
}

/// Subscribe the account to the feed at `url`, unfiled, for a person adding one feed, and fetch a feed
/// no account reads yet during the request when it can be, so the answer names it by its own title and
/// the account's first sync finds its entries. A feed the request can't fetch, within the account's
/// in-request fetches, stays due for the next tick. Quickadd adds a feed this way, the browser through
/// [`add`]; an OPML import, of up to 1,000 feeds, only subscribes.
pub async fn quickadd(user_id: i64, url: &FeedUrl) -> laravel::Result<Subscribed> {
    let (feed_id, new_feed) = shared_feed(url.as_str()).await?;
    let mut subscribed = subscribe_to(user_id, feed_id, None, None).await?;
    if new_feed {
        match feeds::refresh_in_request(user_id, feed_id).await {
            Ok(InRequest::Fetched) => subscribed.title = title(user_id, feed_id).await?,
            Ok(_) => {}
            Err(error) => laravel::report(error),
        }
    }

    Ok(subscribed)
}

/// Add the feed at `url` for a reader in the browser, filed in `folder`. Unlike [`quickadd`], it fetches a
/// feed no account reads yet before it writes anything for the account, and answers `None`, having
/// written nothing, when that fetch, or an earlier one that already answered it, found the address isn't
/// a feed. Otherwise [`subscribe_to`] makes the subscription and its folder in one transaction. A reader
/// who leaves during the fetch drops the request there, before it subscribes, so that add leaves nothing
/// for the account.
pub async fn add(user_id: i64, url: &FeedUrl, folder: Option<&FolderName>) -> laravel::Result<Option<Subscribed>> {
    let (feed_id, new_feed) = shared_feed(url.as_str()).await?;
    let mut first_fetch = None;
    if new_feed {
        match feeds::refresh_in_request(user_id, feed_id).await {
            Ok(InRequest::Failed(FailureKind::NotAFeed)) => return Ok(None),
            Ok(fetched) => first_fetch = Some(fetched),
            Err(error) => laravel::report(error),
        }
    }

    Ok(Some(subscribe_to(user_id, feed_id, folder, first_fetch).await?))
}

/// Subscribe the account to the feed at `url`, sharing the feed's row with every other account that
/// subscribes to the same URL, and file the subscription in `folder`, as [`subscribe_to`] does.
pub async fn subscribe(user_id: i64, url: &FeedUrl, folder: Option<&FolderName>) -> laravel::Result<Subscribed> {
    let (feed_id, _) = shared_feed(url.as_str()).await?;

    subscribe_to(user_id, feed_id, folder, None).await
}

/// Subscribe the account to the feed with this id and file the subscription in `folder` in the same
/// transaction. When this account is new to the feed, a feed not fetched yet is due at once, and a
/// failing one gets an extra try from the next tick, which keeps its backoff, so adding a feed again
/// can't push the next try later for every account that reads it. A feed whose `first_fetch`, the
/// request's fetch of a feed no account read, failed gets none: that refresh, or the one in the last
/// minute that answered it, was its try, and the tick tries it again on its backoff, as any failed feed.
/// Subscribing again changes nothing but the folder.
///
/// An account new to a feed that other accounts already read starts with only the feed's last week
/// unread: entries first seen before then are read for it, rather than years of backlog at its first
/// sync. A state it kept from an earlier subscription to the feed stays.
///
/// It files the subscription through [`change`], in a savepoint, so it takes `change`'s locks in
/// `change`'s order.
async fn subscribe_to(
    user_id: i64,
    feed_id: i64,
    folder: Option<&FolderName>,
    first_fetch: Option<InRequest>,
) -> laravel::Result<Subscribed> {
    let now = laravel::now().timestamp();
    let backlog_before = now - unread_backlog();

    let title = db::transaction_with_attempts(DEADLOCK_ATTEMPTS, async |_| {
        let created = db::query!(
            "INSERT INTO subscriptions (user_id, feed_id, created_at, updated_at)
             VALUES ({user_id}, {feed_id}, {now}, {now})
             ON CONFLICT (user_id, feed_id) DO NOTHING
             RETURNING id"
        )
        .insert_returning_id()
        .await?
        .is_some();
        if created {
            if !matches!(first_fetch, Some(InRequest::Failed(_))) {
                db::query!(
                    "UPDATE feeds SET refresh_requested_at = COALESCE(refresh_requested_at, {now})
                     WHERE id = {feed_id} AND failure_count > 0"
                )
                .update()
                .await?;
            }
            db::query!(
                "UPDATE feeds SET next_fetch_at = LEAST(next_fetch_at, {now})
                 WHERE id = {feed_id} AND failure_count = 0 AND last_fetched_at IS NULL"
            )
            .update()
            .await?;
            db::query!(
                "INSERT INTO entry_states (user_id, entry_id, is_read, updated_at)
                 SELECT {user_id}, id, true, {now} FROM entries
                 WHERE feed_id = {feed_id} AND first_seen_at < {backlog_before}
                 ON CONFLICT (user_id, entry_id) DO NOTHING"
            )
            .insert()
            .await?;
        }
        if let Some(name) = folder {
            let file = Change {
                leave: None,
                file: Filing::In(name),
            };
            change(user_id, &[(feed_id, Retitle::Keep)], &file).await?;
        }

        title(user_id, feed_id).await
    })
    .await?;

    Ok(Subscribed { feed_id, title })
}

/// The title the account sees for a feed: its own for its subscription, else the feed's. It starts from
/// the feed, which is never deleted, so another device unsubscribing at this moment leaves the feed's
/// own title rather than no row.
async fn title(user_id: i64, feed_id: i64) -> laravel::Result<String> {
    let title = db::query!(
        "SELECT COALESCE(s.title, f.title)
         FROM feeds f LEFT JOIN subscriptions s ON s.feed_id = f.id AND s.user_id = {user_id}
         WHERE f.id = {feed_id}"
    )
    .scalar::<String>()
    .await?;

    Ok(title.expect("feeds are never deleted"))
}

/// The id of the feed row for `url`, and whether no account reads it yet: this call inserted it, or no
/// account subscribes to it and it was never fetched, as a page that a browser subscribe was refused for
/// leaves it.
///
/// The lookup is a statement of its own because, under READ COMMITTED, a statement that waited on a
/// concurrent insert of the same URL can't see that row in its own snapshot...
async fn shared_feed(url: &str) -> laravel::Result<(i64, bool)> {
    let now = laravel::now().timestamp();

    let inserted = db::query!(
        "INSERT INTO feeds (url, title, next_fetch_at, created_at, updated_at)
         VALUES ({url}, {url}, {now}, {now}, {now})
         ON CONFLICT (url) DO NOTHING
         RETURNING id"
    )
    .insert_returning_id()
    .await?;
    if let Some(feed_id) = inserted {
        return Ok((feed_id, true));
    }

    let existing = db::query!(
        "SELECT id, last_fetched_at IS NULL AND NOT EXISTS (SELECT 1 FROM subscriptions s WHERE s.feed_id = feeds.id)
         FROM feeds WHERE url = {url}"
    )
    .select_as::<(i64, bool)>()
    .await?
    .pop();

    Ok(existing.expect("a feed with this URL exists after the conflicting insert"))
}

/// How far back a new subscriber's unread entries reach.
fn unread_backlog() -> Span {
    (7 * 24).hours()
}

/// A title an account gives its subscription: trimmed, never empty, at most
/// `Subscription::MAX_TITLE_CHARS` characters, and without a NUL, which PostgreSQL refuses.
#[derive(Debug, PartialEq, Eq)]
pub struct SubscriptionTitle(String);

impl SubscriptionTitle {
    pub fn parse(raw: &str) -> Option<Self> {
        let title = sql_text(raw.trim())
            .filter(|title| !title.is_empty() && title.chars().count() <= Subscription::MAX_TITLE_CHARS)?;

        Some(Self(title.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Where a change moves subscriptions, applied in Google Reader's order: out of a folder, into a folder,
/// or both.
#[derive(Debug)]
pub struct Change<'a> {
    pub leave: Option<&'a FolderName>,
    pub file: Filing<'a>,
}

/// What a change does to a subscription's own title: keep it, drop it for the publisher's, or replace it.
#[derive(Debug, Clone, Copy)]
pub enum Retitle<'a> {
    Keep,
    Publishers,
    Own(&'a SubscriptionTitle),
}

/// Where a change files subscriptions. A subscription is in at most one folder, so filing it in one takes
/// it out of any other.
#[derive(Debug)]
pub enum Filing<'a> {
    Keep,
    Unfile,
    In(&'a FolderName),
}

/// Apply the change to the account's subscriptions to these feeds in Google Reader's order: leave a
/// folder, file them in a folder, created on demand, then retitle each as paired with it. It's
/// all or nothing: it returns `false`, changing nothing, when the account doesn't subscribe to one of
/// the feeds.
///
/// It locks the subscriptions and then the folder, the reverse of deleting a folder, so the two can
/// deadlock; PostgreSQL then aborts one, and it runs again.
pub async fn change(user_id: i64, titled: &[(i64, Retitle<'_>)], change: &Change<'_>) -> laravel::Result<bool> {
    let feed_ids: Vec<i64> = titled.iter().map(|(feed_id, _)| *feed_id).collect();
    let distinct = feed_ids.iter().collect::<HashSet<_>>().len();

    db::transaction_with_attempts(DEADLOCK_ATTEMPTS, async |_| {
        let now = laravel::now().timestamp();
        let subscribed = db::query!(
            "SELECT feed_id FROM subscriptions WHERE user_id = {user_id} AND feed_id IN ({...feed_ids}) FOR UPDATE"
        )
        .select()
        .await?;
        if subscribed.len() != distinct {
            return Ok(false);
        }

        if let Some(name) = change.leave.map(FolderName::as_str) {
            db::query!(
                "UPDATE subscriptions s SET folder_id = NULL, updated_at = {now}
                 FROM folders fo
                 WHERE s.user_id = {user_id} AND s.feed_id IN ({...feed_ids})
                   AND fo.id = s.folder_id AND fo.name = {name}"
            )
            .update()
            .await?;
        }
        match change.file {
            Filing::Keep => {}
            Filing::Unfile => file(user_id, &feed_ids, None).await?,
            Filing::In(name) => file(user_id, &feed_ids, Some(folders::find_or_create(user_id, name).await?)).await?,
        }
        for (feed_id, retitle) in titled {
            let title = match retitle {
                Retitle::Keep => continue,
                Retitle::Publishers => None,
                Retitle::Own(title) => Some(title.as_str()),
            };
            db::query!(
                "UPDATE subscriptions SET title = {title}, updated_at = {now}
                 WHERE user_id = {user_id} AND feed_id = {feed_id}"
            )
            .update()
            .await?;
        }

        Ok(true)
    })
    .await
}

async fn file(user_id: i64, feed_ids: &[i64], folder_id: Option<i64>) -> laravel::Result<()> {
    let now = laravel::now().timestamp();

    db::query!(
        "UPDATE subscriptions SET folder_id = {folder_id}, updated_at = {now}
         WHERE user_id = {user_id} AND feed_id IN ({...feed_ids})"
    )
    .update()
    .await?;

    Ok(())
}

/// Remove the account's subscriptions to these feeds, ignoring feeds it doesn't subscribe to, and return
/// how many it removed. Its read and starred states stay, so subscribing again restores them, and other
/// accounts keep the feed.
pub async fn unsubscribe(user_id: i64, feed_ids: &[i64]) -> laravel::Result<u64> {
    if feed_ids.is_empty() {
        return Ok(0);
    }

    db::query!("DELETE FROM subscriptions WHERE user_id = {user_id} AND feed_id IN ({...feed_ids})")
        .delete()
        .await
}
