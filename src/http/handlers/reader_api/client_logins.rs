use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};

use crate::actions::{app_passwords, sql_text};
use crate::http::reader_api::{Form, bad_request, text};
use crate::models::normalize_email;

/// Sign a native client in with the account email and an app password.
pub async fn store(request: Request) -> laravel::Result<Response> {
    let form = Form::body(&request);
    let (Some(email), Some(secret)) = (form.first("Email").and_then(sql_text), form.first("Passwd")) else {
        return Ok(bad_request());
    };
    if email.is_empty() || secret.is_empty() {
        return Ok(bad_request());
    }

    let key = format!("client-login:{}|{}", normalize_email(email), request.ip());
    let limit = Limit::per_minute(10);
    rate_limit::check(&key, limit).await??;

    let Some(token) = app_passwords::sign_in(email, secret).await? else {
        rate_limit::hit(&key, limit).await?;
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    };
    rate_limit::clear(&key).await?;

    Ok(text(StatusCode::OK, format!("SID={token}\nLSID=null\nAuth={token}\n")))
}
