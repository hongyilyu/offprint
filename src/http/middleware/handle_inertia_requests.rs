//! The web reader's pages. Vite builds the reader into `dist/`, which the binary embeds: its scripts, styles
//! and icon from `dist/reader/`, and the HTML shell that loads them from `dist/shell/`, kept apart so the shell
//! is only ever served as a page.

use laravel::embed::Embedded;
use laravel::inertia::{self, Props, RootPage, props};
use laravel::prelude::*;
use laravel::view::Html;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::models::User;

pub struct HandleInertiaRequests;

/// The reader's scripts, styles and icon, served under `/vendor/reader/`.
pub fn assets() -> Embedded {
    laravel::embed!("dist/reader")
}

/// Vite's document for the reader, whose asset names carry their contents' hashes.
fn shell() -> laravel::Result<&'static str> {
    laravel::embed!("dist/shell")
        .get("index.html")
        .and_then(|shell| std::str::from_utf8(shell).ok())
        .ok_or_else(|| {
            laravel::Error::msg("The web reader isn't built: run `npm run build`, then build the server again.")
        })
}

impl inertia::Middleware for HandleInertiaRequests {
    fn root_view(&self, page: &RootPage<'_>) -> laravel::Result<Html> {
        let document = shell()?
            .replacen("</head>", &format!("{}\n</head>", page.head()), 1)
            .replacen(r#"<div id="app"></div>"#, page.body().as_str(), 1);

        Ok(Html::raw(document))
    }

    /// Any change to the reader's assets renames one, and so changes the shell.
    fn version(&self) -> Option<String> {
        shell().ok().map(|shell| hex::encode(&Sha256::digest(shell)[..8]))
    }

    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let user: Option<User> = request.user().await?;

        Ok(props! {
            user => user.map(|user| json!({ "id": user.id, "email": user.email })),
        })
    }

    fn configure(&self, config: inertia::Config) -> inertia::Config {
        config.encrypt_history(true)
    }

    fn error_page(&self) -> Option<&str> {
        Some("error")
    }
}
