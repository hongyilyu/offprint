use laravel::db;

/// One of an account's subscriptions, with its display title and folder.
#[derive(Debug, db::FromRow)]
pub struct Listing {
    pub feed_id: i64,
    pub title: String,
    pub url: String,
    pub site_url: Option<String>,
    pub folder: Option<String>,
}

/// The account's subscriptions, by folder and then title.
pub async fn list(user_id: i64) -> laravel::Result<Vec<Listing>> {
    db::query!(
        "SELECT s.feed_id, COALESCE(s.title, f.title) AS title, f.url, f.site_url, fo.name AS folder
         FROM subscriptions s
         JOIN feeds f ON f.id = s.feed_id
         LEFT JOIN folders fo ON fo.id = s.folder_id
         WHERE s.user_id = {user_id}
         ORDER BY fo.name NULLS FIRST, COALESCE(s.title, f.title), s.feed_id"
    )
    .select_as()
    .await
}
