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

/// The token in the `Authorization: GoogleLogin auth=<token>` header both clients send.
fn google_login_token(request: &Request) -> Option<&str> {
    request.header("authorization")?.strip_prefix("GoogleLogin auth=")
}
