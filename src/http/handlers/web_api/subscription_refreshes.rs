use laravel::prelude::*;

use super::subscriptions::listed_one;
use crate::actions::feeds::{self, RefreshNow};
use crate::models::{Subscription, User};

/// "Fetch now": refresh one of the account's feeds while the reader waits, at most about 10 seconds, and
/// answer with its row of the subscription list: `200` once refreshed, or `202` when it's due for the next
/// tick instead, because another refresh holds the poller's lock or this one outlived the wait. A refresh
/// of the feed in the last minute, by anyone, answers `429` with when to try again.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(feed_id): Params<i64>,
) -> laravel::Result<Response> {
    let subscribed = Subscription::first_where(Subscription::user_id.eq(user.id) & Subscription::feed_id.eq(feed_id))
        .await?
        .is_some();
    laravel::abort_unless(subscribed, 404)?;

    let status = match feeds::refresh_now(feed_id).await? {
        RefreshNow::Refreshed => StatusCode::OK,
        RefreshNow::Queued => StatusCode::ACCEPTED,
        RefreshNow::TooSoon { seconds } => {
            let unit = if seconds == 1 { "second" } else { "seconds" };
            let message = format!("This feed was checked less than a minute ago. Try again in {seconds} {unit}.");
            return Err(laravel::abort_with(429, message).with_header("retry-after", seconds.to_string()));
        }
    };
    let Some(subscription) = listed_one(user.id, feed_id).await? else {
        return Err(laravel::abort(404));
    };

    Ok(Json(subscription).with_status(status))
}
