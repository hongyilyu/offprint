use laravel::auth::Authenticate;
use laravel::http::Method;
use laravel::prelude::*;

use crate::http::guards::GoogleLogin;
use crate::http::handlers::reader_api::{self, client_logins, tokens};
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

                route.any("/{*path}", reader_api::unknown);
            });
    });
}
