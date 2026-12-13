use laravel::prelude::*;
use serde::Serialize;

use super::wire::{feed_stream, feed_url, label_stream};
use crate::actions::subscriptions;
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
    icon_url: &'static str,
}

#[derive(Serialize)]
pub struct Category {
    id: String,
    label: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAdd {
    num_results: u8,
    query: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'static str>,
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
            icon_url: "",
        })
        .collect();

    Ok(Json(Subscriptions { subscriptions }))
}

/// Subscribe to a feed URL, as NetNewsWire's quickadd does, answering with the feed's stream id so the
/// client finds it in the next subscription list. Subscribing again answers with the same feed. The
/// feed is fetched by the next poll, not during the request.
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let Some(query) = form.first("quickadd") else {
        return Ok(bad_request());
    };
    let Some(url) = feed_url(query.strip_prefix("feed/").unwrap_or(query)) else {
        return Ok(Json(QuickAdd {
            num_results: 0,
            query: query.to_owned(),
            stream_id: None,
            stream_name: None,
            error: Some("not a public http or https feed URL"),
        })
        .into_response());
    };

    let subscribed = subscriptions::subscribe(user.id, url).await?;

    Ok(Json(QuickAdd {
        num_results: 1,
        query: query.to_owned(),
        stream_id: Some(feed_stream(subscribed.feed_id)),
        stream_name: Some(subscribed.title),
        error: None,
    })
    .into_response())
}
