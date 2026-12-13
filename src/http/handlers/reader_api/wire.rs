//! Google Reader identifiers and JSON shapes, as NetNewsWire and Newsboat read them.

use laravel::time::Timestamp;

pub const READING_LIST: &str = "user/-/state/com.google/reading-list";
pub const READ: &str = "user/-/state/com.google/read";
pub const STARRED: &str = "user/-/state/com.google/starred";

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
