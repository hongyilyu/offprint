use laravel::prelude::*;

use crate::actions::entry_states::{self, StateChange};
use crate::actions::streams;
use crate::models::User;

/// Mark an entry read or unread, star or unstar it, or both. A flag left out stays as it is.
#[laravel::input]
#[validate(authenticated)]
pub struct EntryStateChange {
    read: Option<bool>,
    starred: Option<bool>,
}

/// Change the account's state for one of its entries, and go back to the page that changed it.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(entry_id): Params<i64>,
    Valid(input): Valid<EntryStateChange>,
) -> laravel::Result<Redirect> {
    laravel::abort_unless(streams::has_entry(user.id, entry_id).await?, 404)?;
    let change = StateChange {
        read: input.read,
        starred: input.starred,
    };
    entry_states::change(user.id, &[entry_id], change).await?;

    Ok(Redirect::back())
}
