use laravel::auth::Auth;
use laravel::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, REFERRER_POLICY};
use laravel::http::{Next, middleware};
use laravel::inertia;
use laravel::prelude::*;

use crate::models::User;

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

/// Send a tab back to `/app`, drawn afresh, when its request names another account than the one signed in:
/// a browser's tabs share one session, so a tab left on one account's pages would otherwise act as whoever
/// signed in since.
#[middleware]
pub async fn pinned_account(auth: Auth<User>, request: Request, next: Next) -> laravel::Result<Response> {
    if let Some(pinned) = request.header("x-offprint-account")
        && pinned.parse().ok() != auth.id().await?
    {
        return Ok(inertia::location("/app")?.into_response());
    }

    Ok(next.run(request).await)
}
