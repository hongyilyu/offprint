use laravel::prelude::*;
use serde::Serialize;

use super::wire::{READING_LIST, feed_stream, label_stream, microseconds};
use crate::actions::unread_counts::{self, Count};
use crate::models::User;

#[derive(Serialize)]
pub struct UnreadCounts {
    max: i64,
    unreadcounts: Vec<UnreadCount>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreadCount {
    id: String,
    count: i64,
    newest_item_timestamp_usec: String,
}

/// Count unread entries for every feed and folder, with the reading list last.
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<UnreadCounts>> {
    let counts = unread_counts::for_user(user.id).await?;

    let feeds = counts
        .feeds
        .iter()
        .map(|(feed_id, count)| row(feed_stream(*feed_id), *count));
    let folders = counts
        .folders
        .iter()
        .map(|(name, count)| row(label_stream(name), *count));
    let reading_list = row(READING_LIST.to_owned(), counts.total);

    Ok(Json(UnreadCounts {
        max: counts.total.unread,
        unreadcounts: feeds.chain(folders).chain([reading_list]).collect(),
    }))
}

fn row(id: String, count: Count) -> UnreadCount {
    UnreadCount {
        id,
        count: count.unread,
        newest_item_timestamp_usec: microseconds(count.newest),
    }
}
