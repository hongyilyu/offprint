use laravel::db;

use crate::actions::sql_text;
use crate::models::Folder;

/// A name a folder can have, without surrounding whitespace: not empty, `.` or `..`, at most
/// `Folder::MAX_NAME_CHARS` characters, and without a NUL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderName(String);

impl FolderName {
    /// The name `raw` gives a folder, trimmed as the browser's input is, so the reader and the Reader API
    /// name a folder alike. A browser drops `.` and `..` from a URL path, where the reader puts a folder's name.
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
pub async fn rename(user_id: i64, from: &FolderName, to: &FolderName) -> laravel::Result<Rename> {
    let now = laravel::now().timestamp();
    let (from, to) = (from.as_str(), to.as_str());

    let renamed =
        db::query!("UPDATE folders SET name = {to}, updated_at = {now} WHERE user_id = {user_id} AND name = {from}")
            .update()
            .await;

    match renamed {
        Ok(0) => Ok(Rename::Missing),
        Ok(_) => Ok(Rename::Renamed),
        Err(error) if db::is_unique_violation(&error) => Ok(Rename::Taken),
        Err(error) => Err(error),
    }
}

/// Delete the account's folder with this name, saying whether it had one. Its subscriptions stay, unfiled.
pub async fn delete(user_id: i64, name: &FolderName) -> laravel::Result<bool> {
    let name = name.as_str();

    let deleted = db::query!("DELETE FROM folders WHERE user_id = {user_id} AND name = {name}")
        .delete()
        .await?;

    Ok(deleted > 0)
}
