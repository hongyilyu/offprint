use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::validation::invalid;

use super::optional_folder_name;
use crate::actions::streams::Scope;
use crate::actions::{feeds, subscriptions};
use crate::models::User;

/// The feeds to refresh, named as `stream-reads` names a stream: a feed, a folder, or `all: true`.
#[laravel::input]
#[validate(authenticated)]
pub struct FeedRefresh {
    feed: Option<i64>,
    folder: Option<String>,
    #[serde(default)]
    all: bool,
}

/// Refresh the account's feeds in the named scope while the reader waits, at most
/// [`feeds::REQUEST_REFRESH_SECONDS`], then answer with no content.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<FeedRefresh>,
) -> laravel::Result<StatusCode> {
    let folder = optional_folder_name(input.folder.as_deref())?;
    let scope = match (input.feed, folder, input.all) {
        (Some(feed_id), None, false) => Scope::Feed(feed_id),
        (None, Some(name), false) => Scope::Folder(name),
        (None, None, true) => Scope::All,
        _ => invalid!(all => "Name the feeds to refresh: a feed, a folder, or all."),
    };
    let feed_ids = subscriptions::feed_ids(user.id, &scope).await?.or_abort(404)?;
    feeds::refresh_in_request(&feed_ids).await?;

    Ok(StatusCode::NO_CONTENT)
}
