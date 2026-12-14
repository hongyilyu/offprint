use laravel::prelude::*;

use crate::actions::feeds;
use crate::models::{Subscription, User};

/// "Fetch now": refresh one of the account's feeds while the reader waits, at most about 10 seconds, then go
/// back to the page, whose library says how the refresh went. A refresh that outlives the wait, or meets
/// another holding the poller's lock, leaves the library as it stood.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(feed_id): Params<i64>,
) -> laravel::Result<Redirect> {
    let subscribed = Subscription::query()
        .filter(Subscription::user_id.eq(user.id) & Subscription::feed_id.eq(feed_id))
        .exists()
        .await?;
    laravel::abort_unless(subscribed, 404)?;

    feeds::refresh_in_request(feed_id).await?;

    Ok(Redirect::back())
}
