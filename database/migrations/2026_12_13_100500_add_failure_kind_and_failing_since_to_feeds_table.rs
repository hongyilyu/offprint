use laravel::db::Transaction;

/// What kind of failure a failing feed's last refresh had, so a reader is told it in fixed words, and
/// since when its refreshes have failed.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("feeds", |table| {
            table.jsonb("failure_kind").nullable();
            table.timestamp("failing_since").nullable();
        })
        .await
}
