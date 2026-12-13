use laravel::prelude::*;
use serde::Serialize;

use super::wire::{self, Reading};
use crate::actions::streams::{self, Page};
use crate::http::reader_api::{Form, bad_request};
use crate::models::User;

const MAX_IDS: usize = 10_000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRefs {
    item_refs: Vec<ItemRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    continuation: Option<String>,
}

#[derive(Serialize)]
pub struct ItemRef {
    id: String,
}

/// Page through the ids of a stream's entries, as NetNewsWire does to reconcile unread and starred sets.
pub async fn index(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let Some(reading) = wire::reading(form.first("s"), &form, user.id) else {
        return Ok(bad_request());
    };

    let page = match reading {
        Reading::Entries(selection) => streams::ids(user.id, &selection, &wire::window(&form, MAX_IDS)).await?,
        Reading::Nothing => Page::default(),
    };

    Ok(Json(ItemRefs {
        item_refs: page.items.iter().map(|id| ItemRef { id: id.to_string() }).collect(),
        continuation: page.continuation.map(|id| id.to_string()),
    })
    .into_response())
}
