use laravel::http::NoContent;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::invalid;

use super::folder_name;
use crate::actions::entry_states;
use crate::actions::streams::{Scope, Selection};
use crate::models::User;

/// Mark a reader page's stream read: every unread entry that arrived by `cutoff`, the `as_of` of the page
/// the reader saw. One stream is named: a feed, a folder, the starred page, or `all: true`, since marking
/// every entry read can't be undone.
#[laravel::input]
#[validate(authenticated)]
pub struct StreamRead {
    feed: Option<i64>,
    folder: Option<String>,
    #[serde(default)]
    starred: bool,
    #[serde(default)]
    all: bool,
    #[validate(required)]
    cutoff: Timestamp,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<StreamRead>,
) -> laravel::Result<NoContent> {
    let folder = input
        .folder
        .as_deref()
        .map(|name| folder_name("folder", name))
        .transpose()?;
    let selection = match (input.feed, folder, input.starred, input.all) {
        (Some(feed_id), None, false, false) => Selection::of(Scope::Feed(feed_id)),
        (None, Some(name), false, false) => Selection::of(Scope::Folder(name)),
        (None, None, true, false) => Selection::of(Scope::All).starred(true),
        (None, None, false, true) => Selection::of(Scope::All),
        _ => invalid!(all => "Name one stream to mark read: a feed, a folder, the starred page, or all."),
    };
    entry_states::mark_read(user.id, &selection, input.cutoff).await?;

    Ok(NoContent)
}
