use serde::Serialize;

use crate::actions::feeds::Status;
use crate::actions::{subscriptions, unread_counts};

/// The account's feeds and folders, as the reader's sidebar lists them.
#[derive(Serialize)]
pub struct Library {
    subscriptions: Vec<SubscriptionRow>,
    folders: Vec<FolderRow>,
}

/// A subscription with its unread count, where its feed's polling stands so the reader can say why a
/// feed is failing and when it's tried again, and the path of its feed's icon when offprint stores one, so
/// the sidebar never asks for an icon that isn't there.
#[derive(Serialize)]
struct SubscriptionRow {
    feed_id: i64,
    title: String,
    url: String,
    folder: Option<String>,
    unread: i64,
    status: Status,
    icon_url: Option<String>,
}

#[derive(Serialize)]
struct FolderRow {
    name: String,
    unread: i64,
}

pub async fn for_user(user_id: i64) -> laravel::Result<Library> {
    let counts = unread_counts::for_user(user_id).await?;

    let subscriptions = subscriptions::list(user_id)
        .await?
        .into_iter()
        .map(|listing| SubscriptionRow {
            unread: counts.feeds.get(&listing.feed_id).copied().unwrap_or_default(),
            status: Status::of(&listing),
            feed_id: listing.feed_id,
            title: listing.title,
            url: listing.url,
            folder: listing.folder,
            icon_url: listing.icon_key.map(|key| format!("/feed-icons/{key}")),
        })
        .collect();
    let folders = counts
        .folders
        .into_iter()
        .map(|(name, unread)| FolderRow { name, unread })
        .collect();

    Ok(Library { subscriptions, folders })
}
