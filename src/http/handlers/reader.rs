//! The web reader: a React app that Vite builds into `dist/`, which the binary embeds: its scripts, styles and
//! icon from `dist/reader/`, and its HTML shell from `dist/shell/`, kept apart so the shell is only ever
//! served with its policy.

use laravel::embed::Embedded;
use laravel::http::header;
use laravel::prelude::*;

/// The policy for the reader's page, which loads everything from its own origin and renders no article HTML.
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; object-src 'none'; frame-src 'none'; base-uri 'none'; \
     form-action 'self'; frame-ancestors 'none'";

/// The reader's scripts, styles and icon, served under `/vendor/reader/`.
pub fn assets() -> Embedded {
    laravel::embed!("dist/reader")
}

/// The reader's HTML shell, for `/app` and every page under it, so a direct link to any reader page or a
/// reload loads the app, which then routes on the client. `no-store` keeps the page out of the browser's
/// back-forward cache too, so Back after another tab signed the account out can't repaint its page.
pub async fn show() -> Response {
    let Some(shell) = laravel::embed!("dist/shell").get("index.html") else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "The web reader isn't built: run `npm run build`, then build the server again.",
        )
            .into_response();
    };

    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        shell,
    )
        .into_response()
}
