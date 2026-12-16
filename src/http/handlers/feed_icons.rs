use laravel::db;
use laravel::http::StatusCode;
use laravel::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use laravel::prelude::*;
use laravel::str::Uuid;

/// The icon offprint stored for a feed, named by the feed's random `icon_key` so an account can't walk feed ids
/// to learn which feeds other accounts read. An unknown key and a feed with no icon get the same answer.
///
/// The key is parsed here rather than as a `Uuid` parameter, whose refusal would be the reader's error page,
/// a document this route serves without the reader's headers.
pub async fn show(Params(key): Params<String>) -> laravel::Result<Response> {
    let png: Option<Vec<u8>> = match key.parse::<Uuid>() {
        Ok(key) => {
            db::query!("SELECT i.png FROM feed_icons i JOIN feeds f ON f.id = i.feed_id WHERE f.icon_key = {key}")
                .scalar()
                .await?
        }
        Err(_) => None,
    };

    Ok(match png {
        Some(png) => png.with_headers([
            (CONTENT_TYPE, "image/png"),
            (CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox"),
        ]),
        None => StatusCode::NOT_FOUND.with_header(CACHE_CONTROL, "no-store"),
    })
}
