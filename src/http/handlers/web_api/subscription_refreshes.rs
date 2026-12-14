use laravel::prelude::*;

use super::subscriptions::{SubscriptionRow, listed_one};
use crate::actions::feeds;
use crate::models::{Subscription, User};

/// "Fetch now": refresh one of the account's feeds while the reader waits, at most about 10 seconds, and
/// answer with its row of the subscription list, which says whether it fetched, failed, or is queued for the
/// next tick because the refresh outlived the wait or another refresh holds the poller's lock. A refresh of
/// the feed, or a press, in the last minute, by anyone, answers `429`.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(feed_id): Params<i64>,
) -> laravel::Result<Json<SubscriptionRow>> {
    let subscribed = Subscription::query()
        .filter(Subscription::user_id.eq(user.id) & Subscription::feed_id.eq(feed_id))
        .exists()
        .await?;
    laravel::abort_unless(subscribed, 404)?;

    if !feeds::refresh_now(feed_id).await? {
        let message = "This feed was checked or asked for in the last minute. Try again in a minute.";
        return Err(laravel::abort_with(429, message));
    }

    Ok(Json(listed_one(user.id, feed_id).await?.or_abort(404)?))
}
