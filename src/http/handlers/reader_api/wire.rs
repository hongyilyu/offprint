//! Google Reader identifiers and JSON shapes, as NetNewsWire and Newsboat read and send them.

use laravel::time::{Timestamp, ToSpan};
use serde::Serialize;

use super::Form;
use crate::actions::entry_states::StateChange;
use crate::actions::streams::{EntryView, Order, Scope, Selection, Window};

pub const READING_LIST: &str = "user/-/state/com.google/reading-list";
pub const READ: &str = "user/-/state/com.google/read";
pub const STARRED: &str = "user/-/state/com.google/starred";

const LONG_ITEM_ID_PREFIX: &str = "tag:google.com,2005:reader/item/";
const MAX_SUMMARY_BYTES: usize = 500_000;

/// A stream id the API recognizes, after resolving the account's own `user/<id>/` to `user/-/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamId {
    Feed(i64),
    Label(String),
    ReadingList,
    Read,
    Unread,
    Starred,
    KeptUnread,
    FreshRssMain,
    FreshRssImportant,
}

impl StreamId {
    pub fn parse(raw: &str, user_id: i64) -> Option<Self> {
        if let Some(id) = raw.strip_prefix("feed/") {
            return positive_decimal(id).map(Self::Feed);
        }

        let (owner, rest) = raw.strip_prefix("user/")?.split_once('/')?;
        if owner != "-" && owner != user_id.to_string() {
            return None;
        }

        if let Some(name) = rest.strip_prefix("label/") {
            return (!name.is_empty()).then(|| Self::Label(name.to_owned()));
        }

        match rest {
            "state/com.google/reading-list" => Some(Self::ReadingList),
            "state/com.google/read" => Some(Self::Read),
            "state/com.google/unread" => Some(Self::Unread),
            "state/com.google/starred" => Some(Self::Starred),
            "state/com.google/kept-unread" => Some(Self::KeptUnread),
            "state/org.freshrss/main" => Some(Self::FreshRssMain),
            "state/org.freshrss/important" => Some(Self::FreshRssImportant),
            _ => None,
        }
    }

    /// What reading the stream returns, or `None` when the id names no readable stream.
    pub fn reading(self) -> Option<Reading> {
        let all = Selection::of(Scope::All);

        match self {
            Self::Feed(feed_id) => Some(Reading::Entries(Selection::of(Scope::Feed(feed_id)))),
            Self::Label(name) => Some(Reading::Entries(Selection::of(Scope::Folder(name)))),
            Self::ReadingList | Self::FreshRssMain => Some(Reading::Entries(all)),
            Self::Read => Some(all.read(true).into()),
            Self::Unread => Some(all.read(false).into()),
            Self::Starred => Some(all.starred(true).into()),
            Self::FreshRssImportant => Some(Reading::Nothing),
            Self::KeptUnread => None,
        }
    }
}

/// What reading a stream returns: the entries a selection matches, or nothing at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    Entries(Selection),
    Nothing,
}

impl From<Option<Selection>> for Reading {
    fn from(selection: Option<Selection>) -> Self {
        selection.map_or(Self::Nothing, Self::Entries)
    }
}

/// What a stream request reads: the stream in `s` (or the path) narrowed by every `it` and `xt`,
/// or `None` when the stream isn't one the API reads.
pub fn reading(stream: Option<&str>, form: &Form, user_id: i64) -> Option<Reading> {
    let reading = stream.and_then(|raw| StreamId::parse(raw.trim(), user_id))?.reading()?;
    let Reading::Entries(selection) = reading else {
        return Some(Reading::Nothing);
    };

    let mut filters = form
        .all("it")
        .map(|value| (value, true))
        .chain(form.all("xt").map(|value| (value, false)));
    let selection = filters.try_fold(selection, |selection, (value, included)| {
        narrow(selection, value, included, user_id)
    });

    Some(selection.into())
}

fn narrow(selection: Selection, filter: &str, included: bool, user_id: i64) -> Option<Selection> {
    match StreamId::parse(filter, user_id) {
        Some(StreamId::Read) => selection.read(included),
        Some(StreamId::Unread) => selection.read(!included),
        Some(StreamId::Starred) => selection.starred(included),
        _ => Some(selection),
    }
}

/// The state change an edit-tag request asks for, applying every `a` and then every `r` in order.
/// Tags other than read, starred and kept-unread change nothing, so clients never see them rejected.
pub fn state_change<'a>(
    added: impl Iterator<Item = &'a str>,
    removed: impl Iterator<Item = &'a str>,
    user_id: i64,
) -> StateChange {
    let edits = added.map(|tag| (tag, true)).chain(removed.map(|tag| (tag, false)));

    edits.fold(StateChange::default(), |change, (tag, added)| {
        match (StreamId::parse(tag, user_id), added) {
            (Some(StreamId::Read), _) => StateChange {
                read: Some(added),
                ..change
            },
            (Some(StreamId::Starred), _) => StateChange {
                starred: Some(added),
                ..change
            },
            (Some(StreamId::KeptUnread), true) => StateChange {
                read: Some(false),
                ..change
            },
            _ => change,
        }
    })
}

/// The latest crawl time a mark-all-as-read request covers: now when `ts` is absent, empty or zero,
/// otherwise `ts` in seconds, milliseconds, microseconds or nanoseconds by its magnitude, through the
/// end of that unit. `None` when `ts` isn't a number.
pub fn cutoff(ts: Option<&str>) -> Option<Timestamp> {
    let ts = ts.map(str::trim).unwrap_or_default();
    if ts.is_empty() {
        return Some(laravel::now().timestamp());
    }
    if !ts.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    let value: i64 = ts.parse().ok()?;
    let micros = match value {
        0 => return Some(laravel::now().timestamp()),
        1..100_000_000_000 => (value + 1) * 1_000_000 - 1,
        100_000_000_000..100_000_000_000_000 => (value + 1) * 1_000 - 1,
        100_000_000_000_000..100_000_000_000_000_000 => value,
        _ => value / 1_000,
    };

    Timestamp::from_microsecond(micros).ok()
}

/// The page a stream request asks for with `n`, `r`, `ot`, `nt` and `c`.
pub fn window(form: &Form, max_items: usize) -> Window {
    let limit = match form.first("n").map(|n| n.trim().parse::<i64>()) {
        Some(Ok(n)) if n <= 0 => max_items,
        Some(Ok(n)) => usize::try_from(n).map_or(max_items, |n| n.min(max_items)),
        _ => 20,
    };

    Window {
        order: order(form),
        since: form.first("ot").and_then(seconds),
        until: form
            .first("nt")
            .and_then(seconds)
            .and_then(|at| at.checked_add(1.second()).ok()),
        after: form.first("c").and_then(|c| positive_decimal(c.trim())),
        limit,
    }
}

pub fn order(form: &Form) -> Order {
    match form.first("r") {
        Some("o") => Order::OldestFirst,
        _ => Order::NewestFirst,
    }
}

/// An item id in any form clients send: long hex form, decimal, or bare hex.
pub fn item_id(raw: &str) -> Option<i64> {
    if let Some(hex) = raw.strip_prefix(LONG_ITEM_ID_PREFIX) {
        return hexadecimal(hex);
    }

    positive_decimal(raw).or_else(|| hexadecimal(raw))
}

pub fn long_item_id(id: i64) -> String {
    format!("{LONG_ITEM_ID_PREFIX}{id:016x}")
}

pub fn feed_stream(feed_id: i64) -> String {
    format!("feed/{feed_id}")
}

pub fn label_stream(name: &str) -> String {
    format!("user/-/label/{name}")
}

/// A crawl time in microseconds as a decimal string, or `"0"` when there's none.
pub fn microseconds(at: Option<Timestamp>) -> String {
    at.map_or(0, |at| at.as_microsecond()).to_string()
}

/// An entry in the item shape both clients decode, where a wrong type fails the whole response.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    id: String,
    crawl_time_msec: String,
    timestamp_usec: String,
    published: i64,
    title: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    canonical: Vec<Link>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    alternate: Vec<Link>,
    categories: Vec<String>,
    origin: Origin,
    summary: Summary,
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<String>,
}

#[derive(Serialize)]
pub struct Link {
    href: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    stream_id: String,
    html_url: String,
    title: String,
}

#[derive(Serialize)]
pub struct Summary {
    content: String,
}

impl From<EntryView> for Item {
    fn from(entry: EntryView) -> Self {
        let crawled = entry.first_seen_at.as_microsecond();
        let links = || entry.url.iter().map(|href| Link { href: href.clone() }).collect();

        let mut categories = vec![READING_LIST.to_owned()];
        categories.extend(entry.folder.as_deref().map(label_stream));
        if entry.is_read {
            categories.push(READ.to_owned());
        }
        if entry.is_starred {
            categories.push(STARRED.to_owned());
        }

        Self {
            id: long_item_id(entry.id),
            crawl_time_msec: (crawled / 1_000).to_string(),
            timestamp_usec: crawled.to_string(),
            published: entry.published_at.unwrap_or(entry.first_seen_at).as_second(),
            canonical: links(),
            alternate: links(),
            title: entry.title,
            categories,
            origin: Origin {
                stream_id: feed_stream(entry.feed_id),
                html_url: entry.site_url.unwrap_or_default(),
                title: entry.feed_title,
            },
            summary: Summary {
                content: truncate(entry.content_html, MAX_SUMMARY_BYTES),
            },
            author: entry.author.filter(|author| !author.is_empty()),
        }
    }
}

fn truncate(mut text: String, max_bytes: usize) -> String {
    if text.len() > max_bytes {
        let end = (0..=max_bytes)
            .rev()
            .find(|&end| text.is_char_boundary(end))
            .unwrap_or(0);
        text.truncate(end);
    }

    text
}

fn seconds(raw: &str) -> Option<Timestamp> {
    Timestamp::from_second(raw.trim().parse().ok()?).ok()
}

fn positive_decimal(raw: &str) -> Option<i64> {
    if raw.is_empty() || raw.starts_with('0') || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    raw.parse().ok()
}

fn hexadecimal(raw: &str) -> Option<i64> {
    if raw.is_empty() || raw.len() > 16 || !raw.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }

    i64::try_from(u64::from_str_radix(raw, 16).ok()?)
        .ok()
        .filter(|id| *id > 0)
}
