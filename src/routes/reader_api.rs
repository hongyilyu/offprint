use laravel::auth::Authenticate;
use laravel::http::Method;
use laravel::http::middleware::CacheHeaders;
use laravel::prelude::*;

use crate::http::guards::GoogleLogin;
use crate::http::handlers::reader_api::{
    client_logins, feed_icons, item_contents, item_ids, item_tags, stream_contents, stream_reads, subscription_edits,
    subscription_imports, subscriptions, tags, tokens,
};

/// The reads NetNewsWire also sends as a POST, with no `Authorization` header, after its re-login fails.
/// It signs in again on a 401 or 403, not on the 405 a GET-only route would answer.
const GET_OR_POST: &[Method] = &[Method::GET, Method::POST];

pub fn routes(route: &mut Router) {
    route.post("/accounts/ClientLogin", client_logins::store);

    route
        .prefix("/reader/api/0")
        .middleware(Authenticate::via::<GoogleLogin>())
        .group(|route| {
            route.on(GET_OR_POST, "/token", tokens::show);
            route.on(GET_OR_POST, "/tag/list", tags::index);
            route.on(GET_OR_POST, "/subscription/list", subscriptions::index);
            route
                .get("/feed-icons/{key}", feed_icons::show)
                .middleware(CacheHeaders::new().private().max_age(24.hours()).etag());
            route.post("/subscription/import", subscription_imports::store);
            route.on(GET_OR_POST, "/stream/items/ids", item_ids::index);
            route.post("/stream/items/contents", item_contents::index);
            route.get("/stream/contents/{*stream}", stream_contents::show);
            route.post("/edit-tag", item_tags::store);
            route.post("/mark-all-as-read", stream_reads::store);
            route.post("/subscription/quickadd", subscriptions::store);
            route.post("/subscription/edit", subscription_edits::store);
            route.post("/rename-tag", tags::update);
            route.post("/disable-tag", tags::destroy);
        });

    // The API has no prefix, so the framework's own JSON fallback would sit at the root, where the web's
    // fallback replaces it. This one answers a path under `/reader/api` that no route matches, in JSON.
    route.prefix("/reader/api").group(|route| {
        route.fallback(async || laravel::abort(404));
    });
}
