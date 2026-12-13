pub mod app_passwords;
pub mod entry_states;
pub mod feeds;
pub mod folders;
pub mod opml;
pub mod streams;
pub mod subscriptions;
pub mod unread_counts;

/// How many times a write that can deadlock with another of the account's writes runs before it fails.
pub const DEADLOCK_ATTEMPTS: u32 = 3;

/// Text bound for SQL, or `None` when it holds a NUL, which PostgreSQL refuses.
pub fn sql_text(raw: &str) -> Option<&str> {
    (!raw.contains('\0')).then_some(raw)
}
