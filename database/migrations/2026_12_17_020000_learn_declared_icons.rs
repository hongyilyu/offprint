use laravel::db::Transaction;

/// A feed with no declared icon recorded may declare one offprint has never read: one is recorded only
/// from a modified document, which a feed that answers `304` never sends. So every feed with none
/// recorded has its validators dropped, and its next poll is answered in full. That costs a feed that
/// declares none one full fetch. For one that declares an icon, the poll records it and makes it due.
///
/// A feed with a declared icon recorded may have got it after its icon was last checked, so its icon is
/// made due, in ten minutes and not at once. That gives the deploy time to stop the release it replaces
/// first: a check that release had under way when it stopped would leave its feed waiting the 48 hours
/// its claim set.
///
/// The release before this one keeps what this sets through a poll or a check under way while it runs:
/// its `304` keeps the validators a feed has now, and its check keeps a due date set since its claim.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("UPDATE feeds SET etag = NULL, last_modified = NULL WHERE declared_icon IS NULL")
        .statement()
        .await?;
    tx.query(
        "UPDATE feeds SET icon_due_at = CURRENT_TIMESTAMP + INTERVAL '10 minutes'
         WHERE declared_icon IS NOT NULL",
    )
    .statement()
    .await?;

    Ok(())
}
