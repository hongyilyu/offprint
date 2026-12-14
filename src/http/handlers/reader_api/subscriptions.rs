use laravel::prelude::*;
use serde::Serialize;

use super::wire::{feed_stream, label_stream};
use crate::actions::subscriptions::{self, FeedUrl};
use crate::http::reader_api::{Form, bad_request};
use crate::models::User;

#[derive(Serialize)]
pub struct Subscriptions {
    subscriptions: Vec<Subscription>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    id: String,
    title: String,
    categories: Vec<Category>,
    url: String,
    html_url: String,
}

#[derive(Serialize)]
pub struct Category {
    id: String,
    label: String,
}

/// Quickadd's answer. NetNewsWire reads only `numResults` and `streamId`, and takes the title from the
/// next subscription list.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAddAnswer {
    num_results: u8,
    stream_id: String,
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Subscriptions>> {
    let subscriptions = subscriptions::list(user.id)
        .await?
        .into_iter()
        .map(|listing| Subscription {
            id: feed_stream(listing.feed_id),
            title: listing.title,
            categories: listing
                .folder
                .into_iter()
                .map(|name| Category {
                    id: label_stream(&name),
                    label: name,
                })
                .collect(),
            url: listing.url,
            html_url: listing.site_url.unwrap_or_default(),
        })
        .collect();

    Ok(Json(Subscriptions { subscriptions }))
}

/// Subscribe to a feed URL, as NetNewsWire's quickadd does, answering with the feed's stream id so the
/// client finds it in the next subscription list. Subscribing again answers with the same feed. A URL no
/// account may subscribe to is a bad request, which NetNewsWire reports as it reports `numResults: 0`.
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let Some(query) = form.first("quickadd") else {
        return Ok(bad_request());
    };
    let Some(url) = FeedUrl::parse(query.strip_prefix("feed/").unwrap_or(query)) else {
        return Ok(bad_request());
    };

    let feed_id = subscriptions::quickadd(user.id, &url).await?;

    Ok(Json(QuickAddAnswer {
        num_results: 1,
        stream_id: feed_stream(feed_id),
    })
    .into_response())
}
