use laravel::auth::RequestGuard;
use laravel::container::singleton;
use laravel::prelude::*;

use crate::actions::app_passwords;
use crate::models::User;

/// Authenticates Google Reader clients by the token in `Authorization: GoogleLogin auth=<token>`.
#[singleton]
pub struct GoogleLogin;

impl RequestGuard for GoogleLogin {
    type User = User;

    async fn user(&self, request: &Request) -> laravel::Result<Option<User>> {
        match google_login_token(request) {
            Some(token) => app_passwords::user_for_token(token).await,
            None => Ok(None),
        }
    }
}

/// The token in a `GoogleLogin` header, accepting any case and extra blanks.
pub fn google_login_token(request: &Request) -> Option<&str> {
    let header = request.header("authorization")?;
    let (scheme, credentials) = header.split_once([' ', '\t'])?;
    if !scheme.eq_ignore_ascii_case("GoogleLogin") {
        return None;
    }

    let (key, value) = credentials.trim_start_matches([' ', '\t']).split_once('=')?;
    if !key.eq_ignore_ascii_case("auth") {
        return None;
    }

    let token = value.trim();

    (!token.is_empty()).then_some(token)
}
