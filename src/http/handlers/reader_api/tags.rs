use laravel::prelude::*;
use serde::Serialize;

use super::wire::{label, label_stream};
use crate::actions::folders::{self, Rename};
use crate::http::reader_api::{Form, bad_request, ok};
use crate::models::{Folder, User};

#[derive(Serialize)]
pub struct Tags {
    tags: Vec<Tag>,
}

#[derive(Serialize)]
pub struct Tag {
    id: String,
}

/// List every folder the account owns, empty ones included.
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Tags>> {
    let folders = Folder::query()
        .filter(Folder::user_id.eq(user.id))
        .order_by(Folder::name)
        .pluck(Folder::name)
        .await?;

    let tags = folders.iter().map(|name| Tag { id: label_stream(name) }).collect();

    Ok(Json(Tags { tags }))
}

/// Rename a folder, as NetNewsWire's rename-tag does. Renaming a folder the account doesn't have, or
/// onto the name of another of its folders, is a bad request.
pub async fn update(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let (Ok(Some(from)), Ok(Some(to))) = (label(form.first("s")), label(form.first("dest"))) else {
        return Ok(bad_request());
    };

    if folders::rename(user.id, &from, &to).await? != Rename::Renamed {
        return Ok(bad_request());
    }

    Ok(ok())
}

/// Delete the folder in `s`, leaving its subscriptions unfiled. A folder the account doesn't have is
/// already gone.
///
/// NetNewsWire sends `s` last and without percent-encoding it, so decoding misreads a name with `&`,
/// `+` or `%`: `News & Politics` decodes as `News `. So `s` must start with a literal `user/`, and it
/// names one folder with the rest of the body, whatever that holds, and nothing in it is decoded.
pub async fn destroy(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let Some(name) = unencoded_stream(&request).and_then(|stream| label(Some(stream)).ok().flatten()) else {
        return Ok(bad_request());
    };
    folders::delete(user.id, &name).await?;

    Ok(ok())
}

/// The raw rest of the body from the value of its first `s` field, when that value starts with a
/// literal `user/`, as NetNewsWire sends it.
fn unencoded_stream(request: &Request) -> Option<&str> {
    let body = std::str::from_utf8(request.content()?).ok()?;
    let start = if body.starts_with("s=") {
        0
    } else {
        body.find("&s=")? + 1
    };
    let rest = &body[start + 2..];

    rest.starts_with("user/").then_some(rest)
}
