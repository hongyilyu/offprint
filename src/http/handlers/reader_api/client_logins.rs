use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};

use crate::actions::{app_passwords, sql_text};
use crate::http::reader_api::{Form, text};
use crate::models::normalize_email;

/// Sign a native client in with the account email and an app password, allowing ten failed attempts a
/// minute for each email and address.
pub async fn store(request: Request) -> laravel::Result<Response> {
    let form = Form::body(&request);
    let email = form.first("Email").and_then(sql_text).unwrap_or_default();
    let secret = form.first("Passwd").unwrap_or_default();

    let limit = Limit::per_minute(10);
    let key = format!("client-login:{}|{}", normalize_email(email), request.ip());
    rate_limit::check(&key, limit).await??;

    let Some(token) = app_passwords::sign_in(email, secret).await? else {
        rate_limit::hit(&key, limit).await?;
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    };
    rate_limit::clear(&key).await?;

    Ok(text(StatusCode::OK, format!("Auth={token}\n")))
}
