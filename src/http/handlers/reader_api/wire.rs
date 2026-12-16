//! Google Reader identifiers and JSON shapes, as NetNewsWire, Newsboat and other Google Reader clients read and
//! send them.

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

/// The most entries one stream page holds. NetNewsWire asks for 1,000 ids at a time.
const MAX_PAGE: usize = 1_000;

/// The folder a label stream names, or `None` for another kind of stream or a name `FolderName` refuses.
pub fn label(raw: &str) -> Option<FolderName> {
    FolderName::parse(raw.strip_prefix("user/-/label/")?)
}

/// The feed a `feed/<id>` stream names.
pub fn feed_id(raw: &str) -> Option<i64> {
    raw.strip_prefix("feed/")?.parse().ok()
}

/// The entries a stream id in `s` or the path selects, or `None` when it isn't a stream the API reads.
pub fn stream(raw: Option<&str>) -> Option<Selection> {
    match raw? {
        READING_LIST => Some(Selection::of(Scope::All)),
        STARRED => Some(Selection::of(Scope::All).starred()),
        raw => feed_id(raw).map(|feed_id| Selection::of(Scope::Feed(feed_id))),
    }
}

/// The entries a stream request reads: its stream, without read entries when an `xt` names the read state,
/// as NetNewsWire asks for the unread ids.
pub fn filtered_stream(raw: Option<&str>, form: &Form) -> Option<Selection> {
    let unread = form.all("xt").any(|value| value == READ);

    Some(Selection { unread, ..stream(raw)? })
}

/// The state change an edit-tag request asks for, applying every `a` and then every `r` in order.
/// Tags other than read and starred change nothing, so clients never see them rejected.
pub fn state_change<'a>(added: impl Iterator<Item = &'a str>, removed: impl Iterator<Item = &'a str>) -> StateChange {
    let edits = added.map(|tag| (tag, true)).chain(removed.map(|tag| (tag, false)));

    edits.fold(StateChange::default(), |change, (tag, added)| match tag {
        READ => StateChange {
            read: Some(added),
            ..change
        },
        STARRED => StateChange {
            starred: Some(added),
            ..change
        },
        _ => change,
    })
}

/// The page a stream request asks for with `n`, `ot` and `c`. An `n` from 1 to 1,000 sets the page's size.
/// No `n`, or any other, such as the `n=0` Newsboat may send, asks for a full page.
pub fn window(form: &Form) -> Window {
    Window {
        since: form
            .first("ot")
            .and_then(|ot| Timestamp::from_second(ot.parse().ok()?).ok()),
        after: form.first("c").and_then(|c| c.parse().ok()),
        limit: form
            .first("n")
            .and_then(|n| n.parse().ok())
            .filter(|n| (1..=MAX_PAGE).contains(n))
            .unwrap_or(MAX_PAGE),
    }
}

/// A positive item id in any form a client sends. NetNewsWire and Newsboat send the long form, whose hex digits
/// may lack padding. Reeder sends 16 bare hex digits, and Liferea sends the decimal form that `itemRefs` lists.
/// Sixteen bare digits always read as hex, as in Miniflux, because decimal ids reach 16 digits only at 10^15. So
/// `0000000000000042` is 66. Any other id with a leading zero is skipped, because FreshRSS reads it as hex and
/// Miniflux reads it as decimal.
pub fn item_id(raw: &str) -> Option<i64> {
    let (digits, radix) = match raw.strip_prefix(LONG_ITEM_ID_PREFIX) {
        Some(hex) => (hex, 16),
        None if raw.len() == 16 => (raw, 16),
        None if raw.starts_with('0') => return None,
        None => (raw, 10),
    };

    // `from_str_radix` takes a leading sign, which no id has.
    if !digits.chars().all(|digit| digit.is_digit(radix)) {
        return None;
    }

    i64::from_str_radix(digits, radix).ok().filter(|id| *id > 0)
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
