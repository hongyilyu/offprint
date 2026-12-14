//! Polling subscribed feeds: one fetch per feed URL however many accounts subscribe to it, with
//! conditional requests, backoff after failures, and one poller at a time across every process.

pub mod child;
mod html;
pub mod outbound;
pub mod parse;
mod repair;
pub(crate) use self::repair::is_reference;

use std::convert::Infallible;
use std::time::Instant;

use laravel::db::{self, Transaction, col};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::task;
use laravel::time::{Span, Timestamp};
use serde::Serialize;
use url::Url;

use self::outbound::{FetchError, Fetched, MAX_BODY_BYTES, MAX_REDIRECTS, Validators};
use self::parse::{ParsedEntry, ParsedFeed};
use crate::models::{Enclosure, FailureKind, Feed};

/// The most feeds one poll refreshes.
pub const BATCH_SIZE: usize = 50;
const CONCURRENT_FETCHES: usize = 8;
/// How long a request waits for the refresh it asked for. A fetch and a parse may each take longer, and
/// the refresh then finishes after the answer.
const REQUEST_REFRESH_SECONDS: i64 = 10;
/// How many refreshes an account's requests may run between them a minute.
const IN_REQUEST_REFRESHES: Limit = Limit::per_minute(1);
/// Longer than any refresh runs, a 30 s fetch and a 10 s parse, so a claim older than this belongs to a
/// process that stopped.
const LONGEST_REFRESH_SECONDS: i64 = 120;
/// How long after a refresh of a feed starts or ends, or a reader asks for one, a reader may ask for another.
pub const REFRESH_NOW_AFTER_SECONDS: i64 = 60;
/// The key of the advisory lock that lets one process at a time poll. Its bytes spell `offprint`.
pub const POLLER_LOCK: i64 = 0x6f66_6670_7269_6e74;
/// The most bytes one INSERT carries, counting its SQL text, its entries' text and files' JSON, and its
/// values' fixed widths and framing, unless a single entry holds more. Each pooled connection keeps buffers
/// as large as the largest statement it has sent for as long as it stays open.
const INSERT_BYTES: usize = 256 * 1024;
/// What an INSERT carries beside its rows, rounded up: its SQL text without the rows' placeholders, 810
/// bytes, and the framing of the messages that send it.
const STATEMENT_BYTES: usize = 1024;
/// What a row adds to an INSERT beside its entry's text and files, rounded up from 241 bytes: its 11
/// placeholders in the SQL text, at most 90 bytes, its fixed-width values, 41, and for each of its values
/// the 4-byte length and 2-byte format code tokio-postgres writes in Bind and the 4-byte type in Parse, 110.
/// So the byte bound alone holds an INSERT to 1,020 rows, and their 11,220 bind parameters to well under
/// PostgreSQL's 65,535.
const ROW_BYTES: usize = 256;
const _: () = assert!((INSERT_BYTES - STATEMENT_BYTES) / ROW_BYTES * 11 <= 65_535);
const MAX_ERROR_CHARS: usize = 500;

/// Where a feed's polling stands, as a reader shows it beside the feed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    /// No refresh has started yet.
    Waiting,
    /// The feed was fetched before, and its next refresh is due or someone asked for one, so the next
    /// tick runs it.
    Queued,
    /// A refresh claimed the feed at `since` and hasn't said how it went yet. A claim older than any
    /// refresh runs reads as failing instead, since its process stopped.
    Refreshing { since: Timestamp },
    /// The last refresh failed, for a reason in words fit to show any subscriber, as every refresh has
    /// since `since`. The poller tries again from `retry_at`, and `fetched_at` is the last success, if any.
    Failing {
        error: String,
        retry_at: Timestamp,
        since: Timestamp,
        fetched_at: Option<Timestamp>,
    },
    /// The last refresh succeeded.
    Fetched { at: Timestamp },
}

/// A feed's polling columns, which say where its polling stands.
#[derive(Debug, Clone, Copy)]
pub struct Polling {
    pub last_fetched_at: Option<Timestamp>,
    pub next_fetch_at: Timestamp,
    pub refresh_requested_at: Option<Timestamp>,
    pub last_refresh_at: Option<Timestamp>,
    pub failure_kind: Option<FailureKind>,
    pub failing_since: Option<Timestamp>,
}

impl Polling {
    /// When the poller next tries the feed: on its schedule, or sooner when someone asked.
    fn next_try(&self) -> Timestamp {
        self.refresh_requested_at
            .map_or(self.next_fetch_at, |asked| asked.min(self.next_fetch_at))
    }
}

impl Status {
    pub fn of(now: Timestamp, polling: &Polling) -> Self {
        match (polling.failure_kind, polling.failing_since, polling.last_fetched_at) {
            (Some(FailureKind::Unfinished), ..)
                if let Some(since) = polling.last_refresh_at
                    && since + LONGEST_REFRESH_SECONDS.seconds() > now =>
            {
                Self::Refreshing { since }
            }
            (Some(kind), Some(since), fetched_at) => Self::Failing {
                error: sentence(kind),
                retry_at: polling.next_try(),
                since,
                fetched_at,
            },
            (_, _, None) => Self::Waiting,
            (_, _, Some(_)) if polling.next_try() <= now => Self::Queued,
            (_, _, Some(at)) => Self::Fetched { at },
        }
    }
}

/// A kind of failure in the fixed words a reader is told, which never repeat the network's or the
/// publisher's, such as a resolver naming a host only the server can see.
fn sentence(kind: FailureKind) -> String {
    const MIB: usize = 1024 * 1024;

    match kind {
        FailureKind::Unfinished => "the last refresh didn't finish".to_owned(),
        FailureKind::InvalidUrl => "the feed URL isn't a valid URL".to_owned(),
        FailureKind::NotHttp => "only http and https URLs are fetched".to_owned(),
        FailureKind::PrivateHost => "the host isn't a public address".to_owned(),
        FailureKind::TooManyRedirects => format!("more than {MAX_REDIRECTS} redirects"),
        FailureKind::Status(status) => format!("the server answered {status}"),
        FailureKind::TooLarge => format!("the response is larger than {} MiB", MAX_BODY_BYTES / MIB),
        FailureKind::TimedOut => "the server took too long to answer".to_owned(),
        FailureKind::Unreachable => "the server couldn't be reached".to_owned(),
        FailureKind::NotAFeed => "the response isn't a feed".to_owned(),
        FailureKind::ParseTimedOut => format!("the feed took more than {} seconds to parse", child::PARSE_SECONDS),
        FailureKind::ParsedTooLarge => format!("the parsed feed is larger than {} MiB", child::MAX_OUTPUT_BYTES / MIB),
        FailureKind::ParseFailed => "the feed couldn't be parsed".to_owned(),
        FailureKind::NotStored => "the feed couldn't be stored".to_owned(),
        FailureKind::Unknown => "the last refresh failed".to_owned(),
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

impl From<FetchError> for Failure {
    /// Only the network's own words say more than the sentence for their kind.
    fn from(error: FetchError) -> Self {
        match error {
            FetchError::Network(reason) => Self {
                kind: FailureKind::Unreachable,
                reason,
            },
            error => Self::of(error.kind()),
        }
    }
}

/// What one refresh did: `Err` holds why it failed, which the feed also keeps as its failure kind and
/// `last_error`.
#[derive(Debug)]
pub struct Refreshed {
    pub url: String,
    pub result: Result<(), Failure>,
}

/// The server's poller tick. Its log line names no feed, because a feed's URL can carry its
/// subscriber's credentials.
pub async fn poll() -> laravel::Result<()> {
    let started = Instant::now();
    let Some(refreshed) = refresh_due_feeds().await? else {
        return Ok(());
    };

    if !refreshed.is_empty() {
        let failed = refreshed.iter().filter(|feed| feed.result.is_err()).count();
        tracing::info!(
            feeds = refreshed.len(),
            failed,
            duration_ms = started.elapsed().as_millis() as u64,
            "Polled due feeds"
        );
    }

    Ok(())
}

/// Refresh a batch of feeds that at least one account subscribes to and that are due or someone asked
/// to refresh, earliest first, or `None` when another process is polling. It returns only once every
/// fetch in the batch has finished, so the next tick never overlaps a slow one.
pub async fn refresh_due_feeds() -> laravel::Result<Option<Vec<Refreshed>>> {
    let Some(lock) = PollerLock::take().await? else {
        return Ok(None);
    };

    let now = laravel::now().timestamp();
    let subscribed = db::exists(db::table("subscriptions").filter(col("subscriptions.feed_id").eq(col("feeds.id"))));
    let due = Feed::query()
        .filter(wanted(now))
        .filter(subscribed)
        .order_by(db::raw!("LEAST(next_fetch_at, refresh_requested_at)"))
        .order_by(Feed::id)
        .limit(BATCH_SIZE as u64)
        .get()
        .await?;

    let Ok(refreshed) = task::map(due, CONCURRENT_FETCHES, async |feed| {
        Ok::<_, Infallible>(refresh(feed).await)
    })
    .await;
    lock.release().await?;

    Ok(Some(refreshed))
}

/// Which feeds a tick refreshes, of those an account subscribes to: due ones, and ones someone asked to
/// refresh, as [`Feed::refresh_requested_at`] says.
fn wanted(now: Timestamp) -> db::Condition {
    Feed::next_fetch_at.le(now) | Feed::refresh_requested_at.is_not_null()
}

/// Refresh one feed whether or not it's due or anyone subscribes to it, or `None` when no feed has the
/// id. Holding the poller's lock keeps a tick from refreshing the same feed at the same time.
pub async fn refresh_feed(_lock: &PollerLock, feed_id: i64) -> laravel::Result<Option<Refreshed>> {
    let Some(feed) = Feed::find(feed_id).await? else {
        return Ok(None);
    };

    Ok(Some(refresh(feed).await))
}

/// How a refresh a request asked for went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InRequest {
    /// It stored what the feed holds now, or a refresh that ran in the last minute did.
    Fetched,
    /// It, or a refresh that ran in the last minute, failed with this kind of failure, which the feed
    /// records.
    Failed(FailureKind),
    /// Another refresh held the poller's lock, so none started.
    LockHeld,
    /// The account had its in-request fetch for the minute, so none started.
    OverBudget,
    /// It outlived the wait and finishes in its own task.
    TimedOut,
}

/// Refresh one feed while a request from the account waits, at most `REQUEST_REFRESH_SECONDS`: for the
/// first subscriber of a feed, so its first sync finds the feed's entries, or for a reader's "Fetch now".
///
/// An account's requests fetch at most one feed a minute between them: each refresh holds the poller's
/// lock, and a tick that finds it held skips its turn, so a burst of them would hold up every account's
/// feeds. When another refresh holds the lock none starts, and while this one holds it a tick skips its
/// turn. Only a refresh that runs spends the account's fetch for the minute.
///
/// A refresh can run between the request's asking and its taking the lock: a tick's, for a press, or
/// another account's first fetch of the same new feed. That one answered the request, so under the lock
/// the request refreshes only a feed due or asked for, one no refresh has run for in the last minute, the
/// minute "Fetch now" also waits out, or one whose last refresh is only a claim. Otherwise it answers
/// with how the last refresh went and sends nothing. A request that the feed's row answers, or whose
/// account already fetched this minute, doesn't take the lock: it spends nothing, so nothing would bound
/// a burst of them keeping a tick from the lock.
pub async fn refresh_in_request(user_id: i64, feed_id: i64) -> laravel::Result<InRequest> {
    if unanswered(feed_id).await?.is_none() {
        return last_refresh(feed_id).await;
    }
    if rate_limit::check(&in_request_budget(user_id), IN_REQUEST_REFRESHES)
        .await?
        .is_err()
    {
        return Ok(InRequest::OverBudget);
    }

    // A task of its own, so the request ending first can't cut the refresh short: one stopped after it
    // claimed its feed leaves the feed backed off instead of due...
    let refresh = task::spawn(async move {
        let Some(lock) = PollerLock::take().await? else {
            return Ok(InRequest::LockHeld);
        };
        let refreshed = refresh_unanswered(&lock, user_id, feed_id).await;
        lock.release().await?;

        refreshed
    });

    match task::timeout(REQUEST_REFRESH_SECONDS.seconds(), refresh).await {
        Ok(finished) => finished.map_err(laravel::Error::from)?,
        Err(_) => Ok(InRequest::TimedOut),
    }
}

/// Refresh the feed for a request from the account, spending the account's fetch for the minute, unless a
/// refresh already answered the request. Holding the poller's lock keeps that from changing while it looks.
pub async fn refresh_unanswered(_lock: &PollerLock, user_id: i64, feed_id: i64) -> laravel::Result<InRequest> {
    let Some(feed) = unanswered(feed_id).await? else {
        return last_refresh(feed_id).await;
    };
    if rate_limit::attempt(&in_request_budget(user_id), IN_REQUEST_REFRESHES)
        .await?
        .is_err()
    {
        return Ok(InRequest::OverBudget);
    }

    Ok(match refresh(feed).await.result {
        Ok(()) => InRequest::Fetched,
        Err(failure) => InRequest::Failed(failure.kind),
    })
}

/// The rate limiter's key for the account's in-request fetches.
fn in_request_budget(user_id: i64) -> String {
    format!("in-request-fetch:{user_id}")
}

/// The feed while no refresh has answered a request for it: it's due or asked for, or no refresh of it has
/// run in the last minute, the time "Fetch now" also waits out, or its last refresh is only a claim, which
/// says nothing of how it goes. A running refresh's claim then meets its lock.
async fn unanswered(feed_id: i64) -> laravel::Result<Option<Feed>> {
    let now = laravel::now().timestamp();
    let answers_until = now - REFRESH_NOW_AFTER_SECONDS.seconds();

    Feed::query()
        .filter(Feed::id.eq(feed_id))
        .filter(
            wanted(now)
                | Feed::last_refresh_at.is_null()
                | Feed::last_refresh_at.le(answers_until)
                | Feed::failure_kind.eq(FailureKind::Unfinished),
        )
        .first()
        .await
}

/// How the feed's last refresh went, as its row records it.
async fn last_refresh(feed_id: i64) -> laravel::Result<InRequest> {
    let feed = Feed::find(feed_id).await?.expect("feeds are never deleted");

    Ok(feed.failure_kind.map_or(InRequest::Fetched, InRequest::Failed))
}

/// What a reader's "Fetch now" did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshNow {
    /// The press was admitted, and its refresh went as it says. One that couldn't start stays asked for,
    /// so the poller's next tick runs it, unless the running tick holding the lock has the feed in its
    /// batch, not yet claimed, and then claims it and answers the press. No press is admitted once a
    /// refresh has claimed the feed, since the claim counts as a refresh in the last minute.
    Ran(InRequest),
    /// A refresh of the feed started or ended, or a reader asked for one, less than a minute ago, so the
    /// reader waits `seconds` more.
    TooSoon { seconds: i64 },
}

/// Refresh a feed now, for the account's reader who asked, unless any refresh of it, the poller's or
/// another account's, started or ended, or a reader asked for one, in the last minute.
///
/// Admitting the press records it in `refresh_requested_at` before anything runs, in one statement, so of
/// two presses at once, from any process, the second waits on the feed's row and then finds the first's
/// time. The next refresh to start clears it and answers the press: the request's own, or a tick's that
/// started first. Once that tick's refresh has ended the request answers with its outcome instead of
/// fetching again, and while it runs the request meets its lock and none starts.
pub async fn refresh_now(user_id: i64, feed_id: i64) -> laravel::Result<RefreshNow> {
    let now = laravel::now().timestamp();
    let opens = now - REFRESH_NOW_AFTER_SECONDS.seconds();
    let admitted = db::query!(
        "UPDATE feeds SET refresh_requested_at = {now}
         WHERE id = {feed_id} AND (last_refresh_at IS NULL OR last_refresh_at <= {opens})
           AND (refresh_requested_at IS NULL OR refresh_requested_at <= {opens})"
    )
    .update()
    .await?;
    if admitted == 0 {
        return too_soon(feed_id, now).await;
    }

    Ok(RefreshNow::Ran(refresh_in_request(user_id, feed_id).await?))
}

async fn too_soon(feed_id: i64, now: Timestamp) -> laravel::Result<RefreshNow> {
    let latest = db::query!("SELECT GREATEST(last_refresh_at, refresh_requested_at) FROM feeds WHERE id = {feed_id}")
        .scalar::<Option<Timestamp>>()
        .await?
        .flatten()
        .unwrap_or(now);
    let opens_at = latest + REFRESH_NOW_AFTER_SECONDS.seconds();
    let seconds = (opens_at.as_microsecond() - now.as_microsecond() + 999_999) / 1_000_000;

    Ok(RefreshNow::TooSoon {
        seconds: seconds.max(1),
    })
}

/// Fetch one feed and store what changed, or back it off, record why it couldn't be and log a warning
/// saying so. It never fails, so one feed can't end the batch it's in.
///
/// It records the refresh as failed before it starts, and finishing overwrites that. A feed whose
/// refresh kills the process then backs off like any failure, rather than staying due and crashing
/// the immediate tick of every restart.
async fn refresh(feed: Feed) -> Refreshed {
    let step = Backoff::of(&feed, laravel::now().timestamp());
    if let Err(error) = failed(feed.id, &step, &Failure::of(FailureKind::Unfinished)).await {
        laravel::report(error);
        return Refreshed {
            url: feed.url,
            result: Err(Failure {
                kind: FailureKind::Unfinished,
                reason: "the refresh couldn't start".to_owned(),
            }),
        };
    }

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
        if let Err(error) = failed(feed.id, &step, failure).await {
            laravel::report(error);
        }
    }

    Refreshed { url: feed.url, result }
}

async fn fetch_and_store(feed: &Feed) -> Result<(), Failure> {
    let feed_url = Url::parse(&feed.url).map_err(|_| FetchError::InvalidUrl)?;
    let validators = Validators {
        etag: feed.etag.clone(),
        last_modified: feed.last_modified.clone(),
    };

    let (parsed, validators) = match outbound::fetch(&feed_url, &validators).await? {
        Fetched::NotModified(validators) => (ParsedFeed::default(), validators),
        Fetched::Feed {
            body,
            charset,
            fetched_from,
            validators,
        } => (
            child::parse(
                &body,
                charset.as_deref(),
                &feed_url,
                &fetched_from,
                laravel::now().timestamp(),
            )
            .await?,
            validators,
        ),
    };

    store(feed.id, &parsed, &validators).await.map_err(not_stored)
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

/// The poller's advisory lock, held for as long as this value lives, so one process at a time fetches
/// and writes feeds, whether a tick or `feeds:refresh` asked.
///
/// A transaction-level lock ends with its transaction, and dropping an uncommitted transaction
/// discards its connection, so a refresh that fails or panics can't hand a held lock back to the pool.
/// The transaction is on a connection of its own, so the refreshes commit independently of it.
pub struct PollerLock(Transaction<'static>);

impl PollerLock {
    /// Take the lock, or `None` when another process holds it.
    pub async fn take() -> laravel::Result<Option<Self>> {
        let mut lock = db::default_connection()?.outside_transaction().begin().await?;
        let acquired = db::query!(lock, "SELECT pg_try_advisory_xact_lock({POLLER_LOCK})")
            .scalar::<bool>()
            .await?
            .expect("SELECT pg_try_advisory_xact_lock returns one row");
        if !acquired {
            lock.rollback().await?;
            return Ok(None);
        }

        Ok(Some(Self(lock)))
    }

    pub async fn release(self) -> laravel::Result<()> {
        self.0.rollback().await
    }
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
/// keeps its id, its arrival time and every account's state for it. A `304` stores no entries, so
/// only the feed's validators and schedule move.
async fn store(feed_id: i64, parsed: &ParsedFeed, validators: &Validators) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let next_fetch_at = now + refresh_interval();

    db::transaction(async |tx| {
        let mut rest = &parsed.entries[..];
        while !rest.is_empty() {
            let (chunk, tail) = rest.split_at(insert_len(rest));
            insert(tx, &rows(feed_id, chunk, now)).await?;
            rest = tail;
        }

        db::query!(
            tx,
            "UPDATE feeds SET title = COALESCE({parsed.title}, title), site_url = COALESCE({parsed.site_url}, site_url),
                 etag = {validators.etag}, last_modified = {validators.last_modified},
                 last_fetched_at = {now}, next_fetch_at = {next_fetch_at}, failure_count = 0, last_error = NULL,
                 failure_kind = NULL, failing_since = NULL, last_refresh_at = {now}, refresh_requested_at = NULL,
                 updated_at = {now}
             WHERE id = {feed_id}"
        )
        .update()
        .await?;

        Ok(())
    })
    .await
}

/// How many of `entries` the next INSERT takes: as many as fit its bound, and at least one.
fn insert_len(entries: &[ParsedEntry]) -> usize {
    let mut bytes = STATEMENT_BYTES;
    let fitting = entries
        .iter()
        .take_while(|entry| {
            bytes += ROW_BYTES
                + entry.source_item_key.len()
                + entry.url.as_ref().map_or(0, String::len)
                + entry.title.len()
                + entry.author.as_ref().map_or(0, String::len)
                + entry.content_html.len()
                + serde_json::to_vec(&entry.enclosures)
                    .expect("enclosures serialize")
                    .len();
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
                              first_seen_at, created_at, updated_at)
         VALUES {...rows(feed_id, source_item_key, url, title, author, content_html, published_at, enclosures,
                         first_seen_at, first_seen_at, first_seen_at)}
         ON CONFLICT (feed_id, source_item_key) DO UPDATE SET
             url = EXCLUDED.url, title = EXCLUDED.title, author = EXCLUDED.author,
             content_html = EXCLUDED.content_html, published_at = EXCLUDED.published_at,
             enclosures = EXCLUDED.enclosures, updated_at = EXCLUDED.updated_at
         WHERE (entries.url, entries.title, entries.author, entries.content_html, entries.published_at, entries.enclosures)
               IS DISTINCT FROM (EXCLUDED.url, EXCLUDED.title, EXCLUDED.author, EXCLUDED.content_html,
                                 EXCLUDED.published_at, EXCLUDED.enclosures)"
    )
    .insert()
    .await?;

    Ok(())
}

/// How a refresh that fails backs its feed off.
struct Backoff {
    failures: i32,
    /// The latest the next try may be, for a refresh that ran before its feed was due.
    no_later_than: Option<Timestamp>,
}

impl Backoff {
    /// A refresh of a due feed is one more failure in a row. One before then is a reader's extra try,
    /// which keeps the feed's step, at least 1 for its claim, and its next try, so pressing "Fetch now"
    /// can't push the poller's next try later for every account that reads the feed.
    fn of(feed: &Feed, now: Timestamp) -> Self {
        if feed.next_fetch_at <= now {
            Self {
                failures: feed.failure_count.saturating_add(1),
                no_later_than: None,
            }
        } else {
            Self {
                failures: feed.failure_count.max(1),
                no_later_than: Some(feed.next_fetch_at),
            }
        }
    }
}

/// Record a feed's failure and back it off. The first failure of a run says since when the feed has
/// been failing, which later ones keep.
async fn failed(feed_id: i64, step: &Backoff, failure: &Failure) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let failures = step.failures;
    let next_fetch_at = step
        .no_later_than
        .map_or(now + backoff(failures), |latest| latest.min(now + backoff(failures)));

    db::query!(
        "UPDATE feeds SET failure_count = {failures}, next_fetch_at = {next_fetch_at}, last_error = {failure.reason},
             failure_kind = {failure.kind}, failing_since = COALESCE(failing_since, {now}), last_refresh_at = {now},
             refresh_requested_at = NULL, updated_at = {now}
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
