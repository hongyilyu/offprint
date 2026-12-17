use laravel::db::Transaction;

/// An icon stored before a feed's site page became a place to look was found without it, and isn't due
/// again for 30 days. Every feed's icon is made due, so each is checked again with the page to look on.
/// Due in ten minutes and not at once: the release before this one runs until this one has started, and
/// its tick would spend the checks without the page.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("UPDATE feeds SET icon_due_at = CURRENT_TIMESTAMP + INTERVAL '10 minutes'")
        .statement()
        .await?;

    Ok(())
}
