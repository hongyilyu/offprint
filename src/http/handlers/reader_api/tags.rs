use laravel::prelude::*;
use serde::Serialize;

use super::wire::{READING_LIST, STARRED, label_stream};
use crate::models::{Folder, User};

#[derive(Serialize)]
pub struct Tags {
    tags: Vec<Tag>,
}

#[derive(Serialize)]
pub struct Tag {
    id: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
}

/// List the starred and reading-list states and every folder the account owns, empty ones included.
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Tags>> {
    let folders = Folder::query()
        .filter(Folder::user_id.eq(user.id))
        .order_by(Folder::name)
        .pluck(Folder::name)
        .await?;

    let states = [STARRED, READING_LIST].map(|id| Tag {
        id: id.to_owned(),
        kind: None,
    });
    let folders = folders.iter().map(|name| Tag {
        id: label_stream(name),
        kind: Some("folder"),
    });

    Ok(Json(Tags {
        tags: states.into_iter().chain(folders).collect(),
    }))
}
