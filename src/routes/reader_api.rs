use laravel::auth::Authenticate;
use laravel::http::Method;
use laravel::prelude::*;

use crate::http::guards::GoogleLogin;
use crate::http::handlers::reader_api::{self, client_logins, subscriptions, tags, tokens, unread_counts, user_info};
use crate::http::middleware::reader_api_responses;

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

                route.any("/{*path}", reader_api::unknown);
            });
    });
}
