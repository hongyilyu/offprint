use laravel::prelude::*;

use crate::http::guards::google_login_token;
use crate::http::reader_api::{action_token, text};

/// Issue the write token `T` that edit requests send back.
pub async fn show(request: Request) -> laravel::Result<Response> {
    let auth_token = google_login_token(&request).or_abort(401)?;

    Ok(text(StatusCode::OK, format!("{}\n", action_token(auth_token)?)))
}
