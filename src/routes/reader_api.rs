use laravel::auth::Authenticate;
use laravel::http::Method;
use laravel::http::middleware::LimitBody;
use laravel::prelude::*;

use crate::actions::opml;
use crate::http::guards::GoogleLogin;
use crate::http::handlers::reader_api::{
    client_logins, item_contents, item_ids, item_tags, stream_contents, stream_reads, subscription_edits,
    subscription_exports, subscription_imports, subscriptions, tags, tokens, unread_counts, user_info,
};
use crate::http::middleware::require_action_token;

const GET_OR_POST: &[Method] = &[Method::GET, Method::POST];

pub fn routes(route: &mut Router) {
    route.post("/accounts/ClientLogin", client_logins::store);

    route
        .prefix("/reader/api/0")
        .middleware(Authenticate::via::<GoogleLogin>())
        .group(|route| {
            route.on(GET_OR_POST, "/token", tokens::show);
            route.on(GET_OR_POST, "/user-info", user_info::show);
            route.on(GET_OR_POST, "/tag/list", tags::index);
            route.on(GET_OR_POST, "/subscription/list", subscriptions::index);
            route.get("/subscription/export", subscription_exports::show);
            route
                .post("/subscription/import", subscription_imports::store)
                .middleware(LimitBody::bytes(opml::MAX_BYTES));
            route.on(GET_OR_POST, "/unread-count", unread_counts::index);
            route.on(GET_OR_POST, "/stream/items/ids", item_ids::index);
            route.on(GET_OR_POST, "/stream/items/contents", item_contents::index);
            route.on(GET_OR_POST, "/stream/contents", stream_contents::show);
            route.on(GET_OR_POST, "/stream/contents/{*stream}", stream_contents::show);

            route.middleware(require_action_token).group(|route| {
                route.post("/edit-tag", item_tags::store);
                route.post("/mark-all-as-read", stream_reads::store);
                route.post("/subscription/quickadd", subscriptions::store);
                route.post("/subscription/edit", subscription_edits::store);
                route.post("/rename-tag", tags::update);
                route.post("/disable-tag", tags::destroy);
            });
        });
}
