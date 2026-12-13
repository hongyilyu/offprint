//! The web reader: a React app that Vite builds into `dist/`, which the binary embeds.

use laravel::embed::Embedded;
use laravel::http::header;
use laravel::prelude::*;

/// The policy for the reader's page: its own scripts, styles and API only, and article images from any web
/// address. Sanitized article HTML can't run scripts or load frames even if it slipped past both sanitizers.
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self'; \
     img-src 'self' https: http:; connect-src 'self'; font-src 'self'; object-src 'none'; frame-src 'none'; \
     base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

/// The reader's build, served under `/vendor/reader/`.
pub fn build() -> Embedded {
    laravel::embed!("dist")
}

/// The reader's HTML shell, for `/app` and every page under it, so a direct link to any reader page or a
/// reload loads the app, which then routes on the client.
pub async fn show() -> Response {
    let Some(shell) = build().get("index.html") else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "The web reader isn't built: run `npm run build`, then build the server again.",
        )
            .into_response();
    };

    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
            (header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        shell,
    )
        .into_response()
}
