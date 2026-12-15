use laravel::prelude::*;
use laravel::validation::{InvalidInput, Sometimes, invalid};

use super::{optional_folder_name, streams};
use crate::actions::subscriptions::{self, Change, FeedUrl, Filing, Retitle, SubscriptionTitle};
use crate::models::{Subscription, User};

#[laravel::input]
#[validate(authenticated)]
pub struct NewSubscription {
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

/// Subscribe to a feed URL and open its page, sharing the feed with every account that subscribes to it and
/// fetching a feed no account reads yet first, during the request when it can be, so the page opens with its
/// own title and entries. Otherwise its title is its URL until the next poll fetches it. A site's page typed
/// in as the address, which that fetch finds isn't a feed, is refused with no subscription and no folder
/// made.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<NewSubscription>,
) -> laravel::Result<Redirect> {
    let Some(url) = FeedUrl::parse(&input.url) else {
        invalid!(url => "Enter the address of a feed on the public web, starting with http:// or https://.");
    };
    let folder = optional_folder_name("folder", input.folder.as_deref())?;

    let Some(feed_id) = subscriptions::add(user.id, &url, folder.as_ref()).await? else {
        invalid!(url => "That address isn't a feed. Enter the address of the site's RSS or Atom feed.");
    };

    Ok(Redirect::to(format!("/app/feeds/{feed_id}")))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(feed_id): Params<i64>,
    Valid(input): Valid<SubscriptionChange>,
) -> laravel::Result<Redirect> {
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
        .map(|name| optional_folder_name("folder", name.as_deref()))
        .transpose()?;
    let file = match &folder {
        Some(Some(name)) => Filing::In(name),
        Some(None) => Filing::Unfile,
        None => Filing::Keep,
    };
    let change = Change { leave: None, file };

    let subscribed = subscriptions::change(user.id, feed_id, retitle, &change).await?;
    laravel::abort_unless(subscribed, 404)?;

    Ok(Redirect::back())
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params(feed_id): Params<i64>,
) -> laravel::Result<Redirect> {
    let unsubscribed = subscriptions::unsubscribe(user.id, feed_id).await?;
    laravel::abort_unless(unsubscribed, 404)?;

    Ok(redirect!(streams::index))
}

fn subscription_title(field: &str, raw: &str) -> laravel::Result<SubscriptionTitle> {
    SubscriptionTitle::parse(raw).ok_or_else(|| {
        let refused = format!(
            "A title can't be empty, and can have at most {} characters and no NUL character.",
            Subscription::MAX_TITLE_CHARS
        );
        InvalidInput::new().with(field, refused).into()
    })
}
