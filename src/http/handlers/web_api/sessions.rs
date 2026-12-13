use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::http::NoContent;
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::ValidRequest;
use serde::Serialize;

use crate::models::User;

#[derive(Serialize)]
pub struct Session {
    user: Account,
}

#[derive(Serialize)]
pub struct Account {
    id: i64,
    name: String,
    email: String,
}

/// Signing in with the account password, which only the browser uses: native clients sign in with an app
/// password through ClientLogin.
#[laravel::input]
#[validate(anyone)]
pub struct Login {
    #[transform(lowercase)]
    #[validate(required, email)]
    email: String,
    #[validate(required)]
    password: Password,
    #[serde(default)]
    remember: bool,
}

pub async fn show(Authenticated(user): Authenticated<User>) -> Json<Session> {
    Json(Session::of(user))
}

/// Sign the browser in, allowing five failed attempts a minute for each email and address.
pub async fn store(auth: Auth<User>, login: ValidRequest<Login>) -> laravel::Result<Json<Session>> {
    let limit = Limit::per_minute(5);
    let key = format!("browser-login:{}|{}", login.email, login.request().ip());
    rate_limit::check(&key, limit).await??;

    let signed_in = auth
        .attempt(&login.email, &login.password)
        .remember(login.remember)
        .await;
    let user = match signed_in {
        Ok(user) => user,
        Err(error) => {
            rate_limit::hit(&key, limit).await?;
            return Err(error);
        }
    };
    rate_limit::clear(&key).await?;

    Ok(Json(Session::of(user)))
}

pub async fn destroy(auth: Auth<User>) -> laravel::Result<NoContent> {
    auth.logout().await?;

    Ok(NoContent)
}

impl Session {
    fn of(user: User) -> Self {
        Self {
            user: Account {
                id: user.id,
                name: user.name,
                email: user.email,
            },
        }
    }
}
