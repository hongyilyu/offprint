use laravel::prelude::*;
use laravel::str::Uuid;

use crate::http::handlers::feed_icons;
use crate::models::User;

/// The Reader API entry point for a feed's stored icon, sharing [`feed_icons::serve`] with the web route.
pub async fn show(Authenticated(user): Authenticated<User>, Params(key): Params<Uuid>) -> laravel::Result<Response> {
    feed_icons::serve(Some(user.id), key).await
}
