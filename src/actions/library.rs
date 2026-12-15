use std::collections::HashMap;

use serde::Serialize;

use crate::actions::feeds::Status;
use crate::actions::{subscriptions, unread_counts};

/// The account's feeds and folders, as the reader's sidebar lists them.
#[derive(Serialize)]
pub struct Library {
    subscriptions: Vec<SubscriptionRow>,
    folders: Vec<FolderRow>,
}

/// A subscription with its unread count, and where its feed's polling stands so the reader can say when a
/// feed failed and when it's tried again.
#[derive(Serialize)]
struct SubscriptionRow {
    feed_id: i64,
    title: String,
    url: String,
    folder: Option<String>,
    unread: i64,
    status: Status,
}

/// One of the account's folders, by name.
#[derive(Serialize)]
struct FolderRow {
    name: String,
    unread: i64,
}

pub async fn for_user(user_id: i64) -> laravel::Result<Library> {
    let counts = unread_counts::for_user(user_id).await?;
    let unread: HashMap<i64, i64> = counts
        .feeds
        .into_iter()
        .map(|(feed_id, count)| (feed_id, count.unread))
        .collect();
    let now = laravel::now().timestamp();

    let subscriptions = subscriptions::list(user_id)
        .await?
        .into_iter()
        .map(|listing| SubscriptionRow {
            unread: unread.get(&listing.feed_id).copied().unwrap_or_default(),
            status: Status::of(now, &listing),
            feed_id: listing.feed_id,
            title: listing.title,
            url: listing.url,
            folder: listing.folder,
        })
        .collect();
    let folders = counts
        .folders
        .into_iter()
        .map(|(name, count)| FolderRow {
            name,
            unread: count.unread,
        })
        .collect();

    Ok(Library { subscriptions, folders })
}
