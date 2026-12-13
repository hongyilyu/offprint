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
pub async fn change(user_id: i64, entry_ids: &[i64], change: StateChange) -> laravel::Result<()> {
    if entry_ids.is_empty() || change.is_empty() {
        return Ok(());
    }

    let now = laravel::now().timestamp();

    db::query!(
        "INSERT INTO entry_states (user_id, entry_id, is_read, is_starred, starred_at, updated_at)
         SELECT user_id, id, COALESCE({change.read}::boolean, is_read), COALESCE({change.starred}::boolean, is_starred),
                CASE WHEN {change.starred}::boolean THEN {now} END, {now}
         FROM account_entries
         WHERE user_id = {user_id} AND id IN ({...entry_ids})
         ORDER BY id
         ON CONFLICT (user_id, entry_id) DO UPDATE SET
             is_read = COALESCE({change.read}::boolean, entry_states.is_read),
             is_starred = COALESCE({change.starred}::boolean, entry_states.is_starred),
             starred_at = CASE
                 WHEN {change.starred}::boolean IS NULL THEN entry_states.starred_at
                 WHEN {change.starred}::boolean THEN COALESCE(entry_states.starred_at, EXCLUDED.starred_at)
             END,
             updated_at = EXCLUDED.updated_at"
    )
    .insert()
    .await?;

    Ok(())
}

/// Mark read every unread entry of the selection that arrived at or before the cutoff, so entries
/// that arrive after the reader asked stay unread.
pub async fn mark_read(user_id: i64, selection: &Selection, cutoff: Timestamp) -> laravel::Result<()> {
    let (feed_id, folder) = match &selection.scope {
        Scope::Nothing => return Ok(()),
        Scope::All => (None, None),
        Scope::Feed(feed_id) => (Some(*feed_id), None),
        Scope::Folder(name) => (None, Some(name.as_str())),
    };
    let now = laravel::now().timestamp();

    db::query!(
        "INSERT INTO entry_states (user_id, entry_id, is_read, is_starred, updated_at)
         SELECT user_id, id, true, is_starred, {now}
         FROM account_entries
         WHERE user_id = {user_id}
           AND NOT is_read
           AND first_seen_at <= {cutoff}
           AND ({feed_id}::bigint IS NULL OR feed_id = {feed_id})
           AND ({folder}::text IS NULL OR folder = {folder})
           AND ({selection.read}::boolean IS NULL OR is_read = {selection.read})
           AND ({selection.starred}::boolean IS NULL OR is_starred = {selection.starred})
         ORDER BY id
         ON CONFLICT (user_id, entry_id) DO UPDATE SET is_read = true, updated_at = EXCLUDED.updated_at"
    )
    .insert()
    .await?;

    Ok(())
}
