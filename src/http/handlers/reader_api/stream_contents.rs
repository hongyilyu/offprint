use laravel::prelude::*;
use serde::Serialize;

use super::wire::{self, Item};
use crate::actions::streams;
use crate::http::reader_api::{Form, bad_request};
use crate::models::User;

const MAX_ITEMS: usize = 1_000;

#[derive(Serialize)]
pub struct StreamContents {
    items: Vec<Item>,
}

/// Read a stream's entries in full, as Newsboat does with `stream/contents/feed%2F42`.
pub async fn show(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let Some(selection) = wire::filtered_stream(request.route("stream"), &form) else {
        return Ok(bad_request());
    };
    let page = streams::entries(user.id, &selection, &wire::window(&form, MAX_ITEMS)).await?;

    Ok(Json(StreamContents {
        items: page.items.into_iter().map(Item::from).collect(),
    })
    .into_response())
}
