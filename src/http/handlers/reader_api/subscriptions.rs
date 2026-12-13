use laravel::prelude::*;
use serde::Serialize;

use super::wire::{feed_stream, label_stream};
use crate::actions::subscriptions;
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
