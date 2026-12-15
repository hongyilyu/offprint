use laravel::auth::{Authenticate, RedirectIfAuthenticated};
use laravel::head::Head;
use laravel::prelude::*;

use crate::http::handlers::web_api::{entries, folders, subscription_refreshes, subscriptions};
use crate::http::handlers::{entry_states, sessions, stream_reads, streams};

pub fn routes(route: &mut Router) {
    route.redirect("/", "/app");
    route
        .get("/app/login", sessions::create)
        .middleware(RedirectIfAuthenticated)
        .with_head(Head::new().title("Sign in"));
    route.post("/app/login", sessions::store);

    route.middleware(Authenticate).group(|route| {
        route
            .get("/app", streams::index)
            .with_head(Head::new().title("All articles"));
        route
            .get("/app/starred", streams::show)
            .with_head(Head::new().title("Starred"));
        route.get("/app/feeds/{feed}", streams::show);
        route.get("/app/folders/{folder}", streams::show);
        route.delete("/app/session", sessions::destroy);
    });

    route.prefix("/web-api").middleware(Authenticate).group(|route| {
        route.get("/subscriptions", subscriptions::index);
        route.post("/subscriptions", subscriptions::store);
        route.patch("/subscriptions/{feed}", subscriptions::update);
        route.delete("/subscriptions/{feed}", subscriptions::destroy);
        route.post("/subscriptions/{feed}/refresh", subscription_refreshes::store);

        route.get("/folders", folders::index);
        route.patch("/folders/{folder}", folders::update);
        route.delete("/folders/{folder}", folders::destroy);

        route.get("/entries", entries::index);
    });

    route.prefix("/app").middleware(Authenticate).group(|route| {
        route.patch("/entries/{entry}/state", entry_states::update);
        route.post("/stream-reads", stream_reads::store);
    });

    route.fallback(async || laravel::abort(404));
}
