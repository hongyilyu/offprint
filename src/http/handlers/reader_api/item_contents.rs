use laravel::prelude::*;
use serde::Serialize;

use super::wire::{self, Item, READING_LIST};
use crate::actions::streams;
use crate::http::reader_api::{Form, MAX_ITEM_IDS, bad_request};
use crate::models::User;

#[derive(Serialize)]
pub struct ItemContents {
    id: &'static str,
    updated: i64,
    items: Vec<Item>,
}

/// Read entries in full by id, as NetNewsWire does after listing ids, dropping ids the account can't see.
pub async fn index(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let sent: Vec<&str> = form.all("i").collect();
    if sent.is_empty() || sent.len() > MAX_ITEM_IDS {
        return Ok(bad_request());
    }

    let ids: Vec<i64> = sent.into_iter().filter_map(wire::item_id).collect();
    let entries = streams::entries_by_id(user.id, &ids, wire::order(&form)).await?;

    Ok(Json(ItemContents {
        id: READING_LIST,
        updated: laravel::now().timestamp().as_second(),
        items: entries.into_iter().map(Item::from).collect(),
    })
    .into_response())
}
