use laravel::auth::Auth;
use laravel::db;
use laravel::http::StatusCode;
use laravel::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use laravel::prelude::*;
use laravel::str::Uuid;

use crate::models::User;

/// The icon offprint stored for a feed, named by the feed's random `icon_key` so an account can't walk feed ids
/// to learn which feeds other accounts read. An unknown key, a feed with no icon and a guest get the same
/// answer.
///
/// The session is checked here rather than by `Authenticate`, which would send a guest to the sign-in page
/// and remember the icon as the page to return to. The key is parsed here rather than as a `Uuid` parameter,
/// whose refusal would be the reader's error page, a document this route serves without the reader's headers.
pub async fn show(auth: Auth<User>, Params(key): Params<String>) -> laravel::Result<Response> {
    let signed_in = auth.id().await?.is_some();
    let png: Option<Vec<u8>> = match key.parse::<Uuid>() {
        Ok(key) if signed_in => {
            db::query!("SELECT i.png FROM feed_icons i JOIN feeds f ON f.id = i.feed_id WHERE f.icon_key = {key}")
                .scalar()
                .await?
        }
        _ => None,
    };

    Ok(match png {
        Some(png) => png.with_headers([
            (CONTENT_TYPE, "image/png"),
            (CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox"),
        ]),
        None => StatusCode::NOT_FOUND.with_header(CACHE_CONTROL, "no-store"),
    })
}
