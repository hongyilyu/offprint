use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use laravel::str;
use laravel::time::Timestamp;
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

    let found = db::query!(
        "SELECT EXISTS (SELECT 1 FROM app_passwords p JOIN users u ON u.id = p.user_id
                        WHERE u.email = {email} AND p.secret_hash = {secret_hash})"
    )
    .scalar::<bool>()
    .await?;

    Ok(found.unwrap_or_default().then(|| auth_token(secret)))
}

#[derive(db::FromRow)]
struct TokenOwner {
    app_password_id: i64,
    user_id: i64,
    last_used_at: Option<Timestamp>,
}

/// Find the account an auth token belongs to, recording its app password's use at most once an hour.
pub async fn user_for_token(token: &str) -> laravel::Result<Option<User>> {
    let token_hash = digest(token);

    let owner: Option<TokenOwner> = db::query!(
        "SELECT id AS app_password_id, user_id, last_used_at FROM app_passwords WHERE token_hash = {token_hash}"
    )
    .select_one_as()
    .await?;

    let Some(owner) = owner else {
        return Ok(None);
    };

    let now = laravel::now().timestamp();
    if owner.last_used_at.is_none_or(|at| at < now - 1.hour()) {
        db::query!("UPDATE app_passwords SET last_used_at = {now} WHERE id = {owner.app_password_id}")
            .update()
            .await?;
    }

    User::find(owner.user_id).await
}

/// The auth token for an app password: derived from the secret so it never needs storing in the clear.
fn auth_token(secret: &str) -> String {
    digest(&format!("offprint:auth:{secret}"))
}

fn digest(secret: &str) -> String {
    hex::encode(Sha256::digest(secret))
}
