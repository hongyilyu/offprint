//! A feed's stored icon, which the reader loads by the feed's `icon_key` for a signed-in account only.

mod support;

use app::models::{Feed, Subscription, User};
use laravel::db;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::json;
use support::inertia_form;

/// The route serves the stored bytes whatever they are, so the server's own icon stands in for a feed's.
const PNG: &[u8] = include_bytes!("../public/apple-touch-icon.png");

/// Alice subscribes to a feed whose icon is stored.
async fn stored_icon() -> (User, Feed) {
    let alice = User::factory().create().await.unwrap();
    let feed = Feed::factory().create().await.unwrap();
    create!(Subscription {
        user: &alice,
        feed: &feed
    })
    .await
    .unwrap();
    let png = PNG.to_vec();
    db::query!("INSERT INTO feed_icons (feed_id, png) VALUES ({feed.id}, {png})")
        .insert()
        .await
        .unwrap();

    (alice, feed)
}

fn icon_path(feed: &Feed) -> String {
    format!("/feed-icons/{}", feed.icon_key)
}

#[laravel::test]
async fn a_signed_in_reader_gets_the_stored_icon_and_may_keep_it_a_day(app: Application) {
    let (alice, feed) = stored_icon().await;

    let icon = app.get(icon_path(&feed)).acting_as(&alice).await;

    icon.assert_ok()
        .assert_header("content-type", "image/png")
        .assert_header("content-length", &PNG.len().to_string())
        .assert_header("content-security-policy", "default-src 'none'; sandbox")
        .assert_header("x-content-type-options", "nosniff")
        .assert_header("cache-control", "private, max-age=86400")
        .assert_header_present("etag");
    // TestResponse gives its body only as lossy text; with the exact length above, that pins the bytes.
    assert_eq!(icon.text(), String::from_utf8_lossy(PNG));
}

#[laravel::test]
async fn the_icon_carries_no_header_beyond_its_own_and_the_server_s(app: Application) {
    let (alice, feed) = stored_icon().await;

    let icon = app.get(icon_path(&feed)).acting_as(&alice).await;

    let allowed = [
        "content-type",
        "content-length",
        "content-security-policy",
        "cache-control",
        "etag",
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
    let (alice, feed) = stored_icon().await;
    let first = app.get(icon_path(&feed)).acting_as(&alice).await;
    let etag = first.header("etag").unwrap();

    let again = app
        .get(icon_path(&feed))
        .acting_as(&alice)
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
    let (alice, feed) = stored_icon().await;
    let bob = User::factory().create().await.unwrap();

    let for_alice = app.get(icon_path(&feed)).acting_as(&alice).await;
    let for_bob = app.get(icon_path(&feed)).acting_as(&bob).await;

    for_bob.assert_ok();
    assert_eq!(for_bob.text(), for_alice.text());
    assert_eq!(for_bob.header("etag"), for_alice.header("etag"));
}

#[laravel::test]
async fn the_icon_sets_no_cookie_the_reader_s_pages_do_not(app: Application) {
    let (alice, feed) = stored_icon().await;

    let icon = app.get(icon_path(&feed)).acting_as(&alice).await;
    let page = app.get("/app").acting_as(&alice).await;

    icon.assert_ok();
    let on_the_page = cookie_names(&page);
    for name in cookie_names(&icon) {
        assert!(on_the_page.contains(&name), "the icon sets {name}, which /app doesn't");
    }
}

#[laravel::test]
async fn a_guest_gets_the_answer_an_unknown_key_gets_and_signing_in_next_opens_the_reader(app: Application) {
    let (alice, feed) = stored_icon().await;
    let stored = app.get(icon_path(&feed)).acting_as(&alice).await;
    let etag = stored.header("etag").unwrap().to_owned();
    let unknown = app
        .get(format!("/feed-icons/{}", laravel::str::uuid()))
        .acting_as(&alice)
        .await;

    for guest in [
        app.get(icon_path(&feed)).await,
        app.get(icon_path(&feed)).header("if-none-match", &etag).await,
    ] {
        assert_eq!(guest.status(), StatusCode::NOT_FOUND);
        assert_eq!(headers(&guest), headers(&unknown));
        assert_eq!(guest.text(), unknown.text());
    }

    create!(User::factory() { email: "bob@example.org", password: "browser password" })
        .await
        .unwrap();
    let guest = app.get(icon_path(&feed)).await;
    inertia_form(
        app.post("/app/login"),
        json!({ "email": "bob@example.org", "password": "browser password" }),
    )
    .with_cookies_from(&guest)
    .await
    .assert_redirect_to("/app");
}

#[laravel::test]
async fn an_unknown_key_a_feed_without_an_icon_a_feed_id_and_a_malformed_key_get_the_same_not_found(app: Application) {
    let (alice, feed) = stored_icon().await;
    let without_icon = Feed::factory().create().await.unwrap();
    let unknown = app
        .get(format!("/feed-icons/{}", laravel::str::uuid()))
        .acting_as(&alice)
        .await;
    unknown.assert_not_found().assert_header("cache-control", "no-store");

    for path in [
        icon_path(&without_icon),
        format!("/feed-icons/{}", feed.id),
        format!("{}0", icon_path(&feed)),
        "/feed-icons/not-a-key".to_owned(),
    ] {
        let missing = app.get(&path).acting_as(&alice).await;

        assert_eq!(missing.status(), StatusCode::NOT_FOUND, "GET {path}");
        assert_eq!(headers(&missing), headers(&unknown), "GET {path}");
        assert_eq!(missing.text(), unknown.text(), "GET {path}");
    }
}

fn cookie_names(response: &TestResponse) -> Vec<String> {
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .map(|value| value.to_str().unwrap().split('=').next().unwrap().to_owned())
        .collect()
}

/// The response's headers but the ones each request gets afresh.
fn headers(response: &TestResponse) -> Vec<(String, String)> {
    let mut headers: Vec<_> = response
        .headers()
        .iter()
        .filter(|(name, _)| *name != "set-cookie" && *name != "x-request-id")
        .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_owned()))
        .collect();
    headers.sort();

    headers
}
