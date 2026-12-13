use laravel::prelude::*;
use serde::Serialize;

use super::wire::{self, Item, READING_LIST};
use crate::actions::streams;
use crate::http::reader_api::{Form, bad_request};
use crate::models::User;

const MAX_ITEMS: usize = 1_000;

#[derive(Serialize)]
pub struct StreamContents {
    id: &'static str,
    updated: i64,
    items: Vec<Item>,
    #[serde(skip_serializing_if = "Option::is_none")]
    continuation: Option<String>,
}

/// Read a stream's entries in full, as Newsboat does with `stream/contents/feed%2F42`.
pub async fn show(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let stream = request
        .route("stream")
        .or_else(|| form.first("s"))
        .unwrap_or(READING_LIST);
    let Some(selection) = wire::filtered_stream(Some(stream), &form, user.id) else {
        return Ok(bad_request());
    };
    let page = streams::entries(user.id, &selection, &wire::window(&form, MAX_ITEMS)).await?;

    Ok(Json(StreamContents {
        id: READING_LIST,
        updated: laravel::now().timestamp().as_second(),
        items: page.items.into_iter().map(Item::from).collect(),
        continuation: page.continuation.map(|id| id.to_string()),
    })
    .into_response())
}
