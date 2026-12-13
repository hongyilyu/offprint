use laravel::db::{self, col};
use laravel::time::Timestamp;

/// Which of an account's entries a stream holds: every subscribed feed, one feed, or one folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    All,
    Feed(i64),
    Folder(String),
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

    /// Keep only entries in this read state, or `None` when the selection already rules them out.
    pub fn read(self, read: bool) -> Option<Self> {
        narrow(self.read, read).map(|read| Self { read, ..self })
    }

    /// Keep only entries in this starred state, or `None` when the selection already rules them out.
    pub fn starred(self, starred: bool) -> Option<Self> {
        narrow(self.starred, starred).map(|starred| Self { starred, ..self })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    NewestFirst,
    OldestFirst,
}

/// One page of a stream, keyed by entry id so state changes between pages neither skip nor repeat entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub order: Order,
    /// Entries that arrived at or after this time.
    pub since: Option<Timestamp>,
    /// Entries that arrived before this time.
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
}

pub async fn ids(user_id: i64, selection: &Selection, window: &Window) -> laravel::Result<Page<i64>> {
    let ids = paged(visible(user_id), selection, window)
        .select(["e.id"])
        .get::<i64>()
        .await?;

    Ok(page(ids, window, |id| *id))
}

pub async fn entries(user_id: i64, selection: &Selection, window: &Window) -> laravel::Result<Page<EntryView>> {
    let entries = paged(with_views(visible(user_id)), selection, window).get().await?;

    Ok(page(entries, window, |entry: &EntryView| entry.id))
}

/// The entries with these ids that the account subscribes to, in stream order.
pub async fn entries_by_id(user_id: i64, ids: &[i64], order: Order) -> laravel::Result<Vec<EntryView>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    with_views(visible(user_id))
        .filter(col("e.id").is_in(ids.to_vec()))
        .order_by(ordering(order))
        .get()
        .await
}

fn visible(user_id: i64) -> db::Builder {
    db::table("entries as e")
        .join(
            "subscriptions as s",
            col("s.feed_id").eq(col("e.feed_id")) & col("s.user_id").eq(user_id),
        )
        .left_join("folders as fo", col("fo.id").eq(col("s.folder_id")))
        .left_join(
            "entry_states as st",
            col("st.entry_id").eq(col("e.id")) & col("st.user_id").eq(user_id),
        )
}

fn with_views(query: db::Builder) -> db::Builder {
    query
        .join("feeds as f", col("f.id").eq(col("e.feed_id")))
        .select([
            "e.id",
            "e.feed_id",
            "e.url",
            "e.title",
            "e.author",
            "e.content_html",
            "e.published_at",
            "e.first_seen_at",
            "f.site_url",
            "fo.name as folder",
        ])
        .add_select([
            db::raw!("coalesce(s.title, f.title)").alias("feed_title"),
            db::raw!("coalesce(st.is_read, false)").alias("is_read"),
            db::raw!("coalesce(st.is_starred, false)").alias("is_starred"),
        ])
}

fn paged(query: db::Builder, selection: &Selection, window: &Window) -> db::Builder {
    let (feed_id, folder) = match &selection.scope {
        Scope::All => (None, None),
        Scope::Feed(feed_id) => (Some(*feed_id), None),
        Scope::Folder(name) => (None, Some(name.clone())),
    };

    query
        .when_some(feed_id, |query, feed_id| query.filter(col("e.feed_id").eq(feed_id)))
        .when_some(folder, |query, name| query.filter(col("fo.name").eq(name)))
        .when_some(selection.read, |query, read| {
            query.filter(db::raw!("coalesce(st.is_read, false) = {read}"))
        })
        .when_some(selection.starred, |query, starred| {
            query.filter(db::raw!("coalesce(st.is_starred, false) = {starred}"))
        })
        .when_some(window.since, |query, since| {
            query.filter(col("e.first_seen_at").ge(since))
        })
        .when_some(window.until, |query, until| {
            query.filter(col("e.first_seen_at").lt(until))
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

    let continuation = has_more.then(|| items.last().map(id)).flatten();

    Page { items, continuation }
}

impl<T> Default for Page<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            continuation: None,
        }
    }
}

fn narrow(current: Option<bool>, wanted: bool) -> Option<Option<bool>> {
    match current {
        Some(current) if current != wanted => None,
        _ => Some(Some(wanted)),
    }
}
