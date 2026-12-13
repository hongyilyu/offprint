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

    // A feed refreshed before this migration counts its last fetch, or its last failed attempt, which a
    // failure's write left in `updated_at`, as its last refresh, so "Fetch now" waits out the minute
    // after an upgrade as it would have before it.
    tx.query(
        "UPDATE feeds SET last_refresh_at = GREATEST(last_fetched_at, CASE WHEN failure_count > 0 THEN updated_at END)",
    )
    .statement()
    .await?;

    tx.query(
        "UPDATE feeds SET failing_since = CASE WHEN failure_kind IS NULL THEN NULL ELSE updated_at END
         WHERE (failure_kind IS NULL) <> (failing_since IS NULL)",
    )
    .statement()
    .await?;
    tx.query(
        "ALTER TABLE feeds ADD CONSTRAINT feeds_failing_since_with_kind
         CHECK ((failure_kind IS NULL) = (failing_since IS NULL))",
    )
    .statement()
    .await?;

    Ok(())
}
