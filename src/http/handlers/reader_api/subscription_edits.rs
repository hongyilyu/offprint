use laravel::prelude::*;

use super::wire::{StreamId, label};
use crate::actions::subscriptions::{self, Change, Filing, Retitle, SubscriptionTitle};
use crate::http::reader_api::{Form, bad_request, ok};
use crate::models::User;

/// Unsubscribe, rename or refile subscriptions, as `ac` says, for each feed in `s`.
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let streams: Vec<&str> = form.all("s").map(str::trim).collect();
    if streams.is_empty() {
        return Ok(bad_request());
    }

    match form.first("ac") {
        Some("edit") => edit(&user, &streams, &form).await,
        Some("unsubscribe") => unsubscribe(&user, &streams).await,
        _ => Ok(bad_request()),
    }
}

/// Leave the folder in `r`, file in the folder in `a`, and rename to the `t` paired with each `s`, for
/// every feed or none. A feed the account doesn't subscribe to is a bad request, as in FreshRSS and
/// Miniflux.
async fn edit(user: &User, streams: &[&str], form: &Form) -> laravel::Result<Response> {
    let (Some(feed_ids), Some(titles), Ok(leave), Ok(file)) = (
        feeds(streams, user.id),
        titles(form),
        label(form.first("r"), user.id),
        label(form.first("a"), user.id),
    ) else {
        return Ok(bad_request());
    };
    let titled: Vec<(i64, Retitle)> = feed_ids
        .into_iter()
        .enumerate()
        .map(|(index, feed_id)| {
            let title = titles.get(index).and_then(Option::as_ref);
            (feed_id, title.map_or(Retitle::Keep, Retitle::Own))
        })
        .collect();
    let change = Change {
        leave: leave.as_ref(),
        file: file.as_ref().map_or(Filing::Keep, Filing::In),
    };

    if !subscriptions::change(user.id, &titled, &change).await? {
        return Ok(bad_request());
    }

    Ok(ok())
}

/// Unsubscribe from every listed feed. One the account doesn't subscribe to is already gone, which
/// spares NetNewsWire an error when another device removed it first.
async fn unsubscribe(user: &User, streams: &[&str]) -> laravel::Result<Response> {
    let Some(feed_ids) = feeds(streams, user.id) else {
        return Ok(bad_request());
    };
    subscriptions::unsubscribe(user.id, &feed_ids).await?;

    Ok(ok())
}

/// The feed ids of every stream, or `None` when one isn't a `feed/<id>` stream.
fn feeds(streams: &[&str], user_id: i64) -> Option<Vec<i64>> {
    streams
        .iter()
        .map(|stream| match StreamId::parse(stream, user_id) {
            Some(StreamId::Feed(feed_id)) => Some(feed_id),
            _ => None,
        })
        .collect()
}

/// Every `t`, an empty one leaving its subscription's title as it is, or `None` when one can't be
/// stored.
fn titles(form: &Form) -> Option<Vec<Option<SubscriptionTitle>>> {
    form.all("t")
        .map(|raw| match raw.trim() {
            "" => Some(None),
            title => SubscriptionTitle::parse(title).map(Some),
        })
        .collect()
}
