//! The web reader's pages, each rendered into the HTML shell Vite builds into `dist/shell/`. The binary embeds
//! the shell apart from the scripts, styles and icon it loads (`dist/reader/`, served as assets), so the shell
//! is only ever served as a page.

use std::collections::HashMap;

use laravel::inertia::{self, Props, RootPage, props};
use laravel::prelude::*;
use laravel::view::Html;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::actions::feeds::Status;
use crate::actions::{subscriptions, unread_counts};
use crate::models::User;

pub struct HandleInertiaRequests;

/// Vite's document for the reader, whose asset names carry their contents' hashes.
fn shell() -> laravel::Result<&'static str> {
    laravel::embed!("dist/shell")
        .get("index.html")
        .and_then(|shell| std::str::from_utf8(shell).ok())
        .ok_or_else(|| {
            laravel::Error::msg("The web reader isn't built: run `npm run build`, then build the server again.")
        })
}

impl inertia::Middleware for HandleInertiaRequests {
    fn root_view(&self, page: &RootPage<'_>) -> laravel::Result<Html> {
        let document = shell()?
            .replacen("</head>", &format!("{}\n</head>", page.head()), 1)
            .replacen(r#"<div id="app"></div>"#, page.body().as_str(), 1);

        Ok(Html::raw(document))
    }

    /// Any change to the reader's assets renames one, and so changes the shell.
    fn version(&self) -> Option<String> {
        shell().ok().map(|shell| hex::encode(&Sha256::digest(shell)[..8]))
    }

    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let user: Option<User> = request.user().await?;
        let user_id = user.as_ref().map(|user| user.id);

        Ok(props! {
            user => user.map(|user| json!({ "email": user.email })),
            if let Some(user_id) = user_id {
                library => inertia::lazy(async move || library(user_id).await),
            }
        })
    }

    fn configure(&self, config: inertia::Config) -> inertia::Config {
        config.encrypt_history(true)
    }

    fn error_page(&self) -> Option<&str> {
        Some("error")
    }
}

/// The account's feeds and folders, as the reader's sidebar lists them.
#[derive(Serialize)]
struct Library {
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

/// One of the account's folders, empty ones included, by name.
#[derive(Serialize)]
struct FolderRow {
    name: String,
    unread: i64,
}

async fn library(user_id: i64) -> laravel::Result<Library> {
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
