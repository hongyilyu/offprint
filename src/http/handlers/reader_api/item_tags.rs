use laravel::prelude::*;

use super::wire;
use crate::actions::entry_states;
use crate::http::reader_api::{Form, ok};
use crate::models::User;

/// Mark items read or unread and star or unstar them. Unknown tags and ids the account can't see
/// change nothing, because NetNewsWire retries a failed status change forever.
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let ids: Vec<i64> = form.all("i").filter_map(wire::item_id).collect();
    let change = wire::state_change(form.all("a"), form.all("r"));
    entry_states::change(user.id, &ids, change).await?;

    Ok(ok())
}
