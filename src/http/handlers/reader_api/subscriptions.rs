use laravel::prelude::*;
use serde::Serialize;

use super::wire::{feed_stream, label_stream};
use crate::actions::feeds;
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
    icon_url: &'static str,
}

#[derive(Serialize)]
pub struct Category {
    id: String,
    label: String,
}

/// Quickadd's answer, whose `numResults` says which outcome it carries.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAddAnswer {
    num_results: u8,
    query: String,
    #[serde(flatten)]
    outcome: QuickAdd,
}

#[derive(Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub enum QuickAdd {
    Found { stream_id: String, stream_name: String },
    NotFound { error: &'static str },
}

impl QuickAddAnswer {
    fn new(query: &str, outcome: QuickAdd) -> Json<Self> {
        Json(Self {
            num_results: u8::from(matches!(outcome, QuickAdd::Found { .. })),
            query: query.to_owned(),
            outcome,
        })
    }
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
/// client finds it in the next subscription list. Subscribing again answers with the same feed. A feed
/// no account had subscribed to is fetched during the request when it can be, so the answer names it by
/// its own title and the client's first sync, which follows at once, finds its entries.
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let Some(query) = form.first("quickadd") else {
        return Ok(bad_request());
    };
    let Some(url) = FeedUrl::parse(query.strip_prefix("feed/").unwrap_or(query)) else {
        let refused = QuickAdd::NotFound {
            error: "not a public http or https feed URL",
        };
        return Ok(QuickAddAnswer::new(query, refused).into_response());
    };

    let mut subscribed = subscriptions::subscribe(user.id, &url, None).await?;
    if subscribed.new_feed && feeds::refresh_new_feed(subscribed.feed_id).await {
        subscribed.title = subscriptions::title(user.id, subscribed.feed_id).await?;
    }
    let found = QuickAdd::Found {
        stream_id: feed_stream(subscribed.feed_id),
        stream_name: subscribed.title,
    };

    Ok(QuickAddAnswer::new(query, found).into_response())
}
