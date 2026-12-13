use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::http::NoContent;
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::{ValidRequest, invalid};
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

/// Sign the browser in, allowing five failed attempts a minute for each email and address. A browser
/// signed in as another account signs that one out first, which ends its remember cookie too, so the
/// browser can't fall back to it once this session ends. A failed attempt keeps whoever is signed in.
pub async fn store(auth: Auth<User>, login: ValidRequest<Login>) -> laravel::Result<Json<Session>> {
    let limit = Limit::per_minute(5);
    let key = format!("browser-login:{}|{}", login.email, login.request().ip());
    rate_limit::check(&key, limit).await??;

    let Some(user) = auth.validate(&login.email, &login.password).await? else {
        rate_limit::hit(&key, limit).await?;
        invalid!(email => "These credentials do not match our records.");
    };
    rate_limit::clear(&key).await?;
    if auth.user().await?.is_some_and(|signed_in| signed_in.id != user.id) {
        auth.logout().await?;
    }
    auth.login(&user).remember(login.remember).await?;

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
