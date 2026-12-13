use laravel::db;

/// Rename one of the account's folders. Returns `false`, changing nothing, when the account has no
/// folder named `from` or already has one named `to`.
pub async fn rename(user_id: i64, from: &str, to: &str) -> laravel::Result<bool> {
    if from == to {
        return Ok(true);
    }
    let now = laravel::now().timestamp();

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

/// Delete the account's folders with these names. Their subscriptions stay, unfiled.
pub async fn delete(user_id: i64, names: &[&str]) -> laravel::Result<()> {
    if names.is_empty() {
        return Ok(());
    }

    db::query!("DELETE FROM folders WHERE user_id = {user_id} AND name IN ({...names})")
        .delete()
        .await?;

    Ok(())
}
