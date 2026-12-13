use laravel::prelude::*;

use super::wire::{self, Reading, StreamId};
use super::{Form, bad_request, has_action_token, ok};
use crate::actions::entry_states;
use crate::models::User;

/// Mark a stream read up to a cutoff, as Newsboat does for a feed or its Starred list.
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    if !has_action_token(&request, &form)? {
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    }

    let stream = form.first("s").map(str::trim).and_then(|s| StreamId::parse(s, user.id));
    let (Some(reading), Some(cutoff)) = (stream.and_then(StreamId::reading), wire::cutoff(form.first("ts"))) else {
        return Ok(bad_request());
    };

    if let Reading::Entries(selection) = reading {
        entry_states::mark_read(user.id, &selection, cutoff).await?;
    }

    Ok(ok())
}
