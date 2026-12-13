use laravel::db::{self, col};
use laravel::time::Timestamp;
use serde::Serialize;

use crate::actions::folders::FolderName;
use crate::models::Enclosure;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// No entry at all, as when a stream's filters contradict each other.
    Nothing,
    All,
    Feed(i64),
    Folder(FolderName),
}

/// A scope narrowed by read and starred state, where `None` admits either.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub scope: Scope,
    pub read: Option<bool>,
    pub starred: Option<bool>,
}

impl Selection {
    pub const fn of(scope: Scope) -> Self {
        Self {
            scope,
            read: None,
            starred: None,
        }
    }

    /// Keep only entries in this read state, selecting nothing when the selection already rules them out.
    pub fn read(self, read: bool) -> Self {
        if self.read == Some(!read) {
            return Self::of(Scope::Nothing);
        }

        Self {
            read: Some(read),
            ..self
        }
    }

    /// Keep only entries in this starred state, selecting nothing when the selection already rules them out.
    pub fn starred(self, starred: bool) -> Self {
        if self.starred == Some(!starred) {
            return Self::of(Scope::Nothing);
        }

        Self {
            starred: Some(starred),
            ..self
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    NewestFirst,
    OldestFirst,
}

/// One page of a stream, keyed by entry id so state changes between pages neither skip nor repeat entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub order: Order,
    /// Entries that arrived at or after this time.
    pub since: Option<Timestamp>,
    /// Entries that arrived at or before this time.
    pub until: Option<Timestamp>,
    /// The id of the previous page's last entry.
    pub after: Option<i64>,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// The last entry's id, present only when more entries follow.
    pub continuation: Option<i64>,
}

/// An entry as one account sees it: its subscription's title and folder, and its own state.
#[derive(Debug, Clone, db::FromRow)]
pub struct EntryView {
    pub id: i64,
    pub feed_id: i64,
    pub url: Option<String>,
    pub title: String,
    pub author: Option<String>,
    pub content_html: String,
    pub published_at: Option<Timestamp>,
    pub first_seen_at: Timestamp,
    pub feed_title: String,
    pub site_url: Option<String>,
    pub folder: Option<String>,
    pub is_read: bool,
    pub is_starred: bool,
    #[db(json)]
    pub enclosures: Vec<Enclosure>,
}

/// An entry in a list: an [`EntryView`] without its body, which can be a MiB.
#[derive(Debug, Clone, db::FromRow, Serialize)]
pub struct EntrySummary {
    pub id: i64,
    pub feed_id: i64,
    pub url: Option<String>,
    pub title: String,
    pub author: Option<String>,
    pub published_at: Option<Timestamp>,
    pub first_seen_at: Timestamp,
    pub feed_title: String,
    pub is_read: bool,
    pub is_starred: bool,
}

pub async fn ids(user_id: i64, selection: &Selection, window: &Window) -> laravel::Result<Page<i64>> {
    let ids = paged(visible(user_id), selection, window)
        .select(["e.id"])
        .get::<i64>()
        .await?;

    Ok(page(ids, window, |id| *id))
}

pub async fn entries(user_id: i64, selection: &Selection, window: &Window) -> laravel::Result<Page<EntryView>> {
    let entries = paged(visible(user_id), selection, window).get().await?;

    Ok(page(entries, window, |entry: &EntryView| entry.id))
}

const SUMMARY_COLUMNS: [&str; 10] = [
    "e.id",
    "e.feed_id",
    "e.url",
    "e.title",
    "e.author",
    "e.published_at",
    "e.first_seen_at",
    "e.feed_title",
    "e.is_read",
    "e.is_starred",
];

pub async fn summaries(user_id: i64, selection: &Selection, window: &Window) -> laravel::Result<Page<EntrySummary>> {
    let summaries = paged(visible(user_id), selection, window)
        .select(SUMMARY_COLUMNS)
        .get()
        .await?;

    Ok(page(summaries, window, |summary: &EntrySummary| summary.id))
}

/// The entry with this id, without its body, when the account subscribes to its feed.
pub async fn summary(user_id: i64, entry_id: i64) -> laravel::Result<Option<EntrySummary>> {
    visible(user_id)
        .filter(col("e.id").eq(entry_id))
        .select(SUMMARY_COLUMNS)
        .first()
        .await
}

/// The entries with these ids that the account subscribes to, in stream order.
pub async fn entries_by_id(user_id: i64, ids: &[i64], order: Order) -> laravel::Result<Vec<EntryView>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    visible(user_id)
        .filter(col("e.id").is_in(ids))
        .order_by(ordering(order))
        .get()
        .await
}

fn visible(user_id: i64) -> db::Builder {
    db::table("account_entries as e").filter(col("e.user_id").eq(user_id))
}

fn paged(query: db::Builder, selection: &Selection, window: &Window) -> db::Builder {
    let query = match &selection.scope {
        Scope::Nothing => query.filter(db::raw!("false")),
        Scope::All => query,
        Scope::Feed(feed_id) => query.filter(col("e.feed_id").eq(*feed_id)),
        Scope::Folder(name) => query.filter(col("e.folder").eq(name.as_str())),
    };

    query
        .when_some(selection.read, |query, read| query.filter(col("e.is_read").eq(read)))
        .when_some(selection.starred, |query, starred| {
            query.filter(col("e.is_starred").eq(starred))
        })
        .when_some(window.since, |query, since| {
            query.filter(col("e.first_seen_at").ge(since))
        })
        .when_some(window.until, |query, until| {
            query.filter(col("e.first_seen_at").le(until))
        })
        .when_some(window.after, |query, after| {
            query.filter(match window.order {
                Order::NewestFirst => col("e.id").lt(after),
                Order::OldestFirst => col("e.id").gt(after),
            })
        })
        .order_by(ordering(window.order))
        .limit(window.limit as u64 + 1)
}

fn ordering(order: Order) -> db::Order {
    match order {
        Order::NewestFirst => col("e.id").desc(),
        Order::OldestFirst => col("e.id").asc(),
    }
}

fn page<T>(mut items: Vec<T>, window: &Window, id: impl Fn(&T) -> i64) -> Page<T> {
    let has_more = items.len() > window.limit;
    items.truncate(window.limit);

    let continuation = items.last().filter(|_| has_more).map(id);

    Page { items, continuation }
}
