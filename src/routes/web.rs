use laravel::auth::Authenticate;
use laravel::prelude::*;

use crate::http::handlers::reader;
use crate::http::handlers::web_api::sessions;

pub fn routes(route: &mut Router) {
    route.redirect("/", "/app");
    route.get("/app", reader::show);
    route.get("/app/{*path}", reader::show);

    route.prefix("/web-api").group(|route| {
        route.post("/session", sessions::store);

        route.middleware(Authenticate).group(|route| {
            route.get("/session", sessions::show);
            route.delete("/session", sessions::destroy);
        });
    });

    route.fallback(async || laravel::abort(404));
}
