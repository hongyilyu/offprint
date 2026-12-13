//! Google Reader identifiers and JSON shapes, as NetNewsWire and Newsboat read and send them.

use std::num::IntErrorKind;

use laravel::time::Timestamp;
use serde::Serialize;

use crate::actions::entry_states::StateChange;
use crate::actions::streams::{EntryView, Order, Scope, Selection, Window};
use crate::http::reader_api::{Form, sql_text};

pub const READING_LIST: &str = "user/-/state/com.google/reading-list";
pub const READ: &str = "user/-/state/com.google/read";
pub const STARRED: &str = "user/-/state/com.google/starred";

const LONG_ITEM_ID_PREFIX: &str = "tag:google.com,2005:reader/item/";
const MAX_SUMMARY_BYTES: usize = 500_000;
/// The longest folder name, so a name always fits the unique index on `folders (user_id, name)`.
const MAX_LABEL_CHARS: usize = 255;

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
}

impl StreamId {
    pub fn parse(raw: &str, user_id: i64) -> Option<Self> {
        if let Some(id) = raw.strip_prefix("feed/") {
            return positive_decimal(id).map(Self::Feed);
        }

        let rest = own_stream(raw, user_id)?;
        if let Some(name) = rest.strip_prefix("label/") {
            return folder_name(name).map(|name| Self::Label(name.to_owned()));
        }

        match rest {
            "state/com.google/reading-list" => Some(Self::ReadingList),
            "state/com.google/read" => Some(Self::Read),
            "state/com.google/unread" => Some(Self::Unread),
            "state/com.google/starred" => Some(Self::Starred),
            "state/com.google/kept-unread" => Some(Self::KeptUnread),
            _ => None,
        }
    }

    /// The entries reading the stream selects, or `None` when the id names no stream the API reads.
    pub fn selection(self) -> Option<Selection> {
        let all = Selection::of(Scope::All);

        match self {
            Self::Feed(feed_id) => Some(Selection::of(Scope::Feed(feed_id))),
            Self::Label(name) => Some(Selection::of(Scope::Folder(name))),
            Self::ReadingList => Some(all),
            Self::Read => Some(all.read(true)),
            Self::Unread => Some(all.read(false)),
            Self::Starred => Some(all.starred(true)),
            Self::KeptUnread => None,
        }
    }
}

/// A label stream whose name no folder can have.
#[derive(Debug)]
pub struct UnstorableLabel;

/// The folder a label stream names: `Ok(None)` for no value or another kind of stream, and `Err` for a
/// label whose name is empty, longer than 255 characters or holds a NUL.
pub fn label(raw: Option<&str>, user_id: i64) -> Result<Option<String>, UnstorableLabel> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let Some(name) = own_stream(raw, user_id).and_then(|rest| rest.strip_prefix("label/")) else {
        return Ok(None);
    };

    folder_name(name)
        .map(|name| Some(name.to_owned()))
        .ok_or(UnstorableLabel)
}

/// What follows `user/-/` or the account's own `user/<id>/` in a stream id.
fn own_stream(raw: &str, user_id: i64) -> Option<&str> {
    let (owner, rest) = raw.strip_prefix("user/")?.split_once('/')?;

    (owner == "-" || owner == user_id.to_string()).then_some(rest)
}

fn folder_name(name: &str) -> Option<&str> {
    sql_text(name).filter(|name| !name.is_empty() && name.chars().count() <= MAX_LABEL_CHARS)
}

/// The entries a stream id in `s` or the path selects, or `None` when it isn't a stream the API reads.
pub fn stream(raw: Option<&str>, user_id: i64) -> Option<Selection> {
    StreamId::parse(raw?, user_id)?.selection()
}

/// The entries a stream request reads: its stream narrowed by every `it` and `xt`.
pub fn filtered_stream(raw: Option<&str>, form: &Form, user_id: i64) -> Option<Selection> {
    let filters = form
        .all("it")
        .map(|value| (value, true))
        .chain(form.all("xt").map(|value| (value, false)));

    Some(filters.fold(
        stream(raw, user_id)?,
        |selection, (value, included)| match StreamId::parse(value, user_id) {
            Some(StreamId::Read) => selection.read(included),
            Some(StreamId::Unread) => selection.read(!included),
            Some(StreamId::Starred) => selection.starred(included),
            _ => selection,
        },
    ))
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

/// The latest crawl time a mark-all-as-read request covers: `ts` in microseconds, or now when `ts` is
/// absent, empty or zero. `None` when `ts` isn't a number of microseconds.
pub fn cutoff(ts: Option<&str>) -> Option<Timestamp> {
    let ts = ts.unwrap_or_default();
    if ts.bytes().all(|byte| byte == b'0') {
        return Some(laravel::now().timestamp());
    }
    if !ts.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    Timestamp::from_microsecond(ts.parse().ok()?).ok()
}

/// The page a stream request asks for with `n`, `r`, `ot`, `nt` and `c`.
pub fn window(form: &Form, max_items: usize) -> Window {
    let limit = match form.first("n").map(str::parse::<i64>) {
        Some(Ok(n)) => usize::try_from(n)
            .ok()
            .filter(|n| *n > 0)
            .map_or(max_items, |n| n.min(max_items)),
        Some(Err(error)) if matches!(error.kind(), IntErrorKind::PosOverflow | IntErrorKind::NegOverflow) => max_items,
        _ => 20,
    };

    Window {
        order: order(form),
        since: form.first("ot").and_then(seconds),
        until: form.first("nt").and_then(seconds),
        after: form.first("c").and_then(continuation),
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
                content: truncate(entry.content_html),
            },
            author: entry.author.filter(|author| !author.is_empty()),
        }
    }
}

fn truncate(mut content: String) -> String {
    content.truncate(content.floor_char_boundary(MAX_SUMMARY_BYTES));
    content
}

fn seconds(raw: &str) -> Option<Timestamp> {
    Timestamp::from_second(raw.parse().ok()?).ok()
}

/// The entry id a continuation names: any run of digits, saturating beyond the largest id.
fn continuation(raw: &str) -> Option<i64> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    Some(raw.parse().unwrap_or(i64::MAX))
}

fn positive_decimal(raw: &str) -> Option<i64> {
    if raw.starts_with('0') || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    raw.parse().ok()
}

fn hexadecimal(raw: &str) -> Option<i64> {
    if raw.len() > 16 || !raw.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }

    i64::try_from(u64::from_str_radix(raw, 16).ok()?)
        .ok()
        .filter(|id| *id > 0)
}
