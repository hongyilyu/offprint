use laravel::auth::RequestGuard;
use laravel::container::singleton;
use laravel::prelude::*;
use percent_encoding::percent_decode_str;

use crate::actions::app_passwords;
use crate::models::User;

/// Authenticates Google Reader clients by the token in `Authorization: GoogleLogin auth=<token>`.
#[singleton]
pub struct GoogleLogin;

impl RequestGuard for GoogleLogin {
    type User = User;

    async fn user(&self, request: &Request) -> laravel::Result<Option<User>> {
        match google_login_token(request) {
            Some(token) => app_passwords::user_for_token(&token).await,
            None => Ok(None),
        }
    }
}

/// The token in a `GoogleLogin` header, accepting any case, extra blanks, quotes and percent-encoding.
pub fn google_login_token(request: &Request) -> Option<String> {
    let header = request.header("authorization")?;
    let (scheme, credentials) = header.split_once([' ', '\t'])?;
    if !scheme.eq_ignore_ascii_case("GoogleLogin") {
        return None;
    }

    let (key, value) = credentials.trim_start_matches([' ', '\t']).split_once('=')?;
    if !key.eq_ignore_ascii_case("auth") {
        return None;
    }

    let value = value.trim();
    let value = value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or(value);
    let token = percent_decode_str(value).decode_utf8().ok()?;

    (!token.is_empty()).then(|| token.into_owned())
}
