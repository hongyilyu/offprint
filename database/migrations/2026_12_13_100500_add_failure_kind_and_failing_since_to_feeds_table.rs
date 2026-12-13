use laravel::db::Transaction;

/// What kind of failure a failing feed's last refresh had, so a reader is told it in fixed words, and
/// since when its refreshes have failed.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("feeds", |table| {
            table.jsonb("failure_kind").nullable();
            table.timestamp("failing_since").nullable();
        })
        .await?;

    // A feed failing before this migration has no kind, which its `last_error` text can't be trusted to
    // give, so it's due at once and its next refresh records one.
    tx.query("UPDATE feeds SET next_fetch_at = LEAST(next_fetch_at, now() AT TIME ZONE 'UTC') WHERE last_error IS NOT NULL")
        .statement()
        .await?;

    Ok(())
}
