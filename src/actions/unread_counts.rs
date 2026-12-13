use std::collections::BTreeMap;

use laravel::db;
use laravel::time::Timestamp;

use crate::models::Folder;

/// How many entries are unread, and when the newest of them arrived.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Count {
    pub unread: i64,
    pub newest: Option<Timestamp>,
}

/// The account's unread counts per subscribed feed, per folder (empty ones included) and overall.
#[derive(Debug)]
pub struct UnreadCounts {
    pub feeds: Vec<(i64, Count)>,
    pub folders: BTreeMap<String, Count>,
    pub total: Count,
}

#[derive(db::FromRow)]
struct FeedCount {
    feed_id: i64,
    folder: Option<String>,
    unread: i64,
    newest: Option<Timestamp>,
}

pub async fn for_user(user_id: i64) -> laravel::Result<UnreadCounts> {
    let rows: Vec<FeedCount> = db::query!(
        "SELECT s.feed_id, fo.name AS folder,
                COUNT(e.id) FILTER (WHERE NOT COALESCE(st.is_read, false)) AS unread,
                MAX(e.first_seen_at) FILTER (WHERE NOT COALESCE(st.is_read, false)) AS newest
         FROM subscriptions s
         LEFT JOIN folders fo ON fo.id = s.folder_id
         LEFT JOIN entries e ON e.feed_id = s.feed_id
         LEFT JOIN entry_states st ON st.entry_id = e.id AND st.user_id = s.user_id
         WHERE s.user_id = {user_id}
         GROUP BY s.feed_id, fo.name
         ORDER BY s.feed_id"
    )
    .select_as()
    .await?;

    let mut folders: BTreeMap<String, Count> = Folder::query()
        .filter(Folder::user_id.eq(user_id))
        .pluck(Folder::name)
        .await?
        .into_iter()
        .map(|name| (name, Count::default()))
        .collect();
    let mut total = Count::default();
    let mut feeds = Vec::with_capacity(rows.len());

    for row in rows {
        let count = Count {
            unread: row.unread,
            newest: row.newest,
        };
        if let Some(folder) = row.folder {
            folders.entry(folder).or_default().add(count);
        }
        total.add(count);
        feeds.push((row.feed_id, count));
    }

    Ok(UnreadCounts { feeds, folders, total })
}

impl Count {
    fn add(&mut self, other: Self) {
        self.unread += other.unread;
        self.newest = self.newest.max(other.newest);
    }
}
