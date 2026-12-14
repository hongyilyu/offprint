use laravel::prelude::*;

use super::wire::{StreamId, label};
use crate::actions::subscriptions::{self, Change, Filing, Retitle, SubscriptionTitle};
use crate::http::reader_api::{Form, bad_request, ok};
use crate::models::User;

/// Unsubscribe from, rename or refile the feed in `s`, as `ac` says. NetNewsWire sends one `s` and at
/// most one `t`; only the first of each is read.
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let Some(StreamId::Feed(feed_id)) = form.first("s").and_then(StreamId::parse) else {
        return Ok(bad_request());
    };

    match form.first("ac") {
        Some("edit") => edit(&user, feed_id, &form).await,
        Some("unsubscribe") => unsubscribe(&user, feed_id).await,
        _ => Ok(bad_request()),
    }
}

/// Leave the folder in `r`, file in the folder in `a`, and rename to `t`. A feed the account doesn't
/// subscribe to is a bad request, as in FreshRSS and Miniflux.
async fn edit(user: &User, feed_id: i64, form: &Form) -> laravel::Result<Response> {
    let (Some(title), Ok(leave), Ok(file)) = (title(form.first("t")), label(form.first("r")), label(form.first("a")))
    else {
        return Ok(bad_request());
    };
    let change = Change {
        leave: leave.as_ref(),
        file: file.as_ref().map_or(Filing::Keep, Filing::In),
    };

    let retitle = title.as_ref().map_or(Retitle::Keep, Retitle::Own);

    if !subscriptions::change(user.id, feed_id, retitle, &change).await? {
        return Ok(bad_request());
    }

    Ok(ok())
}

/// Unsubscribe from the feed. One the account doesn't subscribe to is already gone, which spares
/// NetNewsWire an error when another device removed it first.
async fn unsubscribe(user: &User, feed_id: i64) -> laravel::Result<Response> {
    subscriptions::unsubscribe(user.id, feed_id).await?;

    Ok(ok())
}

/// The title in `t`, an absent or empty one leaving the subscription's title as it is, or `None` when it
/// can't be stored.
fn title(raw: Option<&str>) -> Option<Option<SubscriptionTitle>> {
    match raw.unwrap_or_default() {
        "" => Some(None),
        title => SubscriptionTitle::parse(title).map(Some),
    }
}
