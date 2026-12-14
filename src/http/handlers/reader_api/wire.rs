//! Google Reader identifiers and JSON shapes, as NetNewsWire and Newsboat read and send them.

use laravel::time::Timestamp;
use serde::Serialize;

use crate::actions::entry_states::StateChange;
use crate::actions::folders::FolderName;
use crate::actions::streams::{EntryView, Scope, Selection, Window};
use crate::http::reader_api::Form;
use crate::models::Enclosure;

pub const READING_LIST: &str = "user/-/state/com.google/reading-list";
pub const READ: &str = "user/-/state/com.google/read";
pub const STARRED: &str = "user/-/state/com.google/starred";

const LONG_ITEM_ID_PREFIX: &str = "tag:google.com,2005:reader/item/";

/// A stream id the API recognizes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamId {
    Feed(i64),
    Label(FolderName),
    ReadingList,
    Read,
    Starred,
}

impl StreamId {
    pub fn parse(raw: &str) -> Option<Self> {
        if let Some(id) = raw.strip_prefix("feed/") {
            return positive_decimal(id).map(Self::Feed);
        }

        let rest = raw.strip_prefix("user/-/")?;
        if let Some(name) = rest.strip_prefix("label/") {
            return FolderName::parse(name).map(Self::Label);
        }

        match rest {
            "state/com.google/reading-list" => Some(Self::ReadingList),
            "state/com.google/read" => Some(Self::Read),
            "state/com.google/starred" => Some(Self::Starred),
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
            Self::Starred => Some(all.starred(true)),
            Self::Read => None,
        }
    }
}

/// A label stream whose name no folder can have.
#[derive(Debug)]
pub struct UnstorableLabel;

/// The folder a label stream names: `Ok(None)` for no value or another kind of stream, and `Err` for a
/// label whose name no folder can have (see `FolderName`).
pub fn label(raw: Option<&str>) -> Result<Option<FolderName>, UnstorableLabel> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let Some(name) = raw.strip_prefix("user/-/label/") else {
        return Ok(None);
    };

    FolderName::parse(name).map(Some).ok_or(UnstorableLabel)
}

/// The entries a stream id in `s` or the path selects, or `None` when it isn't a stream the API reads.
pub fn stream(raw: Option<&str>) -> Option<Selection> {
    StreamId::parse(raw?)?.selection()
}

/// The entries a stream request reads: its stream, without read entries when an `xt` names the read state,
/// as NetNewsWire asks for the unread ids.
pub fn filtered_stream(raw: Option<&str>, form: &Form) -> Option<Selection> {
    let selection = stream(raw)?;
    let unread_only = form
        .all("xt")
        .any(|value| StreamId::parse(value) == Some(StreamId::Read));

    Some(if unread_only { selection.read(false) } else { selection })
}

/// The state change an edit-tag request asks for, applying every `a` and then every `r` in order.
/// Tags other than read and starred change nothing, so clients never see them rejected.
pub fn state_change<'a>(added: impl Iterator<Item = &'a str>, removed: impl Iterator<Item = &'a str>) -> StateChange {
    let edits = added.map(|tag| (tag, true)).chain(removed.map(|tag| (tag, false)));

    edits.fold(StateChange::default(), |change, (tag, added)| {
        match (StreamId::parse(tag), added) {
            (Some(StreamId::Read), _) => StateChange {
                read: Some(added),
                ..change
            },
            (Some(StreamId::Starred), _) => StateChange {
                starred: Some(added),
                ..change
            },
            _ => change,
        }
    })
}

/// The page a stream request asks for with `n`, `ot` and `c`.
pub fn window(form: &Form, max_items: usize) -> Window {
    let limit = match form.first("n").map(str::parse::<usize>) {
        Some(Ok(0)) => max_items,
        Some(Ok(n)) => n.min(max_items),
        _ => 20,
    };

    Window {
        since: form.first("ot").and_then(seconds),
        after: form.first("c").and_then(|c| c.parse().ok()),
        limit,
    }
}

/// An item id in the long form both clients send: `tag:google.com,2005:reader/item/` and 16 hex digits.
pub fn item_id(raw: &str) -> Option<i64> {
    i64::from_str_radix(raw.strip_prefix(LONG_ITEM_ID_PREFIX)?, 16).ok()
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
    published: i64,
    title: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    canonical: Vec<Link>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    alternate: Vec<Link>,
    categories: Vec<&'static str>,
    origin: Origin,
    summary: Summary,
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    enclosure: Vec<Enclosure>,
}

#[derive(Serialize)]
pub struct Link {
    href: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    stream_id: String,
}

#[derive(Serialize)]
pub struct Summary {
    content: String,
}

impl From<EntryView> for Item {
    fn from(entry: EntryView) -> Self {
        let links = || entry.url.iter().map(|href| Link { href: href.clone() }).collect();

        Self {
            id: long_item_id(entry.id),
            published: entry.published_at.unwrap_or(entry.first_seen_at).as_second(),
            canonical: links(),
            alternate: links(),
            title: entry.title,
            categories: entry.is_read.then_some(READ).into_iter().collect(),
            origin: Origin {
                stream_id: feed_stream(entry.feed_id),
            },
            summary: Summary {
                content: entry.content_html,
            },
            author: entry.author,
            enclosure: entry.enclosures,
        }
    }
}

fn seconds(raw: &str) -> Option<Timestamp> {
    Timestamp::from_second(raw.parse().ok()?).ok()
}

fn positive_decimal(raw: &str) -> Option<i64> {
    if raw.starts_with('0') || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    raw.parse().ok()
}
