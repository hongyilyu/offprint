use laravel::auth::Authenticate;
use laravel::prelude::*;

use crate::http::handlers::reader;
use crate::http::handlers::web_api::{
    entries, entry_states, folders, sessions, stream_reads, subscription_refreshes, subscriptions,
};
use crate::http::middleware::pinned_account;

pub fn routes(route: &mut Router) {
    route.redirect("/", "/app");
    route.get("/app", reader::show);
    route.get("/app/{*path}", reader::show);

    route.prefix("/web-api").group(|route| {
        route.post("/session", sessions::store);

        route
            .middleware(Authenticate)
            .middleware(pinned_account)
            .group(|route| {
                route.get("/session", sessions::show);
                route.delete("/session", sessions::destroy);

                route.get("/subscriptions", subscriptions::index);
                route.post("/subscriptions", subscriptions::store);
                route.patch("/subscriptions/{feed}", subscriptions::update);
                route.delete("/subscriptions/{feed}", subscriptions::destroy);
                route.post("/subscriptions/{feed}/refresh", subscription_refreshes::store);

                route.get("/folders", folders::index);
                route.patch("/folders/{folder}", folders::update);
                route.delete("/folders/{folder}", folders::destroy);

                route.get("/entries", entries::index);
                route.patch("/entries/{entry}/state", entry_states::update);
                route.post("/stream-reads", stream_reads::store);
            });
    });

    route.fallback(async || laravel::abort(404));
}
