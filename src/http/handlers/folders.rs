use laravel::prelude::*;
use laravel::validation::invalid;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

use super::{folder_name, streams};
use crate::actions::folders::{self, FolderName, Rename};
use crate::models::User;

/// What a URL leaves unescaped in a path segment, as `route!` does.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

#[laravel::input]
#[validate(authenticated)]
pub struct FolderChange {
    name: String,
}

/// Rename a folder and open it at its new address, since the old one no longer names a folder.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(name): Params<String>,
    Valid(input): Valid<FolderChange>,
) -> laravel::Result<Redirect> {
    let to = folder_name("name", &input.name)?;
    let from = FolderName::parse(&name).or_abort(404)?;

    match folders::rename(user.id, &from, &to).await? {
        Rename::Renamed => Ok(Redirect::to(format!(
            "/app/folders/{}",
            utf8_percent_encode(to.as_str(), SEGMENT)
        ))),
        Rename::Missing => Err(laravel::abort(404)),
        Rename::Taken => invalid!(name => "You already have a folder with this name."),
    }
}

/// Delete a folder, leaving its subscriptions unfiled, and open every article.
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params(name): Params<String>,
) -> laravel::Result<Redirect> {
    let name = FolderName::parse(&name).or_abort(404)?;
    let deleted = folders::delete(user.id, &name).await?;
    laravel::abort_unless(deleted, 404)?;

    Ok(redirect!(streams::index))
}
