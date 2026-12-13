use laravel::db;

/// The id of the account's folder with this name, created when it has none. The upsert returns the
/// row whichever way it goes and locks it until the caller's transaction ends, so a rename or delete
/// committing meanwhile can't leave the caller filing into a folder that's gone.
pub async fn find_or_create(user_id: i64, name: &str) -> laravel::Result<i64> {
    let now = laravel::now().timestamp();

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

/// Rename one of the account's folders. Returns `false`, changing nothing, when the account has no
/// folder named `from` or already has another one named `to`.
pub async fn rename(user_id: i64, from: &str, to: &str) -> laravel::Result<bool> {
    let now = laravel::now().timestamp();

    // Its own transaction, a savepoint inside a caller's, so a unique violation rolls back only this
    // UPDATE instead of aborting the enclosing transaction.
    let renamed = db::transaction(async |_| {
        db::query!("UPDATE folders SET name = {to}, updated_at = {now} WHERE user_id = {user_id} AND name = {from}")
            .update()
            .await
    })
    .await;

    match renamed {
        Ok(rows) => Ok(rows > 0),
        Err(error) if db::is_unique_violation(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

/// Delete the account's folders with these names, returning how many it had. Their subscriptions
/// stay, unfiled.
pub async fn delete(user_id: i64, names: &[&str]) -> laravel::Result<u64> {
    if names.is_empty() {
        return Ok(0);
    }

    db::query!("DELETE FROM folders WHERE user_id = {user_id} AND name IN ({...names})")
        .delete()
        .await
}
