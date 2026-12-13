use laravel::db::{self, col};
use laravel::model::create;
use laravel::prelude::*;
use laravel::str;
use sha2::{Digest, Sha256};

use crate::models::{AppPassword, User, normalize_email};

/// Create a native client credential for the account, returning the secret, which is never stored.
pub async fn issue(user: &User, label: &str) -> laravel::Result<String> {
    let secret = str::random(32);

    create!(AppPassword {
        user,
        label,
        secret_hash: digest(&secret),
        token_hash: digest(&auth_token(&secret)),
    })
    .await?;

    Ok(secret)
}

/// Delete the account's app password with the label, which also invalidates its auth token.
pub async fn revoke(user: &User, label: &str) -> laravel::Result<bool> {
    let deleted = AppPassword::query()
        .filter(AppPassword::user_id.eq(user.id) & AppPassword::label.eq(label))
        .delete()
        .await?;

    Ok(deleted > 0)
}

/// Exchange an account email and app password for the app password's auth token. Every sign-in
/// with the same app password gets the same token, so a new device never signs out another.
pub async fn sign_in(email: &str, secret: &str) -> laravel::Result<Option<String>> {
    let email = normalize_email(email);
    let secret_hash = digest(secret);

    let found = db::table("app_passwords as p")
        .join("users as u", col("u.id").eq(col("p.user_id")))
        .filter(col("u.email").eq(email) & col("p.secret_hash").eq(secret_hash))
        .exists()
        .await?;

    Ok(found.then(|| auth_token(secret)))
}

/// Find the account an auth token belongs to, recording its app password's use at most once an hour.
pub async fn user_for_token(token: &str) -> laravel::Result<Option<User>> {
    let token_hash = digest(token);

    let Some(app_password) = AppPassword::first_where(AppPassword::token_hash.eq(token_hash)).await? else {
        return Ok(None);
    };

    let now = laravel::now().timestamp();
    if app_password.last_used_at.is_none_or(|at| at < now - 1.hour()) {
        db::query!("UPDATE app_passwords SET last_used_at = {now} WHERE id = {app_password.id}")
            .update()
            .await?;
    }

    User::find(app_password.user_id).await
}

/// The auth token for an app password: derived from the secret so it never needs storing in the clear.
fn auth_token(secret: &str) -> String {
    digest(&format!("offprint:auth:{secret}"))
}

fn digest(secret: &str) -> String {
    hex::encode(Sha256::digest(secret))
}
