use laravel::db::Transaction;

/// An icon stored before a feed's site page became a place to look was found without it, and isn't due
/// again for 30 days. Every feed's icon is made due, so each is checked once more by every rule.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("UPDATE feeds SET icon_due_at = CURRENT_TIMESTAMP")
        .statement()
        .await?;

    Ok(())
}
