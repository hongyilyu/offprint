use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use laravel::str;
use laravel::time::Timestamp;
use sha2::{Digest, Sha256};

use crate::models::{ApiToken, AppPassword, User};

/// Create a native client credential for the account, returning the secret, which is never stored.
pub async fn issue(user: &User, label: &str) -> laravel::Result<(AppPassword, String)> {
    let secret = str::random(32);

    let app_password = create!(AppPassword {
        user,
        label,
        secret_hash: digest(&secret),
    })
    .await?;

    Ok((app_password, secret))
}

/// Delete the account's app password with the label, which also deletes every token issued under it.
pub async fn revoke(user: &User, label: &str) -> laravel::Result<bool> {
    let deleted = AppPassword::query()
        .filter(AppPassword::user_id.eq(user.id) & AppPassword::label.eq(label))
        .delete()
        .await?;

    Ok(deleted > 0)
}

/// Exchange an account email and app password for a new API token, leaving earlier tokens valid.
pub async fn sign_in(email: &str, secret: &str) -> laravel::Result<Option<String>> {
    let email = normalize_email(email);
    let secret_hash = digest(secret);

    let app_password_id = db::query!(
        "SELECT p.id FROM app_passwords p JOIN users u ON u.id = p.user_id
         WHERE u.email = {email} AND p.secret_hash = {secret_hash}"
    )
    .scalar::<i64>()
    .await?;

    let Some(app_password_id) = app_password_id else {
        return Ok(None);
    };

    let token = str::random(48);
    create!(ApiToken {
        app_password_id,
        token_hash: digest(&token),
    })
    .await?;

    Ok(Some(token))
}

#[derive(db::FromRow)]
struct TokenOwner {
    token_id: i64,
    app_password_id: i64,
    user_id: i64,
    last_used_at: Option<Timestamp>,
}

/// Find the account an API token belongs to, recording its use at most once an hour.
pub async fn user_for_token(token: &str) -> laravel::Result<Option<User>> {
    let token_hash = digest(token);

    let owner: Option<TokenOwner> = db::query!(
        "SELECT t.id AS token_id, t.app_password_id, p.user_id, t.last_used_at
         FROM api_tokens t JOIN app_passwords p ON p.id = t.app_password_id
         WHERE t.token_hash = {token_hash}"
    )
    .select_one_as()
    .await?;

    let Some(owner) = owner else {
        return Ok(None);
    };

    let now = laravel::now().timestamp();
    if owner.last_used_at.is_none_or(|at| at < now - 1.hour()) {
        record_use(&owner, now).await?;
    }

    User::find(owner.user_id).await
}

pub fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

async fn record_use(owner: &TokenOwner, now: Timestamp) -> laravel::Result<()> {
    let (token_id, app_password_id) = (owner.token_id, owner.app_password_id);

    db::query!("UPDATE api_tokens SET last_used_at = {now} WHERE id = {token_id}")
        .update()
        .await?;
    db::query!("UPDATE app_passwords SET last_used_at = {now} WHERE id = {app_password_id}")
        .update()
        .await?;

    Ok(())
}

fn digest(secret: &str) -> String {
    hex::encode(Sha256::digest(secret))
}
