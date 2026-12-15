use laravel::prelude::*;
use serde::Serialize;

use super::wire::{self, Item, READING_LIST};
use crate::actions::streams;
use crate::http::reader_api::Form;
use crate::models::User;

#[derive(Serialize)]
pub struct ItemContents {
    id: &'static str,
    updated: i64,
    items: Vec<Item>,
}

/// Read entries in full by id, as NetNewsWire does after listing ids, dropping ids the account can't see.
pub async fn index(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<ItemContents>> {
    let form = Form::of(&request);
    let ids: Vec<i64> = form.all("i").filter_map(wire::item_id).collect();
    let entries = streams::entries_by_id(user.id, &ids).await?;

    Ok(Json(ItemContents {
        id: READING_LIST,
        updated: laravel::now().timestamp().as_second(),
        items: entries.into_iter().map(Item::from).collect(),
    }))
}
