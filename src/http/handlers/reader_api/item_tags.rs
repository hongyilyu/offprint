use laravel::prelude::*;

use super::wire;
use crate::actions::entry_states;
use crate::http::reader_api::{Form, MAX_ITEM_IDS, ok};
use crate::models::User;

/// Mark items read or unread and star or unstar them. Unknown tags and ids the account can't see
/// change nothing, because NetNewsWire retries a failed status change forever.
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let sent: Vec<&str> = form.all("i").collect();
    laravel::abort_if(sent.len() > MAX_ITEM_IDS, 400)?;

    let ids: Vec<i64> = sent.into_iter().filter_map(wire::item_id).collect();
    let change = wire::state_change(form.all("a"), form.all("r"));
    entry_states::change(user.id, &ids, change).await?;

    Ok(ok())
}
