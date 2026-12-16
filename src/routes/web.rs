use laravel::auth::{Authenticate, RedirectIfAuthenticated};
use laravel::head::Head;
use laravel::http::middleware::CacheHeaders;
use laravel::prelude::*;

use crate::http::handlers::{
    app_passwords, entry_states, feed_icons, feed_refreshes, folders, sessions, stream_reads, streams, subscriptions,
};
use crate::http::middleware::{HandleInertiaRequests, pinned_account};

pub fn routes(route: &mut Router) {
    route.inertia("/", "landing").middleware(RedirectIfAuthenticated);
    route
        .get("/app/login", sessions::create)
        .middleware(RedirectIfAuthenticated)
        .with_head(Head::new().title("Sign in"));
    route.post("/app/login", sessions::store);

    route.middleware((Authenticate, pinned_account)).group(|route| {
        route
            .get("/app", streams::index)
            .with_head(Head::new().title("All articles"));
        route
            .get("/app/starred", streams::starred::index)
            .with_head(Head::new().title("Starred"));
        route.get("/app/feeds/{feed}", streams::feeds::show);
        route.get("/app/folders/{folder}", streams::folders::show);
        route.delete("/app/session", sessions::destroy);

        route.post("/app/subscriptions", subscriptions::store);
        route.patch("/app/subscriptions/{feed}", subscriptions::update);
        route.delete("/app/subscriptions/{feed}", subscriptions::destroy);

        route.patch("/app/folders/{folder}", folders::update);
        route.delete("/app/folders/{folder}", folders::destroy);

        route.patch("/app/entries/{entry}/state", entry_states::update);
        route.post("/app/stream-reads", stream_reads::store);
        route.post("/app/feed-refreshes", feed_refreshes::store);

        route.post("/app/app-passwords", app_passwords::store);
        route.delete("/app/app-passwords/{app_password}", app_passwords::destroy);
    });

    // The browser keeps an icon for a day rather than asking again on every page. An icon is not a page, so it
    // skips Inertia, which would load the account's props for it, answer it with a reload when the build changes,
    // and render its errors as the reader's page.
    route
        .get("/feed-icons/{key}", feed_icons::show)
        .middleware(CacheHeaders::new().private().max_age(24.hours()).etag())
        .without_middleware::<HandleInertiaRequests>();

    route.fallback(async || laravel::abort(404));
}
