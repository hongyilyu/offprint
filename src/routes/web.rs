use laravel::auth::Authenticate;
use laravel::prelude::*;

use crate::http::handlers::reader;
use crate::http::handlers::web_api::{folders, sessions, subscriptions};

pub fn routes(route: &mut Router) {
    route.redirect("/", "/app");
    route.get("/app", reader::show);
    route.get("/app/{*path}", reader::show);

    route.prefix("/web-api").group(|route| {
        route.post("/session", sessions::store);

        route.middleware(Authenticate).group(|route| {
            route.get("/session", sessions::show);
            route.delete("/session", sessions::destroy);

            route.get("/subscriptions", subscriptions::index);
            route.post("/subscriptions", subscriptions::store);
            route.patch("/subscriptions/{feed}", subscriptions::update);
            route.delete("/subscriptions/{feed}", subscriptions::destroy);

            route.get("/folders", folders::index);
            route.patch("/folders/{folder}", folders::update);
            route.delete("/folders/{folder}", folders::destroy);
        });
    });

    route.fallback(async || laravel::abort(404));
}
