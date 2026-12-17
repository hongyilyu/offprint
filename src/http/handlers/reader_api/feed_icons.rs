use laravel::db;
use laravel::http::StatusCode;
use laravel::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use laravel::prelude::*;
use laravel::str::Uuid;

use crate::models::User;

/// The icon offprint stored for a feed the authenticated account subscribes to, named by the feed's
/// random `icon_key`. An unknown key, a feed without an icon, and another account's feed get the same
/// empty `404`.
pub async fn show(Authenticated(user): Authenticated<User>, Params(key): Params<Uuid>) -> laravel::Result<Response> {
    let png: Option<Vec<u8>> = db::query!(
        "SELECT i.png
         FROM feed_icons i
         JOIN feeds f ON f.id = i.feed_id
         JOIN subscriptions s ON s.feed_id = f.id
         WHERE s.user_id = {user.id} AND f.icon_key = {key}"
    )
    .scalar()
    .await?;

    Ok(match png {
        Some(png) => png.with_headers([
            (CONTENT_TYPE, "image/png"),
            (CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox"),
        ]),
        None => StatusCode::NOT_FOUND.with_headers([(CACHE_CONTROL, "no-store")]),
    })
}
