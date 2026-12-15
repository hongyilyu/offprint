pub mod app_passwords;
pub mod entry_states;
pub mod feeds;
pub mod folders;
pub mod library;
pub mod opml;
pub mod streams;
pub mod subscriptions;
pub mod unread_counts;

/// Text bound for SQL, or `None` when it holds a NUL, which PostgreSQL refuses.
pub fn sql_text(raw: &str) -> Option<&str> {
    (!raw.contains('\0')).then_some(raw)
}
