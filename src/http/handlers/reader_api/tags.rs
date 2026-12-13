use laravel::prelude::*;
use serde::Serialize;

use super::wire::{READING_LIST, STARRED, label, label_stream};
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
/// NetNewsWire sends `s` last and without percent-encoding it, so the decoded form misreads a name
/// with `&`, `+` or `%`: `News & Politics` decodes as `News `. When the raw rest of the body names one
/// of the account's label streams, that name alone is deleted, so repeating the request, or sending it
/// after another device deleted the folder, can't delete the folder its decoding names instead.
pub async fn destroy(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    if let Ok(Some(name)) = label(unencoded_stream(&request), user.id) {
        folders::delete(user.id, &[&name]).await?;
        return Ok(ok());
    }

    let form = Form::of(&request);
    let names: Option<Vec<String>> = form
        .all("s")
        .map(|stream| {
            label(Some(stream.trim_end_matches(['\r', '\n'])), user.id)
                .ok()
                .flatten()
        })
        .collect();
    let Some(names) = names.filter(|names| !names.is_empty()) else {
        return Ok(bad_request());
    };

    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    folders::delete(user.id, &names).await?;

    Ok(ok())
}

/// The raw rest of the body from the value of its first `s` field, when that's the body's last field,
/// as NetNewsWire sends it. A later `s` or `T` field marks a client that encodes its values.
fn unencoded_stream(request: &Request) -> Option<&str> {
    let body = std::str::from_utf8(request.content()?).ok()?;
    let start = if body.starts_with("s=") {
        0
    } else {
        body.find("&s=")? + 1
    };
    let rest = body[start + 2..].trim_end_matches(['\r', '\n']);

    (!rest.contains("&s=") && !rest.contains("&T=")).then_some(rest)
}
