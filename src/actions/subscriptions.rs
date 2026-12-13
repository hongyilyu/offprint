use std::collections::HashSet;

use laravel::db;
use url::Url;

use crate::actions::feeds::outbound;
use crate::models::Feed;

#[derive(Debug, db::FromRow)]
pub struct Listing {
    pub feed_id: i64,
    pub title: String,
    pub url: String,
    pub site_url: Option<String>,
    pub folder: Option<String>,
}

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

/// A URL an account may subscribe to: a public `http` or `https` URL with no NUL, short enough for the
/// unique index on `feeds.url`. Only trimming normalizes it, so the full URL, query string included,
/// names the shared feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedUrl(String);

impl FeedUrl {
    pub fn parse(raw: &str) -> Option<Self> {
        let url = raw.trim();
        if url.contains('\0') || url.len() > Feed::MAX_URL_BYTES {
            return None;
        }
        outbound::check(&Url::parse(url).ok()?).ok()?;

        Some(Self(url.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The account's subscription to a feed, as quickadd reports it.
#[derive(Debug, db::FromRow)]
pub struct Subscribed {
    pub feed_id: i64,
    pub title: String,
}

/// Subscribe the account to the feed at `url`, sharing the feed's row with every other account that
/// subscribes to the same URL. A feed seen for the first time is due for its first fetch at once.
/// Subscribing again changes nothing.
pub async fn subscribe(user_id: i64, url: &FeedUrl) -> laravel::Result<Subscribed> {
    let feed_id = shared_feed(url.as_str()).await?;
    let now = laravel::now().timestamp();

    db::query!(
        "INSERT INTO subscriptions (user_id, feed_id, created_at, updated_at)
         VALUES ({user_id}, {feed_id}, {now}, {now})
         ON CONFLICT (user_id, feed_id) DO NOTHING"
    )
    .insert()
    .await?;

    let subscribed = db::query!(
        "SELECT s.feed_id, COALESCE(s.title, f.title) AS title
         FROM subscriptions s JOIN feeds f ON f.id = s.feed_id
         WHERE s.user_id = {user_id} AND s.feed_id = {feed_id}"
    )
    .select_one_as()
    .await?;

    Ok(subscribed.expect("the subscription was just written"))
}

/// The id of the feed row for `url`, inserting it when no account has subscribed to it yet.
///
/// The lookup is a statement of its own because, under READ COMMITTED, a statement that waited on a
/// concurrent insert of the same URL can't see that row in its own snapshot...
async fn shared_feed(url: &str) -> laravel::Result<i64> {
    let now = laravel::now().timestamp();

    let inserted = db::query!(
        "INSERT INTO feeds (url, title, next_fetch_at, created_at, updated_at)
         VALUES ({url}, {url}, {now}, {now}, {now})
         ON CONFLICT (url) DO NOTHING
         RETURNING id"
    )
    .insert_returning_id()
    .await?;
    if let Some(feed_id) = inserted {
        return Ok(feed_id);
    }

    let existing = db::query!("SELECT id FROM feeds WHERE url = {url}")
        .scalar::<i64>()
        .await?;

    Ok(existing.expect("a feed with this URL exists after the conflicting insert"))
}

/// A change to subscriptions, applied in Google Reader's order: leave a folder, file them in a folder,
/// then rename each. A subscription is in at most one folder, so filing it replaces its folder.
#[derive(Debug)]
pub struct Change<'a> {
    pub leave: Option<&'a str>,
    pub file: Option<&'a str>,
}

/// Apply the change to the account's subscriptions to these feeds, renaming each to the title paired
/// with it, and create the folder they're filed in on demand. It's all or nothing: it returns `false`,
/// changing nothing, when the account doesn't subscribe to one of the feeds.
pub async fn change(user_id: i64, titled: &[(i64, Option<&str>)], change: &Change<'_>) -> laravel::Result<bool> {
    let feed_ids: Vec<i64> = titled.iter().map(|(feed_id, _)| *feed_id).collect();
    let distinct = feed_ids.iter().collect::<HashSet<_>>().len();

    db::transaction(async |_| {
        let now = laravel::now().timestamp();
        let subscribed = db::query!(
            "SELECT feed_id FROM subscriptions WHERE user_id = {user_id} AND feed_id IN ({...feed_ids}) FOR UPDATE"
        )
        .select()
        .await?;
        if subscribed.len() != distinct {
            return Ok(false);
        }

        if let Some(name) = change.leave {
            db::query!(
                "UPDATE subscriptions s SET folder_id = NULL, updated_at = {now}
                 FROM folders fo
                 WHERE s.user_id = {user_id} AND s.feed_id IN ({...feed_ids})
                   AND fo.id = s.folder_id AND fo.name = {name}"
            )
            .update()
            .await?;
        }
        if let Some(name) = change.file {
            let folder_id = folder(user_id, name).await?;
            db::query!(
                "UPDATE subscriptions SET folder_id = {folder_id}, updated_at = {now}
                 WHERE user_id = {user_id} AND feed_id IN ({...feed_ids})"
            )
            .update()
            .await?;
        }
        for (feed_id, title) in titled {
            if let Some(title) = title.filter(|title| !title.is_empty()) {
                db::query!(
                    "UPDATE subscriptions SET title = {title}, updated_at = {now}
                     WHERE user_id = {user_id} AND feed_id = {feed_id}"
                )
                .update()
                .await?;
            }
        }

        Ok(true)
    })
    .await
}

/// Remove the account's subscriptions to these feeds, ignoring feeds it doesn't subscribe to. Its read
/// and starred states stay, so subscribing again restores them, and other accounts keep the feed.
pub async fn unsubscribe(user_id: i64, feed_ids: &[i64]) -> laravel::Result<()> {
    if feed_ids.is_empty() {
        return Ok(());
    }

    db::query!("DELETE FROM subscriptions WHERE user_id = {user_id} AND feed_id IN ({...feed_ids})")
        .delete()
        .await?;

    Ok(())
}

async fn folder(user_id: i64, name: &str) -> laravel::Result<i64> {
    let now = laravel::now().timestamp();

    let inserted = db::query!(
        "INSERT INTO folders (user_id, name, created_at, updated_at)
         VALUES ({user_id}, {name}, {now}, {now})
         ON CONFLICT (user_id, name) DO NOTHING
         RETURNING id"
    )
    .insert_returning_id()
    .await?;
    if let Some(folder_id) = inserted {
        return Ok(folder_id);
    }

    let existing = db::query!("SELECT id FROM folders WHERE user_id = {user_id} AND name = {name}")
        .scalar::<i64>()
        .await?;

    Ok(existing.expect("a folder with this name exists after the conflicting insert"))
}
