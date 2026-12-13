use laravel::db::Transaction;

/// One row per entry an account can see, through its subscription to the entry's feed, with the
/// account's title and folder for that feed and its own state. A missing state row reads as unread
/// and unstarred here, and nowhere else.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE VIEW account_entries AS
         SELECT s.user_id, e.id, e.feed_id, e.url, e.title, e.author, e.content_html, e.published_at,
                e.first_seen_at, COALESCE(s.title, f.title) AS feed_title, f.site_url, s.folder_id,
                fo.name AS folder, COALESCE(st.is_read, false) AS is_read,
                COALESCE(st.is_starred, false) AS is_starred
         FROM subscriptions s
         JOIN entries e ON e.feed_id = s.feed_id
         LEFT JOIN feeds f ON f.id = s.feed_id
         LEFT JOIN folders fo ON fo.id = s.folder_id
         LEFT JOIN entry_states st ON st.user_id = s.user_id AND st.entry_id = e.id",
    )
    .statement()
    .await?;

    Ok(())
}
