//! The web reader's pages: the document Inertia renders each into, its built assets, and the headers on every
//! answer. These tests need `npm run build` to have run.

mod support;

use app::models::{Feed, Folder, Subscription, User};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use support::visit;

const POLICY: &str = "default-src 'self'; object-src 'none'; frame-src 'none'; base-uri 'none'; \
     form-action 'self'; frame-ancestors 'none'";

#[laravel::test]
async fn a_direct_link_to_any_reader_page_opens_it_for_the_account(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    let feed = Feed::factory().create().await?;
    let folder = create!(Folder {
        user: &user,
        name: "Tech news"
    })
    .await?;
    create!(Subscription {
        user: &user,
        feed: &feed,
        folder: &folder
    })
    .await?;

    for path in [
        "/app".to_owned(),
        "/app/starred".to_owned(),
        format!("/app/feeds/{}", feed.id),
        "/app/folders/Tech%20news".to_owned(),
        "/app?show=unread".to_owned(),
    ] {
        let page = app.get(&path).acting_as(&user).await;

        assert_eq!(page.status(), StatusCode::OK, "GET {path}: {}", page.text());
        assert_reader_headers(&page, &path);
        page.assert_header("content-type", "text/html; charset=utf-8")
            .assert_inertia()
            .component("stream")
            .equals("user.email", "alice@example.org");
    }

    Ok(())
}

#[laravel::test]
async fn a_guest_is_sent_to_sign_in_under_the_same_headers(app: Application) {
    for path in ["/app", "/app/starred", "/app/feeds/123", "/app/folders/Tech"] {
        let guest = app.get(path).await;

        guest.assert_redirect_to("/app/login");
        assert_reader_headers(&guest, path);
    }

    let sign_out = app.delete("/app/session").header("x-inertia", "true").await;
    sign_out.assert_redirect_to("/app/login");
    assert_reader_headers(&sign_out, "DELETE /app/session");

    let sign_in = app.get("/app/login").await;
    sign_in.assert_ok().assert_inertia().component("login");
    sign_in.assert_head().title("Sign in · offprint");
    assert_reader_headers(&sign_in, "/app/login");
}

#[laravel::test]
async fn an_unknown_address_is_the_reader_s_not_found_page(app: Application) {
    for path in ["/app/nope", "/app/feeds", "/app/entries/9", "/nope"] {
        let missing = app.get(path).await;

        assert_eq!(missing.status(), StatusCode::NOT_FOUND, "GET {path}");
        assert_reader_headers(&missing, path);
        missing.assert_inertia().component("error").equals("error.status", 404);
    }
}

#[laravel::test]
async fn the_root_is_the_landing_page_for_a_guest_and_the_reader_for_an_account(
    app: Application,
) -> laravel::Result<()> {
    let guest = app.get("/").await;
    guest.assert_ok().assert_inertia().component("landing");
    guest.assert_head().title("offprint");
    assert_reader_headers(&guest, "/");

    let user = User::factory().create().await?;
    let signed_in = app.get("/").acting_as(&user).await;
    signed_in.assert_redirect_to("/app");
    assert_reader_headers(&signed_in, "/ for an account");

    Ok(())
}

#[laravel::test]
async fn a_page_s_document_holds_its_page_object_and_no_inline_script(app: Application) {
    let document = app.get("/app/login").await.text();

    assert!(document.contains(r#"<script data-page="app" type="application/json">"#));
    assert!(document.contains(r#"<div id="app"></div>"#));
    assert_eq!(
        document.matches("<script").count(),
        2,
        "only the page object and the module script: {document}"
    );
}

#[laravel::test]
async fn the_document_loads_its_script_stylesheet_and_icon_from_the_embedded_build(app: Application) {
    let document = app.get("/app/login").await.text();

    let script = attribute_after(&document, "<script type=\"module\" crossorigin src=\"");
    let stylesheet = attribute_after(&document, "<link rel=\"stylesheet\" crossorigin href=\"");
    assert!(script.starts_with("/vendor/reader/assets/") && stylesheet.starts_with("/vendor/reader/assets/"));

    app.get(script).await.assert_ok();
    app.get(stylesheet).await.assert_ok();
    app.get(attribute_after(&document, "<link rel=\"icon\" href=\""))
        .await
        .assert_ok();
}

#[laravel::test]
async fn the_document_offers_a_180px_png_touch_icon(app: Application) {
    let document = app.get("/app/login").await.text();
    let href = attribute_after(&document, "<link rel=\"apple-touch-icon\" href=\"");
    assert!(href.starts_with("/vendor/reader/assets/"), "{href}");

    let icon = app.get(href).await;
    icon.assert_ok().assert_header("content-type", "image/png");

    // TestResponse gives its body only as lossy text, which turns the IHDR's size bytes into U+FFFD, so the
    // size is read from the shipped file the served text matches.
    let png = include_bytes!("../public/apple-touch-icon.png");
    assert_eq!(
        icon.text(),
        String::from_utf8_lossy(png),
        "{href} serves the shipped icon"
    );
    assert_eq!(png_size(png), (180, 180));
}

#[laravel::test]
async fn the_shell_is_served_only_as_a_page(app: Application) {
    for path in [
        "/vendor/reader/index.html",
        "/vendor/reader/shell/index.html",
        "/vendor/shell/index.html",
    ] {
        app.get(path).await.assert_not_found();
    }
}

#[laravel::test]
async fn a_visit_from_an_earlier_build_reloads_the_whole_page(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    let version = app
        .get("/app")
        .acting_as(&user)
        .await
        .assert_inertia()
        .page()
        .version
        .clone();

    let current = visit(&app, "/app/starred", &version).acting_as(&user).await;
    current.assert_ok().assert_header("x-inertia", "true");
    assert_reader_headers(&current, "the current build");

    let stale = visit(&app, "/app/starred", "an-earlier-build").acting_as(&user).await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    stale.assert_header("x-inertia-location", "http://localhost/app/starred");
    assert_reader_headers(&stale, "an earlier build");

    Ok(())
}

fn assert_reader_headers(response: &TestResponse, context: &str) {
    for (name, value) in [
        ("content-security-policy", POLICY),
        ("cache-control", "no-store"),
        ("referrer-policy", "same-origin"),
    ] {
        assert_eq!(response.header(name), Some(value), "{name} on {context}");
    }
}

/// The value of the attribute that starts right after `prefix` in the document.
fn attribute_after<'a>(html: &'a str, prefix: &str) -> &'a str {
    let start = html
        .find(prefix)
        .unwrap_or_else(|| panic!("the document has `{prefix}`"))
        + prefix.len();

    &html[start..start + html[start..].find('"').unwrap()]
}

/// The width and height a PNG's IHDR chunk declares.
fn png_size(png: &[u8]) -> (u32, u32) {
    assert!(
        png.starts_with(b"\x89PNG\r\n\x1a\n") && &png[12..16] == b"IHDR",
        "the shipped icon is a PNG"
    );
    let number = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());

    (number(16), number(20))
}
