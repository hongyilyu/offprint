use laravel::prelude::*;

use crate::actions::{app_passwords, sql_text};
use crate::http::reader_api::{Form, text};

/// Sign a native client in with the account email and an app password.
pub async fn store(request: Request) -> laravel::Result<Response> {
    let form = Form::body(&request);
    let email = form.first("Email").and_then(sql_text).unwrap_or_default();
    let secret = form.first("Passwd").unwrap_or_default();

    let Some(token) = app_passwords::sign_in(email, secret).await? else {
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    };

    Ok(text(StatusCode::OK, format!("Auth={token}\n")))
}
