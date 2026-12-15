use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};

use crate::actions::{app_passwords, sql_text};
use crate::http::reader_api::{Form, text};
use crate::models::normalize_email;

/// Sign a native client in with the account email and an app password, allowing ten attempts a minute
/// for each email and address and starting the count over on a sign-in.
pub async fn store(request: Request) -> laravel::Result<Response> {
    let form = Form::body(&request);
    let email = form.first("Email").and_then(sql_text).unwrap_or_default();
    let secret = form.first("Passwd").unwrap_or_default();

    // Counted before the secret is tested, so attempts sent at once can't all get past the limit.
    let key = format!("client-login:{}|{}", normalize_email(email), request.ip());
    rate_limit::attempt(&key, Limit::per_minute(10)).await??;

    let Some(token) = app_passwords::sign_in(email, secret).await? else {
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    };
    rate_limit::clear(&key).await?;

    Ok(text(StatusCode::OK, format!("Auth={token}\n")))
}
