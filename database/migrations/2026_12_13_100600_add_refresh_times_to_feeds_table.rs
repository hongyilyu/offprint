use laravel::db::Transaction;

/// When a feed's last refresh started or ended, when a reader asked for a refresh the next tick runs, and
/// a failing feed's kind and since kept together.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("feeds", |table| {
            table.timestamp("last_refresh_at").nullable();
            table.timestamp("refresh_requested_at").nullable();
        })
        .await?;

    tx.query(
        "ALTER TABLE feeds ADD CONSTRAINT feeds_failing_since_with_kind
         CHECK ((failure_kind IS NULL) = (failing_since IS NULL))",
    )
    .statement()
    .await?;

    Ok(())
}
