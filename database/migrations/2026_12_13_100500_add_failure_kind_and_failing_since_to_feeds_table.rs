use laravel::db::Transaction;

/// What kind of failure a failing feed's last refresh had, so a reader is told it in fixed words, since
/// when its refreshes have failed, when its last refresh started or ended, and when a reader asked for a
/// refresh the next tick runs.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("feeds", |table| {
            table.jsonb("failure_kind").nullable();
            table.timestamp("failing_since").nullable();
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

    // A feed failing before this migration has no kind, which its `last_error` text can't be trusted to
    // give, so it's due at once and its next refresh records one.
    tx.query("UPDATE feeds SET next_fetch_at = LEAST(next_fetch_at, now() AT TIME ZONE 'UTC') WHERE last_error IS NOT NULL")
        .statement()
        .await?;

    Ok(())
}
