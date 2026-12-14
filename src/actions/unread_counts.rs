use std::collections::BTreeMap;

use laravel::db;

use crate::models::Folder;

/// The account's unread counts per subscribed feed and per folder, empty ones included.
#[derive(Debug)]
pub struct UnreadCounts {
    pub feeds: Vec<(i64, i64)>,
    pub folders: BTreeMap<String, i64>,
}

#[derive(db::FromRow)]
struct FeedCount {
    feed_id: i64,
    folder: Option<String>,
    unread: i64,
}

pub async fn for_user(user_id: i64) -> laravel::Result<UnreadCounts> {
    let rows: Vec<FeedCount> = db::query!(
        "SELECT s.feed_id, fo.name AS folder, COUNT(e.id) AS unread
         FROM subscriptions s
         LEFT JOIN folders fo ON fo.id = s.folder_id
         LEFT JOIN account_entries e ON e.user_id = s.user_id AND e.feed_id = s.feed_id AND NOT e.is_read
         WHERE s.user_id = {user_id}
         GROUP BY s.feed_id, fo.name
         ORDER BY s.feed_id"
    )
    .select_as()
    .await?;

    let mut folders: BTreeMap<String, i64> = Folder::query()
        .filter(Folder::user_id.eq(user_id))
        .pluck(Folder::name)
        .await?
        .into_iter()
        .map(|name| (name, 0))
        .collect();
    let mut feeds = Vec::with_capacity(rows.len());

    for row in rows {
        if let Some(folder) = row.folder {
            *folders.entry(folder).or_default() += row.unread;
        }
        feeds.push((row.feed_id, row.unread));
    }

    Ok(UnreadCounts { feeds, folders })
}
