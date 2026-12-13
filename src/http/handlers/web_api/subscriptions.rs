use std::collections::HashMap;

use laravel::http::{Created, NoContent};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::{Sometimes, invalid};
use serde::Serialize;

use super::{feed_url, folder_name, subscription_title};
use crate::actions::feeds::{InRequest, Status};
use crate::actions::subscriptions::{self, Change, Filing, Listing, Retitle};
use crate::actions::unread_counts;
use crate::models::{FailureKind, User};

#[derive(Serialize)]
pub struct Subscriptions {
    subscriptions: Vec<SubscriptionRow>,
}

/// A subscription with its unread count, and where its feed's polling stands so the reader can say
/// when a feed failed and when it's tried again.
#[derive(Serialize)]
pub struct SubscriptionRow {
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

/// A rename, back to the publisher's title with `title: null`, a move to a folder, or a move out of any
/// folder with `folder: null`. A field left out stays.
#[laravel::input]
#[validate(authenticated)]
pub struct SubscriptionChange {
    title: Sometimes<Option<String>>,
    folder: Sometimes<Option<String>>,
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Subscriptions>> {
    let subscriptions = listed(user.id).await?;

    Ok(Json(Subscriptions { subscriptions }))
}

/// The account's subscription to one feed, as the list shows it.
pub(super) async fn listed_one(user_id: i64, feed_id: i64) -> laravel::Result<Option<SubscriptionRow>> {
    let Some(listing) = subscriptions::find(user_id, feed_id).await? else {
        return Ok(None);
    };
    let unread = unread_counts::for_feed(user_id, feed_id).await?.unread;

    Ok(Some(SubscriptionRow::of(listing, unread, laravel::now().timestamp())))
}

async fn listed(user_id: i64) -> laravel::Result<Vec<SubscriptionRow>> {
    let unread: HashMap<i64, i64> = unread_counts::for_user(user_id)
        .await?
        .feeds
        .into_iter()
        .map(|(feed_id, count)| (feed_id, count.unread))
        .collect();
    let now = laravel::now().timestamp();

    Ok(subscriptions::list(user_id)
        .await?
        .into_iter()
        .map(|listing| {
            let unread = unread.get(&listing.feed_id).copied().unwrap_or_default();
            SubscriptionRow::of(listing, unread, now)
        })
        .collect())
}

impl SubscriptionRow {
    fn of(listing: Listing, unread: i64, now: Timestamp) -> Self {
        Self {
            unread,
            status: Status::of(now, &listing.polling()),
            feed_id: listing.feed_id,
            title: listing.title,
            url: listing.url,
            site_url: listing.site_url,
            folder: listing.folder,
        }
    }
}

/// Subscribe to a feed URL as quickadd does, sharing the feed with every account that subscribes to it and
/// fetching a feed no account reads yet during the request when it can be, so the answer names it by its
/// own title. Otherwise its title is its URL until the next poll fetches it. A site's page typed in as the
/// address, which that fetch finds isn't a feed, is refused: the subscription it made goes, and it's
/// filed in the folder only once it isn't refused, so a refusal makes no folder.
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

    let subscribed = subscriptions::quickadd(user.id, &url).await?;
    if subscribed.first_fetch == Some(InRequest::Failed(FailureKind::NotAFeed)) {
        subscriptions::unsubscribe(user.id, &[subscribed.feed_id]).await?;
        invalid!(url => "That address isn't a feed. Enter the address of the site's RSS or Atom feed.");
    }
    if let Some(name) = &folder {
        let file = Change {
            leave: None,
            file: Filing::In(name),
        };
        subscriptions::change(user.id, &[(subscribed.feed_id, Retitle::Keep)], &file).await?;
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
        .map(|title| {
            title
                .as_deref()
                .map(|title| subscription_title("title", title))
                .transpose()
        })
        .transpose()?;
    let retitle = match &title {
        Some(Some(title)) => Retitle::Own(title),
        Some(None) => Retitle::Publishers,
        None => Retitle::Keep,
    };
    let folder = input
        .folder
        .present()
        .map(|name| name.as_deref().map(|name| folder_name("folder", name)).transpose())
        .transpose()?;
    let file = match &folder {
        Some(Some(name)) => Filing::In(name),
        Some(None) => Filing::Unfile,
        None => Filing::Keep,
    };
    let change = Change { leave: None, file };

    let subscribed = subscriptions::change(user.id, &[(feed_id, retitle)], &change).await?;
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
