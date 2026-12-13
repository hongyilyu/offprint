use std::collections::HashMap;

use laravel::http::{Created, NoContent};
use laravel::prelude::*;
use laravel::validation::Sometimes;
use serde::Serialize;

use super::{feed_url, folder_name, subscription_title};
use crate::actions::feeds::Status;
use crate::actions::subscriptions::{self, Change, Filing};
use crate::actions::unread_counts;
use crate::models::User;

#[derive(Serialize)]
pub struct Subscriptions {
    subscriptions: Vec<Subscription>,
}

/// A subscription with its unread count, and where its feed's polling stands so the reader can say
/// when a feed failed and when it's tried again.
#[derive(Serialize)]
pub struct Subscription {
    feed_id: i64,
    title: String,
    url: String,
    site_url: Option<String>,
    folder: Option<String>,
    unread: i64,
    status: Status,
}

#[derive(Serialize)]
pub struct Subscribed {
    feed_id: i64,
    title: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct NewSubscription {
    #[validate(required)]
    url: String,
    folder: Option<String>,
}

/// A rename, a move to a folder, or a move out of any folder with `folder: null`. A field left out stays.
#[laravel::input]
#[validate(authenticated)]
pub struct SubscriptionChange {
    #[validate(required)]
    title: Sometimes<String>,
    folder: Sometimes<Option<String>>,
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Subscriptions>> {
    let unread: HashMap<i64, i64> = unread_counts::for_user(user.id)
        .await?
        .feeds
        .into_iter()
        .map(|(feed_id, count)| (feed_id, count.unread))
        .collect();

    let subscriptions = subscriptions::list(user.id)
        .await?
        .into_iter()
        .map(|listing| Subscription {
            unread: unread.get(&listing.feed_id).copied().unwrap_or_default(),
            status: Status::of(listing.last_fetched_at, listing.next_fetch_at, listing.last_error),
            feed_id: listing.feed_id,
            title: listing.title,
            url: listing.url,
            site_url: listing.site_url,
            folder: listing.folder,
        })
        .collect();

    Ok(Json(Subscriptions { subscriptions }))
}

/// Subscribe to a feed URL as quickadd does, sharing the feed with every account that subscribes to it. The
/// next poll fetches it, so its title is its URL until then.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<NewSubscription>,
) -> laravel::Result<Created<Subscribed>> {
    let url = feed_url("url", &input.url)?;
    let folder = input
        .folder
        .as_deref()
        .map(|name| folder_name("folder", name))
        .transpose()?;

    let subscribed = subscriptions::subscribe(user.id, &url, None).await?;
    if let Some(folder) = folder {
        let change = Change {
            leave: None,
            file: Filing::In(folder),
        };
        subscriptions::change(user.id, &[(subscribed.feed_id, None)], &change).await?;
    }

    Ok(Created(Subscribed {
        feed_id: subscribed.feed_id,
        title: subscribed.title,
    }))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(feed_id): Params<i64>,
    Valid(input): Valid<SubscriptionChange>,
) -> laravel::Result<NoContent> {
    let title = input
        .title
        .present()
        .map(|title| subscription_title("title", title))
        .transpose()?;
    let file = match input.folder.present() {
        Some(Some(name)) => Filing::In(folder_name("folder", name)?),
        Some(None) => Filing::Unfile,
        None => Filing::Keep,
    };
    let change = Change { leave: None, file };

    let subscribed = subscriptions::change(user.id, &[(feed_id, title.as_ref())], &change).await?;
    laravel::abort_unless(subscribed, 404)?;

    Ok(NoContent)
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params(feed_id): Params<i64>,
) -> laravel::Result<NoContent> {
    let removed = subscriptions::unsubscribe(user.id, &[feed_id]).await?;
    laravel::abort_unless(removed > 0, 404)?;

    Ok(NoContent)
}
