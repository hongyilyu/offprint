//! Polling subscribed feeds: one fetch per feed URL however many accounts subscribe to it, with
//! conditional requests, backoff after failures, and one poller at a time across every process.

pub mod child;
mod html;
pub mod icons;
pub mod outbound;
pub mod parse;
mod repair;

use std::convert::Infallible;
use std::time::{Duration, Instant};

use laravel::db::{self, Transaction, col};
use laravel::prelude::*;
use laravel::task;
use laravel::time::{Span, Timestamp};
use serde::Serialize;
use url::Url;

use self::outbound::{Fetched, MAX_BODY_BYTES, Validators};
use self::parse::{ParsedEntry, ParsedFeed};
use crate::actions::subscriptions::Listing;
use crate::models::{Enclosure, FailureKind, Feed};

/// The most feeds one poll refreshes.
const BATCH_SIZE: usize = 50;
const CONCURRENT_FETCHES: usize = 8;
/// How long a request waits for the refreshes it asked for. A fetch and a parse may each take longer, and
/// the refreshes under way then finish after the answer.
pub const REQUEST_REFRESH_SECONDS: u64 = 10;
/// The key of the advisory lock that lets one process at a time poll. Its bytes spell `offprint`.
pub const POLLER_LOCK: i64 = 0x6f66_6670_7269_6e74;
/// The most bytes one INSERT's rows carry, counting their entries' text and files' JSON and their
/// placeholders, fixed widths and framing, unless a single entry holds more. Each pooled connection keeps
/// buffers as large as the largest statement it has sent for as long as it stays open.
const INSERT_BYTES: usize = 256 * 1024;
/// What a row adds to an INSERT beside its entry's text and files, rounded up from 180 bytes: its 9
/// placeholders in the SQL text, at most 65 bytes, its fixed-width values, 25, and for each of its values
/// the 4-byte length and 2-byte format code tokio-postgres writes in Bind and the 4-byte type in Parse, 90.
/// So the byte bound alone holds an INSERT to 1,024 rows, and their 9,216 bind parameters to well under
/// PostgreSQL's 65,535.
const ROW_BYTES: usize = 256;
const _: () = assert!(INSERT_BYTES / ROW_BYTES * 9 <= 65_535);
const MAX_ERROR_CHARS: usize = 500;

/// Where a feed's polling stands, as a reader shows it beside the feed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    /// No refresh has ended yet.
    Waiting,
    /// The last refresh failed, for a reason in words fit to show any subscriber. The poller tries again
    /// from `retry_at`.
    Failing {
        error: String,
        retry_at: Timestamp,
        failures: i32,
    },
    /// The last refresh succeeded.
    Fetched { at: Timestamp },
}

impl Status {
    pub fn of(listing: &Listing) -> Self {
        match (listing.failure_kind, listing.last_fetched_at) {
            (Some(kind), _) => Self::Failing {
                error: sentence(kind),
                retry_at: listing.next_fetch_at,
                failures: listing.failure_count,
            },
            (None, None) => Self::Waiting,
            (None, Some(at)) => Self::Fetched { at },
        }
    }
}

/// A kind of failure in the fixed words a reader is told, which never repeat the network's or the
/// publisher's, such as a resolver naming a host only the server can see.
fn sentence(kind: FailureKind) -> String {
    match kind {
        FailureKind::PrivateHost => "the URL isn't a public http or https URL".to_owned(),
        FailureKind::Status(status) => format!("the server answered {status}"),
        FailureKind::TooLarge => format!("the response is larger than {} MiB", MAX_BODY_BYTES >> 20),
        FailureKind::TimedOut => "the server took too long to answer".to_owned(),
        FailureKind::Unreachable => "the server couldn't be reached".to_owned(),
        FailureKind::NotAFeed => "the response isn't a feed".to_owned(),
        FailureKind::ParseFailed => "the feed couldn't be parsed".to_owned(),
        FailureKind::NotStored => "the feed couldn't be stored".to_owned(),
    }
}

/// Why a refresh failed: the kind a reader is told, and the reason `last_error` keeps for the operator.
#[derive(Debug)]
pub struct Failure {
    pub kind: FailureKind,
    pub reason: String,
}

impl Failure {
    /// A failure whose reason is the reader's sentence for its kind, with nothing more to say.
    fn of(kind: FailureKind) -> Self {
        Self {
            kind,
            reason: sentence(kind),
        }
    }
}

/// The server's poller tick. Its log line names no feed, because a feed's URL can carry its
/// subscriber's credentials.
pub async fn poll() -> laravel::Result<()> {
    let started = Instant::now();
    let Some(refreshed) = refresh_due_feeds().await? else {
        return Ok(());
    };

    if !refreshed.is_empty() {
        let failed = refreshed.iter().filter(|result| result.is_err()).count();
        tracing::info!(
            feeds = refreshed.len(),
            failed,
            duration_ms = started.elapsed().as_millis() as u64,
            "Polled due feeds"
        );
    }

    Ok(())
}

/// Refresh a batch of feeds that at least one account subscribes to and that are due, earliest first, or
/// `None` when another process is polling. It returns only once every fetch in the batch has finished, so
/// the next tick never overlaps a slow one.
pub async fn refresh_due_feeds() -> laravel::Result<Option<Vec<Result<(), Failure>>>> {
    // A transaction-level lock ends with its transaction, and dropping an uncommitted transaction discards
    // its connection, so a tick that fails or panics can't hand a held lock back to the pool. The
    // transaction is on a connection of its own, so the refreshes commit independently of it.
    let mut lock = db::default_connection()?.outside_transaction().begin().await?;
    let acquired = db::query!(lock, "SELECT pg_try_advisory_xact_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    if acquired != Some(true) {
        lock.rollback().await?;
        return Ok(None);
    }

    let now = laravel::now().timestamp();
    let subscribed = db::exists(db::table("subscriptions").filter(col("subscriptions.feed_id").eq(col("feeds.id"))));
    let due = Feed::query()
        .filter(Feed::next_fetch_at.le(now))
        .filter(subscribed)
        .order_by(Feed::next_fetch_at)
        .order_by(Feed::id)
        .limit(BATCH_SIZE as u64)
        .get()
        .await?;

    let Ok(refreshed) = task::map(due, CONCURRENT_FETCHES, async |feed| {
        Ok::<_, Infallible>(refresh(feed).await)
    })
    .await;
    lock.rollback().await?;

    Ok(Some(refreshed))
}

/// Refresh these feeds while a request waits, at most `REQUEST_REFRESH_SECONDS`: for the first subscriber of a
/// feed, so its first sync finds the feed's entries, or for a reader refreshing a feed, a folder or every feed.
/// The longest due go first, `CONCURRENT_FETCHES` at a time, and none starts once the wait is over: those under
/// way finish after the answer, and the rest are made due for the next poll. It answers the kinds of failure the
/// refreshes ended with when every one ended within the wait, and none otherwise or when the feeds can't be read.
pub async fn refresh_in_request(feed_ids: &[i64]) -> laravel::Result<Vec<FailureKind>> {
    let wait = Duration::from_secs(REQUEST_REFRESH_SECONDS);
    // The application's clock stands still in tests, and the request's wait runs on real time...
    let started = Instant::now();
    let feed_ids = feed_ids.to_vec();
    // A task of its own, so the request ending first can't cut the refreshes short. Nothing awaits it past the wait,
    // so it reports its own error...
    let refreshes = task::spawn(async move {
        let feeds = match Feed::query()
            .filter(Feed::id.is_in(feed_ids))
            .order_by(Feed::next_fetch_at)
            .order_by(Feed::id)
            .get()
            .await
        {
            Ok(feeds) => feeds,
            Err(error) => {
                laravel::report(error);
                return Vec::new();
            }
        };

        let Ok(failures) = task::map(feeds, CONCURRENT_FETCHES, |feed| {
            let reached = started.elapsed() < wait;
            async move {
                if !reached {
                    make_due(&feed).await;
                    return Ok::<_, Infallible>(None);
                }

                Ok(refresh(feed).await.err().map(|failure| failure.kind))
            }
        })
        .await;

        failures.into_iter().flatten().collect()
    });

    match task::timeout(wait, refreshes).await {
        Ok(finished) => Ok(finished?),
        Err(_) => Ok(Vec::new()),
    }
}

/// Make a feed the wait never reached due now. The update matches the `next_fetch_at` the request loaded, so a
/// refresh since then keeps its newer interval or backoff, and a feed already due is left alone.
async fn make_due(feed: &Feed) {
    let now = laravel::now().timestamp();
    let made_due = db::query!(
        "UPDATE feeds SET next_fetch_at = {now}
         WHERE id = {feed.id} AND next_fetch_at = {feed.next_fetch_at} AND next_fetch_at > {now}"
    )
    .update()
    .await;
    if let Err(error) = made_due {
        laravel::report(error);
    }
}

/// Fetch one feed and store what changed, or back it off, record why it couldn't be and log a warning
/// saying so. A failure is its answer, not an error, so one feed can't end the batch it's in.
pub async fn refresh(feed: Feed) -> Result<(), Failure> {
    let result = fetch_and_store(&feed).await.map_err(|failure| Failure {
        reason: last_error(&failure.reason),
        ..failure
    });
    if let Err(failure) = &result {
        // The id, not the URL, which can hold a password...
        tracing::warn!(
            feed.id = feed.id,
            reason = failure.reason.as_str(),
            "Feed refresh failed"
        );
        if let Err(error) = failed(&feed, failure).await {
            laravel::report(error);
        }
    }

    result
}

async fn fetch_and_store(feed: &Feed) -> Result<(), Failure> {
    let feed_url = Url::parse(&feed.url).map_err(|_| Failure::of(FailureKind::PrivateHost))?;
    let validators = Validators {
        etag: feed.etag.clone(),
        last_modified: feed.last_modified.clone(),
    };

    let (parsed, modified, validators) = match outbound::fetch(&feed_url, &validators).await? {
        Fetched::NotModified => (ParsedFeed::default(), false, validators),
        Fetched::Feed {
            body,
            fetched_from,
            validators,
        } => (
            child::parse(&body, &fetched_from, laravel::now().timestamp()).await?,
            true,
            validators,
        ),
    };

    store(feed.id, &parsed, modified, &validators).await.map_err(not_stored)
}

fn not_stored(error: laravel::Error) -> Failure {
    laravel::report(error);
    Failure::of(FailureKind::NotStored)
}

/// A failure's reason as `last_error` keeps it. Part of it can be the publisher's text, such as a JSON
/// Feed's `version`, so it loses every control character, which could move an operator's terminal
/// or be a NUL, which PostgreSQL refuses, and is cut to a readable length.
fn last_error(reason: &str) -> String {
    reason
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_ERROR_CHARS)
        .collect()
}

struct EntryRow<'a> {
    feed_id: i64,
    source_item_key: &'a str,
    url: Option<&'a str>,
    title: &'a str,
    author: Option<&'a str>,
    content_html: &'a str,
    published_at: Option<Timestamp>,
    enclosures: &'a [Enclosure],
    first_seen_at: Timestamp,
}

/// Insert new entries oldest first and update replayed ones only where they changed, so an entry
/// keeps its id, its arrival time and every account's state for it. A `304` (`modified` is false)
/// stores no entries and keeps the declared icon and the validators the feed has now, which need not
/// be the ones it was asked with. Unlike its title and site URL, the icon a feed declares is replaced
/// by every modified document, even with none, so an icon the feed dropped isn't kept.
///
/// A document in which the feed starts declaring an icon makes the feed's icon due, so the icon tick
/// looks at it at the feed's turn and not at its next re-check, which can be 30 days away. One that
/// declares another icon, or none any more, waits for that re-check: a publisher whose icon URL
/// differs in every document would otherwise set how often offprint checks.
async fn store(feed_id: i64, parsed: &ParsedFeed, modified: bool, validators: &Validators) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let next_fetch_at = now + refresh_interval();
    let declares_icon = parsed.icon.is_some();

    db::transaction(async |tx| {
        // The feed's row first, so two stores of one feed take turns at it. A tick and a request can fetch
        // a feed at once, their responses can list its entries in different orders, and an INSERT locks the
        // entries it meets in its own order, so stores that interleaved would deadlock and one would be lost.
        db::query!(
            tx,
            "UPDATE feeds SET title = COALESCE({parsed.title}, title), site_url = COALESCE({parsed.site_url}, site_url),
                 icon_due_at = CASE WHEN declared_icon IS NULL AND {declares_icon} THEN LEAST(icon_due_at, {now})
                                    ELSE icon_due_at END,
                 declared_icon = CASE WHEN {modified} THEN {parsed.icon} ELSE declared_icon END,
                 etag = CASE WHEN {modified} THEN {validators.etag} ELSE etag END,
                 last_modified = CASE WHEN {modified} THEN {validators.last_modified} ELSE last_modified END,
                 last_fetched_at = {now}, next_fetch_at = {next_fetch_at}, failure_count = 0, last_error = NULL,
                 failure_kind = NULL
             WHERE id = {feed_id}"
        )
        .update()
        .await?;

        let mut rest = &parsed.entries[..];
        while !rest.is_empty() {
            let (chunk, tail) = rest.split_at(insert_len(rest));
            insert(tx, &rows(feed_id, chunk, now)).await?;
            rest = tail;
        }

        Ok(())
    })
    .await
}

/// How many of `entries` the next INSERT takes: as many as fit its bound, and at least one.
fn insert_len(entries: &[ParsedEntry]) -> usize {
    let mut bytes = 0;
    let fitting = entries
        .iter()
        .take_while(|entry| {
            bytes += ROW_BYTES + entry.stored_bytes();
            bytes <= INSERT_BYTES
        })
        .count();

    fitting.max(1)
}

fn rows(feed_id: i64, entries: &[ParsedEntry], now: Timestamp) -> Vec<EntryRow<'_>> {
    entries
        .iter()
        .map(|entry| EntryRow {
            feed_id,
            source_item_key: &entry.source_item_key,
            url: entry.url.as_deref(),
            title: &entry.title,
            author: entry.author.as_deref(),
            content_html: &entry.content_html,
            published_at: entry.published_at,
            enclosures: &entry.enclosures,
            first_seen_at: now,
        })
        .collect()
}

async fn insert(tx: &mut Transaction<'_>, rows: &[EntryRow<'_>]) -> laravel::Result<()> {
    db::query!(
        tx,
        "INSERT INTO entries (feed_id, source_item_key, url, title, author, content_html, published_at, enclosures,
                              first_seen_at)
         VALUES {...rows(feed_id, source_item_key, url, title, author, content_html, published_at, enclosures,
                         first_seen_at)}
         ON CONFLICT (feed_id, source_item_key) DO UPDATE SET
             url = EXCLUDED.url, title = EXCLUDED.title, author = EXCLUDED.author,
             content_html = EXCLUDED.content_html, published_at = EXCLUDED.published_at,
             enclosures = EXCLUDED.enclosures
         WHERE (entries.url, entries.title, entries.author, entries.content_html, entries.published_at, entries.enclosures)
               IS DISTINCT FROM (EXCLUDED.url, EXCLUDED.title, EXCLUDED.author, EXCLUDED.content_html,
                                 EXCLUDED.published_at, EXCLUDED.enclosures)"
    )
    .insert()
    .await?;

    Ok(())
}

#[derive(db::FromRow)]
struct FailureState {
    failure_count: i32,
    last_fetched_at: Option<Timestamp>,
}

/// Record a feed's failure and back it off, unless another refresh has succeeded since this one started.
async fn failed(feed: &Feed, failure: &Failure) -> laravel::Result<()> {
    let now = laravel::now().timestamp();

    db::transaction(async |tx| {
        let current: Option<FailureState> = db::query!(
            tx,
            "SELECT failure_count, last_fetched_at FROM feeds WHERE id = {feed.id} FOR UPDATE"
        )
        .select_one_as()
        .await?;
        let Some(current) = current else {
            return Ok(());
        };
        if current.last_fetched_at != feed.last_fetched_at {
            return Ok(());
        }
        let failures = current.failure_count.saturating_add(1);
        let next_fetch_at = now + backoff(failures);

        db::query!(
            tx,
            "UPDATE feeds SET failure_count = {failures}, next_fetch_at = {next_fetch_at}, last_error = {failure.reason},
                 failure_kind = {failure.kind}
             WHERE id = {feed.id}"
        )
        .update()
        .await?;

        Ok(())
    })
    .await
}

/// How long a feed that answered waits for its next fetch.
fn refresh_interval() -> Span {
    30.minutes()
}

/// How long a feed waits after failing `failures` times in a row: 10 minutes, doubling each time, at
/// most a day.
pub fn backoff(failures: i32) -> Span {
    let doublings = u32::try_from(failures.saturating_sub(1)).unwrap_or(0).min(8);

    (10 * 2_i64.pow(doublings)).min(24 * 60).minutes()
}
