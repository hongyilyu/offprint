use laravel::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, REFERRER_POLICY};
use laravel::http::{Next, middleware};
use laravel::prelude::*;

/// The reader loads everything from its own origin and renders no article HTML.
const POLICY: &str = "default-src 'self'; object-src 'none'; frame-src 'none'; base-uri 'none'; \
     form-action 'self'; frame-ancestors 'none'";

/// The reader's headers, on everything the `web` group answers: pages and their JSON, redirects, error pages
/// and Inertia's reload for a new build. `no-store` keeps a page out of the back-forward cache, so Back after
/// signing out can't repaint it. `same-origin` sends the `Referer` that a form's redirect back needs, and
/// still none to other sites.
#[middleware]
pub async fn reader_headers(request: Request, next: Next) -> Response {
    next.run(request).await.with_headers([
        (CACHE_CONTROL, "no-store"),
        (CONTENT_SECURITY_POLICY, POLICY),
        (REFERRER_POLICY, "same-origin"),
    ])
}
