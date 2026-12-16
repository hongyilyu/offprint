//! A feed's stored icon, which the reader loads by the feed's `icon_key` for a signed-in account only.

mod support;

use app::models::{Feed, User};
use laravel::db;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use support::{assert_refused, browser_sign_in, inertia_form};

/// `TestResponse` reads a body only as lossy text, so each stored icon is valid UTF-8, which `text()` gives back
/// byte for byte. Each holds a NUL, control bytes and a two-byte character, as an image's bytes might.
const FIRST: &str = "\u{89}PNG\r\n\u{1a}\n\0the first feed's icon";
const SECOND: &str = "\u{89}PNG\r\n\u{1a}\n\0the second feed's icon";

const NOT_PUBLIC: &str = "Enter the address of a feed on the public web, starting with http:// or https://.";

/// Alice, signed in on the browser's sign-in form: the response whose cookies carry her session.
async fn alice_signs_in(app: &Application) -> TestResponse {
    create!(User::factory() { email: "alice@example.org", password: "browser password" })
        .await
        .unwrap();

    browser_sign_in(app, "alice@example.org", "browser password").await
}

async fn feed_with_icon(icon: &str) -> Feed {
    let feed = Feed::factory().create().await.unwrap();
    let png = icon.as_bytes().to_vec();
    db::query!("INSERT INTO feed_icons (feed_id, png) VALUES ({feed.id}, {png})")
        .insert()
        .await
        .unwrap();

    feed
}

fn icon_path(feed: &Feed) -> String {
    format!("/feed-icons/{}", feed.icon_key)
}

#[laravel::test]
async fn a_signed_in_reader_gets_each_feed_s_own_icon_and_may_keep_it_a_day(app: Application) {
    let session = alice_signs_in(&app).await;
    let feeds = [feed_with_icon(FIRST).await, feed_with_icon(SECOND).await];

    for (feed, stored) in feeds.iter().zip([FIRST, SECOND]) {
        let icon = app.get(icon_path(feed)).with_cookies_from(&session).await;

        icon.assert_ok()
            .assert_header("content-type", "image/png")
            .assert_header("content-security-policy", "default-src 'none'; sandbox")
            .assert_header("x-content-type-options", "nosniff")
            .assert_header("cache-control", "private, max-age=86400")
            .assert_header_present("etag");
        assert_eq!(icon.text().as_bytes(), stored.as_bytes());
    }
}

#[laravel::test]
async fn the_icon_carries_no_header_beyond_its_own_and_the_server_s(app: Application) {
    let session = alice_signs_in(&app).await;
    let feed = feed_with_icon(FIRST).await;

    let icon = app.get(icon_path(&feed)).with_cookies_from(&session).await;

    icon.assert_ok();
    let allowed = [
        "content-type",
        "content-length",
        "content-security-policy",
        "cache-control",
        "etag",
        "referrer-policy",
        "set-cookie",
        "vary",
        "x-content-type-options",
        "x-frame-options",
        "x-request-id",
    ];
    for name in icon.headers().keys() {
        assert!(allowed.contains(&name.as_str()), "unexpected header {name}");
    }
}

#[laravel::test]
async fn a_browser_that_kept_the_icon_is_told_it_is_unchanged(app: Application) {
    let session = alice_signs_in(&app).await;
    let feed = feed_with_icon(FIRST).await;
    let first = app.get(icon_path(&feed)).with_cookies_from(&session).await;
    let etag = first.header("etag").unwrap();

    let again = app
        .get(icon_path(&feed))
        .with_cookies_from(&first)
        .header("if-none-match", etag)
        .await;

    again
        .assert_status(StatusCode::NOT_MODIFIED)
        .assert_header("etag", etag)
        .assert_header("cache-control", "private, max-age=86400");
    assert_eq!(again.text(), "");
}

#[laravel::test]
async fn any_signed_in_account_gets_the_same_icon_by_its_key(app: Application) {
    let feed = feed_with_icon(FIRST).await;
    let alice = User::factory().create().await.unwrap();
    let bob = User::factory().create().await.unwrap();

    let for_alice = app.get(icon_path(&feed)).acting_as(&alice).await;
    let for_bob = app.get(icon_path(&feed)).acting_as(&bob).await;

    for_bob.assert_ok();
    assert_eq!(for_bob.text().as_bytes(), FIRST.as_bytes());
    assert_eq!(for_bob.header("etag"), for_alice.header("etag"));
}

#[laravel::test]
async fn a_guest_an_unknown_key_and_a_feed_without_an_icon_get_the_same_empty_not_found(app: Application) {
    let session = alice_signs_in(&app).await;
    let feed = feed_with_icon(FIRST).await;
    let without_icon = Feed::factory().create().await.unwrap();
    let stored = app.get(icon_path(&feed)).with_cookies_from(&session).await;
    let etag = stored.header("etag").unwrap();
    let unknown = app
        .get(format!("/feed-icons/{}", laravel::str::uuid()))
        .with_cookies_from(&session)
        .await;
    unknown.assert_not_found().assert_header("cache-control", "no-store");
    assert_eq!(unknown.text(), "");

    for (miss, response) in [
        ("a guest", app.get(icon_path(&feed)).await),
        (
            "a guest who kept the icon",
            app.get(icon_path(&feed)).header("if-none-match", etag).await,
        ),
        (
            "a feed without an icon",
            app.get(icon_path(&without_icon)).with_cookies_from(&session).await,
        ),
    ] {
        assert_eq!(shape(&response), shape(&unknown), "{miss}");
        assert_eq!(response.text(), "", "{miss}");
    }
}

#[laravel::test]
async fn a_feed_id_or_a_malformed_key_is_not_found(app: Application) {
    let session = alice_signs_in(&app).await;
    let feed = feed_with_icon(FIRST).await;

    for path in [
        format!("/feed-icons/{}", feed.id),
        format!("{}0", icon_path(&feed)),
        "/feed-icons/not-a-key".to_owned(),
    ] {
        let missing = app.get(&path).with_cookies_from(&session).await;

        assert_eq!(missing.status(), StatusCode::NOT_FOUND, "GET {path}");
        missing
            .assert_header("cache-control", "no-store")
            .assert_dont_see("alice@example.org");
    }
}

/// The sidebar can ask for an icon between a refused form and the page its redirect loads, and that page must
/// still say what was wrong.
#[laravel::test]
async fn a_refused_form_keeps_its_errors_through_an_icon_request(app: Application) {
    let session = alice_signs_in(&app).await;
    let feed = feed_with_icon(FIRST).await;
    let refused = inertia_form(
        app.post("/app/subscriptions"),
        json!({ "url": "http://10.0.0.8/feed.xml" }),
    )
    .from("/app")
    .with_cookies_from(&session)
    .await;
    assert_refused(&refused, "url", NOT_PUBLIC);

    let icon = app.get(icon_path(&feed)).with_cookies_from(&refused).await;
    icon.assert_ok();

    app.get("/app")
        .with_cookies_from(&icon)
        .await
        .assert_inertia()
        .component("stream")
        .equals("errors.url", NOT_PUBLIC);
}

/// As in production, where a server failure shows no debug page.
fn without_the_debug_page() -> Application {
    app::testing::configure().with_env("APP_DEBUG", "false").create()
}

#[laravel::test(app = without_the_debug_page)]
async fn an_icon_that_fails_to_load_is_not_the_reader_s_page(app: Application) {
    let session = alice_signs_in(&app).await;
    let feed = feed_with_icon(FIRST).await;
    db::query!("ALTER TABLE feed_icons RENAME TO feed_icons_unreadable")
        .statement()
        .await
        .unwrap();

    let failed = app.get(icon_path(&feed)).with_cookies_from(&session).await;

    failed
        .assert_server_error()
        .assert_header("cache-control", "no-store")
        .assert_dont_see("alice@example.org");
}

/// What one miss shares with another: its status, its headers but the request's own id, and each cookie's name
/// and attributes, whose values are the session's own.
fn shape(response: &TestResponse) -> (StatusCode, Vec<String>) {
    let mut headers: Vec<_> = response
        .headers()
        .iter()
        .map(|(name, value)| {
            let value = value.to_str().unwrap();
            match name.as_str() {
                "x-request-id" => name.to_string(),
                "set-cookie" => {
                    let (cookie, attributes) = value.split_once(';').unwrap_or((value, ""));
                    format!("set-cookie: {};{attributes}", cookie.split('=').next().unwrap())
                }
                _ => format!("{name}: {value}"),
            }
        })
        .collect();
    headers.sort();

    (response.status(), headers)
}
