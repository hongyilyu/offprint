use laravel::prelude::*;

use super::entries::{self, Entry};
use crate::actions::entry_states::{self, StateChange};
use crate::models::User;

/// Mark an entry read or unread, star or unstar it, or both. A flag left out stays as it is.
#[laravel::input]
#[validate(authenticated)]
pub struct EntryStateChange {
    read: Option<bool>,
    starred: Option<bool>,
}

/// Change the account's state for one entry and answer with the entry as it is now.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(entry_id): Params<i64>,
    Valid(input): Valid<EntryStateChange>,
) -> laravel::Result<Json<Entry>> {
    let change = StateChange {
        read: input.read,
        starred: input.starred,
    };
    entry_states::change(user.id, &[entry_id], change).await?;

    Ok(Json(Entry::from(entries::visible(&user, entry_id).await?)))
}
