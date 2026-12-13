use laravel::db::Transaction;

/// The files each entry carries, and the view that shows an account its entries with them.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("entries", |table| {
            table.jsonb("enclosures").default("[]");
        })
        .await?;

    // A replaced view keeps its columns in order, so the new one goes last...
    tx.query(
        "CREATE OR REPLACE VIEW account_entries AS
         SELECT s.user_id, e.id, e.feed_id, e.url, e.title, e.author, e.content_html, e.published_at,
                e.first_seen_at, COALESCE(s.title, f.title) AS feed_title, f.site_url,
                fo.name AS folder, COALESCE(st.is_read, false) AS is_read,
                COALESCE(st.is_starred, false) AS is_starred, e.enclosures
         FROM subscriptions s
         JOIN entries e ON e.feed_id = s.feed_id
         JOIN feeds f ON f.id = s.feed_id
         LEFT JOIN folders fo ON fo.id = s.folder_id
         LEFT JOIN entry_states st ON st.user_id = s.user_id AND st.entry_id = e.id",
    )
    .statement()
    .await?;

    Ok(())
}
