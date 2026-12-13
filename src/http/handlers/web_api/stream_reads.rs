use laravel::http::NoContent;
use laravel::prelude::*;
use laravel::time::Timestamp;

use crate::actions::entry_states;
use crate::models::User;

/// Mark a reader page's stream read: every unread entry that arrived by `cutoff`, the `as_of` of the page
/// the reader saw.
#[laravel::input]
#[validate(authenticated)]
pub struct StreamRead {
    feed: Option<i64>,
    folder: Option<String>,
    #[serde(default)]
    starred: bool,
    #[validate(required)]
    cutoff: Timestamp,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<StreamRead>,
) -> laravel::Result<NoContent> {
    let selection = super::stream(input.feed, input.folder, input.starred);
    entry_states::mark_read(user.id, &selection, input.cutoff).await?;

    Ok(NoContent)
}
