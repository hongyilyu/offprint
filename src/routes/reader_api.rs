use laravel::auth::Authenticate;
use laravel::http::Method;
use laravel::prelude::*;

use crate::http::guards::GoogleLogin;
use crate::http::handlers::reader_api::{
    client_logins, item_contents, item_ids, item_tags, stream_contents, stream_reads, subscriptions, tags, tokens,
    unread_counts, user_info,
};
use crate::http::middleware::{reader_api_responses, require_action_token};
use crate::http::reader_api::bad_request;

const GET_OR_POST: &[Method] = &[Method::GET, Method::POST];

pub fn routes(route: &mut Router) {
    route.middleware(reader_api_responses).group(|route| {
        route.post("/accounts/ClientLogin", client_logins::store);

        route
            .prefix("/reader/api/0")
            .middleware(Authenticate::via::<GoogleLogin>())
            .group(|route| {
                route.on(GET_OR_POST, "/token", tokens::show);
                route.on(GET_OR_POST, "/user-info", user_info::show);
                route.on(GET_OR_POST, "/tag/list", tags::index);
                route.on(GET_OR_POST, "/subscription/list", subscriptions::index);
                route.on(GET_OR_POST, "/unread-count", unread_counts::index);
                route.on(GET_OR_POST, "/stream/items/ids", item_ids::index);
                route.on(GET_OR_POST, "/stream/items/contents", item_contents::index);
                route.on(GET_OR_POST, "/stream/contents", stream_contents::show);
                route.on(GET_OR_POST, "/stream/contents/{*stream}", stream_contents::show);

                route.middleware(require_action_token).group(|route| {
                    route.post("/edit-tag", item_tags::store);
                    route.post("/mark-all-as-read", stream_reads::store);
                });

                route.any("/{*path}", async || bad_request());
            });
    });
}
