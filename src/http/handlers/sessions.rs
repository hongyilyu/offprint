//! Signing the browser in with the account password, which only the browser uses: native clients sign in
//! with an app password through ClientLogin.

use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia::{self, Inertia, Page};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::{ValidRequest, invalid};

use crate::http::handlers::streams;
use crate::models::User;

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

#[laravel::auth::page(login)]
pub async fn create() -> Page {
    inertia::render("login", ())
}

/// Sign the browser in, allowing five attempts a minute for each email and address, starting the count over on a
/// sign-in, and saying so on the form. A browser signed in as another account signs that one out first, which ends
/// its remember cookie too, so the browser can't fall back to it once this session ends. A failed attempt keeps
/// whoever is signed in.
pub async fn store(auth: Auth<User>, inertia: Inertia, login: ValidRequest<Login>) -> laravel::Result<Redirect> {
    // Counted before the password is tested, so attempts sent at once can't all get past the limit.
    let key = format!("browser-login:{}|{}", login.email, login.request().ip());
    if let Err(limited) = rate_limit::attempt(&key, Limit::per_minute(5)).await? {
        invalid!(email => limited.to_string());
    }

    let Some(user) = auth.validate(&login.email, &login.password).await? else {
        invalid!(email => "These credentials do not match our records.");
    };
    rate_limit::clear(&key).await?;
    if auth.user().await?.is_some_and(|signed_in| signed_in.id != user.id) {
        auth.logout().await?;
    }
    auth.login(&user).remember(login.remember).await?;
    inertia.clear_history();

    Ok(Redirect::intended(streams::index, ()))
}

pub async fn destroy(auth: Auth<User>, inertia: Inertia) -> laravel::Result<Redirect> {
    auth.logout().await?;
    inertia.clear_history();

    Ok(redirect!(create))
}
