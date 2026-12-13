//! Polling subscribed feeds: one fetch per feed URL however many accounts subscribe to it, with
//! conditional requests, backoff after failures, and one poller at a time across every process.

pub mod outbound;
pub mod parse;

use laravel::db::{self, Transaction};
use laravel::prelude::*;
use laravel::task;
use laravel::time::{Span, Timestamp};

use self::outbound::{Fetched, Validators};
use self::parse::{ParsedEntry, ParsedFeed};

/// How many due feeds one tick refreshes, oldest due first.
const BATCH_SIZE: i64 = 50;
const CONCURRENT_FETCHES: usize = 8;
/// The key of the advisory lock that lets one process at a time poll. Its bytes spell `offprint`.
pub const POLLER_LOCK: i64 = 0x6f66_6670_7269_6e74;
const ENTRIES_PER_INSERT: usize = 1_000;

/// A feed the poller is about to refresh.
#[derive(Debug, db::FromRow)]
struct DueFeed {
    id: i64,
    url: String,
    etag: Option<String>,
    last_modified: Option<String>,
    failure_count: i32,
}

/// Refresh a batch of due feeds that at least one account subscribes to, returning how many, or
/// `None` when another process is polling. It returns only once every fetch in the batch has
/// finished, so the next tick never overlaps a slow one.
pub async fn refresh_due_feeds() -> laravel::Result<Option<usize>> {
    let Some(lock) = poller_lock().await? else {
        return Ok(None);
    };

    let now = laravel::now().timestamp();
    let due: Vec<DueFeed> = db::query!(
        "SELECT f.id, f.url, f.etag, f.last_modified, f.failure_count
         FROM feeds f
         WHERE f.next_fetch_at <= {now} AND EXISTS (SELECT 1 FROM subscriptions s WHERE s.feed_id = f.id)
         ORDER BY f.next_fetch_at, f.id
         LIMIT {BATCH_SIZE}"
    )
    .select_as()
    .await?;
    let count = due.len();

    task::map(due, CONCURRENT_FETCHES, refresh).await?;
    lock.rollback().await?;

    Ok(Some(count))
}

/// Refresh one feed whether or not it's due or anyone subscribes to it, returning `false` when no feed
/// has the id.
pub async fn refresh_feed(feed_id: i64) -> laravel::Result<bool> {
    let feed: Option<DueFeed> =
        db::query!("SELECT id, url, etag, last_modified, failure_count FROM feeds WHERE id = {feed_id}")
            .select_one_as()
            .await?;
    let Some(feed) = feed else {
        return Ok(false);
    };
    refresh(feed).await?;

    Ok(true)
}

/// Fetch one feed and store what changed. A failed fetch, or a response that isn't a feed, backs the
/// feed off. Everything a refresh writes commits together, so one cut short leaves the feed due and
/// the next tick repeats it.
async fn refresh(feed: DueFeed) -> laravel::Result<()> {
    let DueFeed {
        id,
        url,
        etag,
        last_modified,
        failure_count,
    } = feed;

    let stored = match outbound::fetch(&url, &Validators { etag, last_modified }).await {
        Ok(Fetched::NotModified) => not_modified(id).await,
        Ok(Fetched::Feed { body, url, validators }) => {
            let now = laravel::now().timestamp();
            match task::spawn_blocking(move || parse::parse(&body, &url, now)).await? {
                Ok(parsed) => store(id, &parsed, &validators).await,
                Err(reason) => return failed(id, failure_count, &reason).await,
            }
        }
        Err(error) => return failed(id, failure_count, &error.to_string()).await,
    };
    if let Err(error) = stored {
        laravel::report(error);
        return failed(id, failure_count, "the feed couldn't be stored").await;
    }

    Ok(())
}

/// Hold the poller's advisory lock for as long as the returned transaction lives, or `None` when
/// another process holds it.
///
/// A transaction-level lock ends with its transaction, and dropping an uncommitted transaction
/// discards its connection, so a tick that fails or panics can't hand a held lock back to the pool.
/// The transaction is on a connection of its own, so the refreshes commit independently of it.
async fn poller_lock() -> laravel::Result<Option<Transaction<'static>>> {
    let mut lock = db::default_connection()?.outside_transaction().begin().await?;
    let acquired = db::query!(lock, "SELECT pg_try_advisory_xact_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?
        .expect("SELECT pg_try_advisory_xact_lock returns one row");
    if !acquired {
        lock.rollback().await?;
        return Ok(None);
    }

    Ok(Some(lock))
}

struct EntryRow<'a> {
    feed_id: i64,
    source_item_key: &'a str,
    url: Option<&'a str>,
    title: &'a str,
    author: Option<&'a str>,
    content_html: &'a str,
    published_at: Option<Timestamp>,
    first_seen_at: Timestamp,
}

/// Insert new entries oldest first and update replayed ones only where they changed, so an entry
/// keeps its id, its arrival time and every account's state for it.
async fn store(feed_id: i64, parsed: &ParsedFeed, validators: &Validators) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let next_fetch_at = now + refresh_interval();

    db::transaction(async |tx| {
        for chunk in parsed.entries.chunks(ENTRIES_PER_INSERT) {
            insert(tx, &rows(feed_id, chunk, now)).await?;
        }

        db::query!(
            tx,
            "UPDATE feeds SET title = COALESCE({parsed.title}, title), site_url = COALESCE({parsed.site_url}, site_url),
                 etag = {validators.etag}, last_modified = {validators.last_modified},
                 last_fetched_at = {now}, next_fetch_at = {next_fetch_at}, failure_count = 0, last_error = NULL,
                 updated_at = {now}
             WHERE id = {feed_id}"
        )
        .update()
        .await?;

        Ok(())
    })
    .await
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
            first_seen_at: now,
        })
        .collect()
}

async fn insert(tx: &mut Transaction<'_>, rows: &[EntryRow<'_>]) -> laravel::Result<()> {
    db::query!(
        tx,
        "INSERT INTO entries (feed_id, source_item_key, url, title, author, content_html, published_at, first_seen_at,
                              created_at, updated_at)
         VALUES {...rows(feed_id, source_item_key, url, title, author, content_html, published_at, first_seen_at,
                         first_seen_at, first_seen_at)}
         ON CONFLICT (feed_id, source_item_key) DO UPDATE SET
             url = EXCLUDED.url, title = EXCLUDED.title, author = EXCLUDED.author,
             content_html = EXCLUDED.content_html, published_at = EXCLUDED.published_at, updated_at = EXCLUDED.updated_at
         WHERE (entries.url, entries.title, entries.author, entries.content_html, entries.published_at)
               IS DISTINCT FROM (EXCLUDED.url, EXCLUDED.title, EXCLUDED.author, EXCLUDED.content_html, EXCLUDED.published_at)"
    )
    .insert()
    .await?;

    Ok(())
}

/// A `304`: the stored entries stand, and only the schedule moves.
async fn not_modified(feed_id: i64) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let next_fetch_at = now + refresh_interval();

    db::query!(
        "UPDATE feeds SET last_fetched_at = {now}, next_fetch_at = {next_fetch_at}, failure_count = 0,
             last_error = NULL, updated_at = {now}
         WHERE id = {feed_id}"
    )
    .update()
    .await?;

    Ok(())
}

async fn failed(feed_id: i64, failures: i32, reason: &str) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let failure_count = failures.saturating_add(1);
    let next_fetch_at = now + backoff(failure_count);

    db::query!(
        "UPDATE feeds SET failure_count = {failure_count}, next_fetch_at = {next_fetch_at}, last_error = {reason},
             updated_at = {now}
         WHERE id = {feed_id}"
    )
    .update()
    .await?;

    Ok(())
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
