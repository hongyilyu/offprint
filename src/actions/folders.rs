use laravel::db;

use crate::actions::{DEADLOCK_ATTEMPTS, sql_text};
use crate::models::Folder;

/// A name a folder can have, without surrounding whitespace: not empty, `.` or `..`, at most
/// `Folder::MAX_NAME_CHARS` characters, and without a NUL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderName(String);

impl FolderName {
    /// The name `raw` gives a folder, trimmed as the browser's input is, so both APIs name a folder
    /// alike. A browser drops `.` and `..` from a URL path, where the reader puts a folder's name.
    pub fn parse(raw: &str) -> Option<Self> {
        let name = sql_text(raw.trim())
            .filter(|name| !matches!(*name, "" | "." | "..") && name.chars().count() <= Folder::MAX_NAME_CHARS)?;

        Some(Self(name.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The id of the account's folder with this name, created when it has none. The upsert returns the
/// row whichever way it goes and locks it until the caller's transaction ends, so a rename or delete
/// committing meanwhile can't leave the caller filing into a folder that's gone.
pub async fn find_or_create(user_id: i64, name: &FolderName) -> laravel::Result<i64> {
    let now = laravel::now().timestamp();
    let name = name.as_str();

    let folder_id = db::query!(
        "INSERT INTO folders (user_id, name, created_at, updated_at)
         VALUES ({user_id}, {name}, {now}, {now})
         ON CONFLICT (user_id, name) DO UPDATE SET name = EXCLUDED.name
         RETURNING id"
    )
    .insert_returning_id()
    .await?;

    Ok(folder_id.expect("an upsert returns its row"))
}

/// What renaming a folder did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rename {
    Renamed,
    /// The account has no folder named `from`.
    Missing,
    /// The account already has another folder named `to`.
    Taken,
}

/// Rename one of the account's folders, changing nothing unless it can.
///
/// It locks the folders named `from` and `to` in id order before renaming, so a rename of `A` onto `B`
/// and one of `B` onto `A` queue on the same first row. Renaming straight away, each would lock its own
/// row and then wait on the other's unique-index entry, a deadlock. Deleting folders locks them in its
/// own order, so a rename and a delete can still deadlock; PostgreSQL then aborts one, and it runs again.
pub async fn rename(user_id: i64, from: &FolderName, to: &FolderName) -> laravel::Result<Rename> {
    let now = laravel::now().timestamp();
    let (from, to) = (from.as_str(), to.as_str());

    // Its own transaction, a savepoint inside a caller's, so a unique violation rolls back only this
    // rename instead of aborting the enclosing transaction...
    let renamed = db::transaction_with_attempts(DEADLOCK_ATTEMPTS, async |_| {
        let names = db::query!(
            "SELECT name FROM folders WHERE user_id = {user_id} AND name IN ({from}, {to}) ORDER BY id FOR UPDATE"
        )
        .select_as::<String>()
        .await?;
        if !names.iter().any(|name| name == from) {
            return Ok(Rename::Missing);
        }
        if from != to && names.iter().any(|name| name == to) {
            return Ok(Rename::Taken);
        }
        db::query!("UPDATE folders SET name = {to}, updated_at = {now} WHERE user_id = {user_id} AND name = {from}")
            .update()
            .await?;

        Ok(Rename::Renamed)
    })
    .await;

    match renamed {
        Err(error) if db::is_unique_violation(&error) => Ok(Rename::Taken),
        renamed => renamed,
    }
}

/// Delete the account's folders with these names, returning how many it had. Their subscriptions
/// stay, unfiled.
///
/// Unfiling them locks their subscriptions after the folders, the reverse of filing, so the two can
/// deadlock; PostgreSQL then aborts one, and it runs again.
pub async fn delete(user_id: i64, names: &[FolderName]) -> laravel::Result<u64> {
    if names.is_empty() {
        return Ok(0);
    }
    let names: Vec<&str> = names.iter().map(FolderName::as_str).collect();

    db::transaction_with_attempts(DEADLOCK_ATTEMPTS, async |_| {
        db::query!("DELETE FROM folders WHERE user_id = {user_id} AND name IN ({...names})")
            .delete()
            .await
    })
    .await
}
