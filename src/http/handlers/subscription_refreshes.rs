use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions::feeds;
use crate::models::{Subscription, User};

/// "Fetch now": refresh one of the account's feeds while the reader waits, at most about 10 seconds, then go
/// back to the page, whose library says whether the feed fetched, failed, or is queued for the next tick
/// because the refresh outlived the wait or another refresh holds the poller's lock. A refresh of the feed,
/// or a press, in the last minute, by anyone, is refused under `refresh`.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(feed_id): Params<i64>,
) -> laravel::Result<Redirect> {
    let subscribed = Subscription::query()
        .filter(Subscription::user_id.eq(user.id) & Subscription::feed_id.eq(feed_id))
        .exists()
        .await?;
    laravel::abort_unless(subscribed, 404)?;

    if !feeds::refresh_now(feed_id).await? {
        invalid!(refresh => "This feed was checked or asked for in the last minute. Try again in a minute.");
    }

    Ok(Redirect::back())
}
