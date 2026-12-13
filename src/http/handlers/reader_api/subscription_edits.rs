use laravel::prelude::*;

use super::wire::{StreamId, feed_url};
use crate::actions::subscriptions::{self, Change};
use crate::http::reader_api::{Form, bad_request, ok, sql_text};
use crate::models::User;

/// Subscribe, unsubscribe, rename or refile subscriptions, as `ac` says, for each feed in `s`.
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let streams: Vec<&str> = form.all("s").map(str::trim).collect();
    if streams.is_empty() {
        return Ok(bad_request());
    }

    match form.first("ac") {
        Some("edit") => edit(&user, &streams, &form).await,
        Some("unsubscribe") => unsubscribe(&user, &streams).await,
        Some("subscribe") => subscribe(&user, &streams, &form).await,
        _ => Ok(bad_request()),
    }
}

/// Leave the folder in `r`, file in the folder in `a`, and rename to the `t` paired with each `s`. A
/// feed the account doesn't subscribe to is a bad request, as in FreshRSS and Miniflux.
async fn edit(user: &User, streams: &[&str], form: &Form) -> laravel::Result<Response> {
    let (Some(feed_ids), Some(titles)) = (feeds(streams, user.id), titles(form)) else {
        return Ok(bad_request());
    };
    let leave = folder(form.first("r"), user.id);
    let file = folder(form.first("a"), user.id);

    for (index, feed_id) in feed_ids.into_iter().enumerate() {
        let change = Change {
            leave: leave.as_deref(),
            file: file.as_deref(),
            title: titles.get(index).copied(),
        };
        if !subscriptions::change(user.id, feed_id, &change).await? {
            return Ok(bad_request());
        }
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

/// Subscribe to each `s=feed/<url>`, as quickadd does, with its `t` and the folder in `a`. FreshRSS
/// skips `s=feed/<id>`, which names a feed that already exists.
async fn subscribe(user: &User, streams: &[&str], form: &Form) -> laravel::Result<Response> {
    let Some(titles) = titles(form) else {
        return Ok(bad_request());
    };
    let file = folder(form.first("a"), user.id);

    for (index, stream) in streams.iter().enumerate() {
        let target = stream.strip_prefix("feed/").unwrap_or(stream);
        if !target.is_empty() && target.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let Some(url) = feed_url(target) else {
            return Ok(bad_request());
        };

        let subscribed = subscriptions::subscribe(user.id, url).await?;
        let change = Change {
            leave: None,
            file: file.as_deref(),
            title: titles.get(index).copied(),
        };
        subscriptions::change(user.id, subscribed.feed_id, &change).await?;
    }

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

/// Every `t`, trimmed, or `None` when one can't be stored.
fn titles(form: &Form) -> Option<Vec<&str>> {
    form.all("t").map(|title| sql_text(title.trim())).collect()
}

/// The folder a label stream names. Any other stream names no folder and is ignored.
fn folder(stream: Option<&str>, user_id: i64) -> Option<String> {
    match StreamId::parse(stream?, user_id)? {
        StreamId::Label(name) => Some(name),
        _ => None,
    }
}
