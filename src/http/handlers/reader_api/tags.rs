use laravel::prelude::*;
use serde::Serialize;

use super::wire::{READING_LIST, STARRED, StreamId, label_stream};
use crate::actions::folders;
use crate::http::reader_api::{Form, bad_request, ok};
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

/// Rename a folder, as NetNewsWire's rename-tag does. Renaming a folder the account doesn't have, or
/// onto the name of another of its folders, is a bad request.
pub async fn update(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let (Some(from), Some(to)) = (folder(form.first("s"), user.id), folder(form.first("dest"), user.id)) else {
        return Ok(bad_request());
    };

    if !folders::rename(user.id, &from, &to).await? {
        return Ok(bad_request());
    }

    Ok(ok())
}

/// Delete every folder in `s`, leaving its subscriptions unfiled. A folder the account doesn't have is
/// already gone. NetNewsWire sends `s` without percent-encoding it, so a name with a space arrives as
/// sent, while `+` arrives as a space and `&` ends the name.
pub async fn destroy(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let names: Option<Vec<String>> = form
        .all("s")
        .map(|stream| folder(Some(stream.trim()), user.id))
        .collect();
    let Some(names) = names.filter(|names| !names.is_empty()) else {
        return Ok(bad_request());
    };

    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    folders::delete(user.id, &names).await?;

    Ok(ok())
}

fn folder(stream: Option<&str>, user_id: i64) -> Option<String> {
    match StreamId::parse(stream?, user_id)? {
        StreamId::Label(name) => Some(name),
        _ => None,
    }
}
