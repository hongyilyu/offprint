use laravel::db;
use laravel::time::Timestamp;

use crate::actions::streams::{Scope, Selection};

/// A change to an account's read and starred flags, where `None` leaves a flag as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StateChange {
    pub read: Option<bool>,
    pub starred: Option<bool>,
}

impl StateChange {
    pub const fn is_empty(self) -> bool {
        self.read.is_none() && self.starred.is_none()
    }
}

/// Apply the change to each listed entry the account subscribes to, ignoring the others.
///
/// One upsert covers the whole batch, writing rows in id order so concurrent batches for the same
/// account lock rows in the same order and never deadlock.
pub async fn change(user_id: i64, entry_ids: &[i64], change: StateChange) -> laravel::Result<u64> {
    if entry_ids.is_empty() || change.is_empty() {
        return Ok(0);
    }

    let StateChange { read, starred } = change;
    let now = laravel::now().timestamp();

    let changed = db::query!(
        "INSERT INTO entry_states (user_id, entry_id, is_read, is_starred, starred_at, updated_at)
         SELECT s.user_id, e.id, COALESCE({read}::boolean, false), COALESCE({starred}::boolean, false),
                CASE WHEN {starred}::boolean THEN {now} END, {now}
         FROM entries e
         JOIN subscriptions s ON s.feed_id = e.feed_id AND s.user_id = {user_id}
         WHERE e.id IN ({...entry_ids})
         ORDER BY e.id
         ON CONFLICT (user_id, entry_id) DO UPDATE SET
             is_read = COALESCE({read}::boolean, entry_states.is_read),
             is_starred = COALESCE({starred}::boolean, entry_states.is_starred),
             starred_at = CASE
                 WHEN {starred}::boolean IS NULL THEN entry_states.starred_at
                 WHEN {starred}::boolean THEN COALESCE(entry_states.starred_at, EXCLUDED.starred_at)
             END,
             updated_at = EXCLUDED.updated_at"
    )
    .insert()
    .await?;

    Ok(changed.rows_affected())
}

/// Mark read every unread entry of the selection that arrived at or before the cutoff, so entries
/// that arrive after the reader asked stay unread.
pub async fn mark_read(user_id: i64, selection: &Selection, cutoff: Timestamp) -> laravel::Result<u64> {
    let (feed_id, folder) = match &selection.scope {
        Scope::All => (None, None),
        Scope::Feed(feed_id) => (Some(*feed_id), None),
        Scope::Folder(name) => (None, Some(name.as_str())),
    };
    let (read, starred) = (selection.read, selection.starred);
    let now = laravel::now().timestamp();

    let marked = db::query!(
        "INSERT INTO entry_states (user_id, entry_id, is_read, is_starred, updated_at)
         SELECT s.user_id, e.id, true, false, {now}
         FROM entries e
         JOIN subscriptions s ON s.feed_id = e.feed_id AND s.user_id = {user_id}
         LEFT JOIN folders fo ON fo.id = s.folder_id
         LEFT JOIN entry_states st ON st.entry_id = e.id AND st.user_id = s.user_id
         WHERE e.first_seen_at <= {cutoff}
           AND NOT COALESCE(st.is_read, false)
           AND ({feed_id}::bigint IS NULL OR e.feed_id = {feed_id})
           AND ({folder}::text IS NULL OR fo.name = {folder})
           AND ({read}::boolean IS NULL OR {read}::boolean = false)
           AND ({starred}::boolean IS NULL OR COALESCE(st.is_starred, false) = {starred})
         ORDER BY e.id
         ON CONFLICT (user_id, entry_id) DO UPDATE SET is_read = true, updated_at = EXCLUDED.updated_at"
    )
    .insert()
    .await?;

    Ok(marked.rows_affected())
}
