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

    async fn user(&self, request: &mut Request) -> laravel::Result<Option<User>> {
        match request
            .header("authorization")
            .and_then(|header| header.strip_prefix("GoogleLogin auth="))
        {
            Some(token) => app_passwords::user_for_token(token).await,
            None => Ok(None),
        }
    }
}
