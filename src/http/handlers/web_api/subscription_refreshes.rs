use laravel::prelude::*;

use super::subscriptions::listed_one;
use crate::actions::feeds::{self, InRequest, REFRESH_NOW_AFTER_SECONDS, RefreshNow};
use crate::models::{Subscription, User};

/// "Fetch now": refresh one of the account's feeds while the reader waits, at most about 10 seconds, and
/// answer with its row of the subscription list: `200` once refreshed, whether it fetched or failed, or
/// `202` when the refresh outlived the wait or couldn't start, because another refresh holds the poller's
/// lock or the account fetched during a request in the last minute, and the next tick answers it, or the
/// running tick does when its batch holds the feed it hasn't claimed yet. A refresh of the feed, or a
/// press, in the last minute, by anyone, answers `429` with when to try again.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(feed_id): Params<i64>,
) -> laravel::Result<Response> {
    let subscribed = Subscription::query()
        .filter(Subscription::user_id.eq(user.id) & Subscription::feed_id.eq(feed_id))
        .exists()
        .await?;
    laravel::abort_unless(subscribed, 404)?;

    let status = match feeds::refresh_now(user.id, feed_id).await? {
        RefreshNow::Ran(InRequest::Fetched | InRequest::Failed(_)) => StatusCode::OK,
        RefreshNow::Ran(InRequest::TimedOut | InRequest::LockHeld | InRequest::OverBudget) => StatusCode::ACCEPTED,
        RefreshNow::TooSoon { seconds } => {
            let unit = if seconds == 1 { "second" } else { "seconds" };
            let message = format!(
                "This feed was checked or asked for in the last {REFRESH_NOW_AFTER_SECONDS} seconds. Try again in {seconds} {unit}."
            );
            return Err(laravel::abort_with(429, message).with_header("retry-after", seconds.to_string()));
        }
    };
    let Some(subscription) = listed_one(user.id, feed_id).await? else {
        return Err(laravel::abort(404));
    };

    Ok(Json(subscription).with_status(status))
}
