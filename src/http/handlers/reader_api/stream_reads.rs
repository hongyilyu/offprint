use laravel::prelude::*;

use super::wire;
use crate::actions::entry_states;
use crate::http::reader_api::{Form, ok};
use crate::models::User;

/// Mark every entry of a stream that arrived by now read, as Newsboat does for a feed. Neither client sends
/// a cutoff in `ts`.
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let selection = wire::stream(Form::of(&request).first("s")).or_abort(400)?;
    entry_states::mark_read(user.id, &selection, laravel::now().timestamp()).await?;

    Ok(ok())
}
