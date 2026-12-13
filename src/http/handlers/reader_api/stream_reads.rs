use laravel::prelude::*;

use super::wire;
use crate::actions::entry_states;
use crate::http::reader_api::{Form, bad_request, ok};
use crate::models::User;

/// Mark a stream read up to a cutoff, as Newsboat does for a feed or its Starred list.
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let (Some(selection), Some(cutoff)) = (wire::stream(form.first("s"), user.id), wire::cutoff(form.first("ts")))
    else {
        return Ok(bad_request());
    };
    entry_states::mark_read(user.id, &selection, cutoff).await?;

    Ok(ok())
}
