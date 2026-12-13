use laravel::prelude::*;
use serde::Serialize;

use super::wire::{READING_LIST, STARRED, label, label_stream};
use crate::actions::folders::{self, FolderName};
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
    let (Ok(Some(from)), Ok(Some(to))) = (label(form.first("s"), user.id), label(form.first("dest"), user.id)) else {
        return Ok(bad_request());
    };

    if !folders::rename(user.id, &from, &to).await? {
        return Ok(bad_request());
    }

    Ok(ok())
}

/// Delete every folder in `s`, leaving its subscriptions unfiled. A folder the account doesn't have is
/// already gone.
///
/// NetNewsWire sends `s` last and without percent-encoding it, so decoding misreads a name with `&`,
/// `+` or `%`: `News & Politics` decodes as `News `. A client that encodes its values writes `user%2F`
/// where NetNewsWire writes `user/`, and a folder's name can't change how its stream id starts, so an
/// `s` that starts with a literal `user/` names one folder with the rest of the body, whatever that
/// holds, and nothing in it is decoded.
pub async fn destroy(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let names = match unencoded_stream(&request) {
        Some(stream) => label(Some(stream), user.id).ok().flatten().map(|name| vec![name]),
        None => decoded_labels(&Form::of(&request), user.id),
    };
    let Some(names) = names else {
        return Ok(bad_request());
    };
    folders::delete(user.id, &names).await?;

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
    let rest = body[start + 2..].trim_end_matches(['\r', '\n']);

    rest.starts_with("user/").then_some(rest)
}

/// The folder every decoded `s` names, or `None` when one isn't a label stream a folder can have.
fn decoded_labels(form: &Form, user_id: i64) -> Option<Vec<FolderName>> {
    let names: Option<Vec<FolderName>> = form
        .all("s")
        .map(|stream| {
            label(Some(stream.trim_end_matches(['\r', '\n'])), user_id)
                .ok()
                .flatten()
        })
        .collect();

    names.filter(|names| !names.is_empty())
}
