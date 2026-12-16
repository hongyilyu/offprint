use std::collections::HashSet;
use std::fmt;

use laravel::db::{self, col};
use laravel::model::create;
use laravel::str;
use laravel::time::Timestamp;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::models::{AppPassword, User, normalize_email};

/// A non-empty app password label without surrounding whitespace or control characters,
/// short enough for `app_passwords.label`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label(String);

impl Label {
    pub fn parse(raw: &str) -> Option<Self> {
        Some(raw.trim())
            .filter(|label| {
                !label.is_empty()
                    && label.chars().count() <= AppPassword::MAX_LABEL_CHARS
                    && !label.chars().any(char::is_control)
            })
            .map(|label| Self(label.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One of the account's app passwords, without its hashes.
#[derive(Debug, Serialize, db::FromRow)]
pub struct Listing {
    pub id: i64,
    pub label: String,
    pub created_at: Timestamp,
}

/// A newly issued app password whose secret is shown once and never stored in the clear.
#[derive(Serialize)]
pub struct Issued {
    pub id: i64,
    pub label: String,
    pub secret: String,
    pub created_at: Timestamp,
}

impl fmt::Debug for Issued {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Issued")
            .field("id", &self.id)
            .field("label", &self.label)
            .field("secret", &"[REDACTED]")
            .field("created_at", &self.created_at)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateError {
    DuplicateLabel,
    LimitReached,
}

/// List an account's app passwords, newest first, without their hashes.
pub async fn list(user_id: i64) -> laravel::Result<Vec<Listing>> {
    db::query!(
        "SELECT id, label, created_at
         FROM app_passwords
         WHERE user_id = {user_id}
         ORDER BY created_at DESC, id DESC"
    )
    .select_as()
    .await
}

/// Create a native client credential for the account, returning the secret, which is never stored.
pub async fn issue(user: &User, label: &str) -> laravel::Result<String> {
    Ok(insert(user, label).await?.secret)
}

/// Issue an app password for the account, enforcing the per-account cap. When `label` is `None`,
/// picks the first unused `Reader N` label for the account.
pub async fn create(user: &User, label: Option<&Label>) -> laravel::Result<Result<Issued, CreateError>> {
    let existing = list(user.id).await?;
    if existing.len() >= AppPassword::MAX_PER_ACCOUNT {
        return Ok(Err(CreateError::LimitReached));
    }

    if let Some(label) = label {
        return match insert(user, label.as_str()).await {
            Ok(issued) => Ok(Ok(issued)),
            Err(error) if db::is_unique_violation(&error) => Ok(Err(CreateError::DuplicateLabel)),
            Err(error) => Err(error),
        };
    }

    let taken: HashSet<String> = existing.into_iter().map(|item| item.label).collect();
    let mut number = 1usize;

    for attempt in 0..3 {
        while taken.contains(&format!("Reader {number}")) {
            number += 1;
        }
        let candidate = format!("Reader {number}");
        match insert(user, &candidate).await {
            Ok(issued) => return Ok(Ok(issued)),
            Err(error) if db::is_unique_violation(&error) && attempt < 2 => number += 1,
            Err(error) => return Err(error),
        }
    }

    unreachable!("loop returns on every branch")
}

/// Delete the account's app password with the label, which also invalidates its auth token.
pub async fn revoke(user: &User, label: &str) -> laravel::Result<bool> {
    let deleted = AppPassword::query()
        .filter(AppPassword::user_id.eq(user.id) & AppPassword::label.eq(label))
        .delete()
        .await?;

    Ok(deleted > 0)
}

/// Delete one of the account's app passwords by id, invalidating its auth token.
pub async fn revoke_by_id(user_id: i64, id: i64) -> laravel::Result<bool> {
    let deleted = AppPassword::query()
        .filter(AppPassword::user_id.eq(user_id) & AppPassword::id.eq(id))
        .delete()
        .await?;

    Ok(deleted > 0)
}

async fn insert(user: &User, label: &str) -> laravel::Result<Issued> {
    let secret = str::random(32);
    let app_password = create!(AppPassword {
        user,
        label,
        secret_hash: digest(&secret),
        token_hash: digest(&auth_token(&secret)),
    })
    .await?;

    Ok(Issued {
        id: app_password.id,
        label: app_password.label,
        secret,
        created_at: app_password.created_at,
    })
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

pub async fn user_for_token(token: &str) -> laravel::Result<Option<User>> {
    let token_hash = digest(token);

    let Some(app_password) = AppPassword::first_where(AppPassword::token_hash.eq(token_hash)).await? else {
        return Ok(None);
    };

    User::find(app_password.user_id).await
}

/// The auth token for an app password: derived from the secret so it never needs storing in the clear.
fn auth_token(secret: &str) -> String {
    digest(&format!("offprint:auth:{secret}"))
}

fn digest(secret: &str) -> String {
    hex::encode(Sha256::digest(secret))
}
