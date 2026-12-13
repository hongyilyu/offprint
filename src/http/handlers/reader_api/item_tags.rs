use laravel::prelude::*;

use super::{Form, MAX_ITEM_IDS, bad_request, has_action_token, ok, wire};
use crate::actions::entry_states;
use crate::models::User;

/// Mark items read or unread and star or unstar them. Unknown tags and ids the account can't see
/// change nothing, because NetNewsWire retries a failed status change forever.
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    if !has_action_token(&request, &form)? {
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    }

    let sent: Vec<&str> = form.all("i").collect();
    if sent.len() > MAX_ITEM_IDS {
        return Ok(bad_request());
    }

    let ids: Vec<i64> = sent.into_iter().filter_map(wire::item_id).collect();
    let change = wire::state_change(form.all("a"), form.all("r"), user.id);
    entry_states::change(user.id, &ids, change).await?;

    Ok(ok())
}
