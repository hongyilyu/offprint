use laravel::http::NoContent;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Serialize;

use super::folder_name;
use crate::actions::folders::{self, FolderName};
use crate::actions::unread_counts;
use crate::models::{Folder, User};

#[derive(Serialize)]
pub struct Folders {
    folders: Vec<FolderCount>,
}

#[derive(Serialize)]
pub struct FolderCount {
    name: String,
    unread: i64,
}

#[laravel::input]
#[validate(authenticated)]
pub struct FolderChange {
    #[validate(required)]
    name: String,
}

/// Every folder the account owns, empty ones included, by name.
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Folders>> {
    let folders = unread_counts::for_user(user.id)
        .await?
        .folders
        .into_iter()
        .map(|(name, count)| FolderCount {
            name,
            unread: count.unread,
        })
        .collect();

    Ok(Json(Folders { folders }))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(name): Params<String>,
    Valid(input): Valid<FolderChange>,
) -> laravel::Result<NoContent> {
    let to = folder_name("name", &input.name)?;
    let from = FolderName::parse(&name);
    let owned = match &from {
        Some(from) => {
            Folder::query()
                .filter(Folder::user_id.eq(user.id) & Folder::name.eq(from.as_str()))
                .exists()
                .await?
        }
        None => false,
    };
    let Some(from) = from.filter(|_| owned) else {
        return Err(laravel::abort(404));
    };

    if !folders::rename(user.id, &from, &to).await? {
        invalid!(name => "You already have a folder with this name.");
    }

    Ok(NoContent)
}

/// Delete a folder, leaving its subscriptions unfiled.
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params(name): Params<String>,
) -> laravel::Result<NoContent> {
    let deleted = match FolderName::parse(&name) {
        Some(name) => folders::delete(user.id, &[name]).await?,
        None => 0,
    };
    laravel::abort_unless(deleted > 0, 404)?;

    Ok(NoContent)
}
