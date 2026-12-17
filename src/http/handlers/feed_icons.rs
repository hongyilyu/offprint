use laravel::auth::Auth;
use laravel::db;
use laravel::http::StatusCode;
use laravel::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use laravel::prelude::*;
use laravel::str::Uuid;

use crate::models::User;

/// The icon offprint stored for a feed, named by the feed's random `icon_key` so an account can't walk feed ids
/// to learn which feeds other accounts read. A guest, an unknown key, another account's feed and a feed with no
/// icon get the same empty `404`.
///
/// The session is checked here rather than by `Authenticate`, which would send a guest to the sign-in page
/// and remember the icon as the page to return to.
pub async fn show(auth: Auth<User>, session: Session, Params(key): Params<Uuid>) -> laravel::Result<Response> {
    // An icon renders no page, so it leaves a refused form's flashed errors for the page that shows them, as the
    // framework does for Inertia's version reload.
    session.reflash();

    serve(auth.id().await?, key).await
}

/// Serve the stored PNG for `key` when `user_id` subscribes to that feed, or an empty `404`.
pub async fn serve(user_id: Option<i64>, key: Uuid) -> laravel::Result<Response> {
    let png: Option<Vec<u8>> = match user_id {
        Some(user_id) => {
            db::query!(
                "SELECT i.png
                 FROM feed_icons i
                 JOIN feeds f ON f.id = i.feed_id
                 JOIN subscriptions s ON s.feed_id = f.id
                 WHERE s.user_id = {user_id} AND f.icon_key = {key}"
            )
            .scalar()
            .await?
        }
        None => None,
    };

    Ok(match png {
        Some(png) => png.with_headers([
            (CONTENT_TYPE, "image/png"),
            (CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox"),
        ]),
        None => StatusCode::NOT_FOUND.with_headers([(CACHE_CONTROL, "no-store")]),
    })
}
