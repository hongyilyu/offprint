//! Repairing a fetched body that feed-rs would refuse but other feed readers read, before feed-rs
//! reads it. Like the parse itself, this runs only in a parser child, whose limits bound it.

use std::borrow::Cow;

use serde_json::Value;

/// The body as feed-rs should read it: a JSON Feed with its numeric item ids as text.
pub fn body(body: &[u8]) -> Cow<'_, [u8]> {
    match first_byte(body) {
        Some(b'{') => json_ids_as_text(body).map_or(Cow::Borrowed(body), Cow::Owned),
        _ => Cow::Borrowed(body),
    }
}

/// The first byte after a UTF-8 byte order mark and any whitespace.
fn first_byte(body: &[u8]) -> Option<u8> {
    let body = body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body);

    body.iter().copied().find(|byte| !byte.is_ascii_whitespace())
}

/// A JSON Feed whose numeric item ids are strings, as the spec asks a reader to coerce them, or `None`
/// when it has none. feed-rs refuses the whole feed over one.
fn json_ids_as_text(body: &[u8]) -> Option<Vec<u8>> {
    // Reading the whole document twice costs memory, so only one that may hold a numeric id is...
    if !has_numeric_id(body) {
        return None;
    }
    let mut feed: Value = serde_json::from_slice(body).ok()?;
    let mut changed = false;
    for item in feed.get_mut("items")?.as_array_mut()? {
        if let Some(id) = item.get_mut("id").filter(|id| id.is_number()) {
            *id = Value::String(id.to_string());
            changed = true;
        }
    }

    changed.then(|| serde_json::to_vec(&feed).expect("a JSON value serializes"))
}

/// Whether the document holds `"id"` followed by a colon and a number anywhere.
fn has_numeric_id(body: &[u8]) -> bool {
    body.windows(4)
        .enumerate()
        .filter(|(_, window)| *window == b"\"id\"")
        .any(|(at, _)| {
            let mut rest = body[at + 4..].iter().copied().skip_while(u8::is_ascii_whitespace);
            rest.next() == Some(b':')
                && rest
                    .find(|byte| !byte.is_ascii_whitespace())
                    .is_some_and(|byte| byte == b'-' || byte.is_ascii_digit())
        })
}
