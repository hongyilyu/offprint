use laravel::http::NoContent;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::invalid;

use super::folder_name;
use crate::actions::entry_states;
use crate::models::User;

/// Mark a reader page's stream read: every unread entry that arrived by `cutoff`, the `as_of` of the page
/// the reader saw. The stream is named: a feed, a folder, the starred page, or `all: true`, since marking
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
    if let Some(name) = &input.folder {
        folder_name("folder", name)?;
    }
    if input.feed.is_none() && input.folder.is_none() && !input.starred && !input.all {
        invalid!(all => "Name the stream to mark read: a feed, a folder, the starred page, or all.");
    }
    let selection = super::stream(input.feed, input.folder, input.starred);
    entry_states::mark_read(user.id, &selection, input.cutoff).await?;

    Ok(NoContent)
}
