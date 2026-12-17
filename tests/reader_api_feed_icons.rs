//! A feed's stored icon on the Google Reader API, served by `icon_key` only to an authenticated
//! account subscribed to that feed.

mod support;

use app::actions::app_passwords;
use app::models::{Feed, Subscription, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use sha2::{Digest, Sha256};
use support::{ReaderRequest, sign_in, store_icon};

const FIRST: &[u8] = b"\x89PNG\r\n\x1a\n\0the first feed's icon";
const SECOND: &[u8] = b"\x89PNG\r\n\x1a\n\0the second feed's icon";

fn icon_path(feed: &Feed) -> String {
    format!("/reader/api/0/feed-icons/{}", feed.icon_key)
}

fn etag_of(body: &[u8]) -> String {
    format!("\"{}\"", hex::encode(&Sha256::digest(body)[..16]))
}

#[laravel::test]
async fn an_authenticated_client_gets_each_subscribed_feed_s_icon_and_can_revalidate_it(
    app: Application,
) -> laravel::Result<()> {
    let alice = User::factory().create().await?;
    let first = Feed::factory().create().await?;
    let second = Feed::factory().create().await?;
    for (feed, stored) in [(&first, FIRST), (&second, SECOND)] {
        create!(Subscription {
            user: &alice,
            feed: feed
        })
        .await?;
        store_icon(feed, stored).await;
    }
    let auth = sign_in(&app, &alice).await;

    for (feed, stored) in [(&first, FIRST), (&second, SECOND)] {
        let icon = app.get(icon_path(feed)).reader(&auth).await;

        icon.assert_ok()
            .assert_header("content-type", "image/png")
            .assert_header("content-security-policy", "default-src 'none'; sandbox")
            .assert_header("x-content-type-options", "nosniff")
            .assert_header("cache-control", "private, max-age=86400")
            .assert_header("etag", &etag_of(stored));
    }

    let again = app
        .get(icon_path(&first))
        .reader(&auth)
        .header("if-none-match", etag_of(FIRST))
        .await;
    again
        .assert_status(StatusCode::NOT_MODIFIED)
        .assert_header("etag", &etag_of(FIRST))
        .assert_header("cache-control", "private, max-age=86400");
    assert_eq!(again.text(), "");

    // Leading double slashes route like every other Reader API path.
    app.get(format!("/{}", icon_path(&first)))
        .reader(&auth)
        .await
        .assert_ok()
        .assert_header("etag", &etag_of(FIRST));

    Ok(())
}

#[laravel::test]
async fn reader_api_feed_icons_require_a_live_google_login_token(app: Application) -> laravel::Result<()> {
    let alice = create!(User::factory() { email: "alice@example.org" }).await?;
    let feed = Feed::factory().create().await?;
    create!(Subscription {
        user: &alice,
        feed: &feed
    })
    .await?;
    store_icon(&feed, FIRST).await;
    let secret = app_passwords::issue(&alice, "phone").await?;
    let auth = app_passwords::sign_in("alice@example.org", &secret).await?.unwrap();

    for response in [
        app.get(icon_path(&feed)).await,
        app.get(icon_path(&feed)).reader("bogus").await,
        app.get(icon_path(&feed))
            .header("authorization", format!("Bearer {auth}"))
            .await,
    ] {
        response.assert_unauthorized();
    }

    app_passwords::revoke(&alice, "phone").await?;
    app.get(icon_path(&feed)).reader(&auth).await.assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn unsubscribed_missing_unknown_and_malformed_keys_are_not_found(app: Application) -> laravel::Result<()> {
    let alice = User::factory().create().await?;
    let bob = User::factory().create().await?;
    let bobs_feed = Feed::factory().create().await?;
    let without_icon = Feed::factory().create().await?;
    create!(Subscription {
        user: &bob,
        feed: &bobs_feed
    })
    .await?;
    store_icon(&bobs_feed, FIRST).await;
    create!(Subscription {
        user: &alice,
        feed: &without_icon
    })
    .await?;
    let auth = sign_in(&app, &alice).await;

    for path in [
        icon_path(&bobs_feed),
        icon_path(&without_icon),
        format!("/reader/api/0/feed-icons/{}", laravel::str::uuid()),
    ] {
        let missing = app.get(&path).reader(&auth).await;
        missing.assert_not_found().assert_header("cache-control", "no-store");
        assert_eq!(missing.text(), "", "GET {path}");
    }

    for path in [
        format!("/reader/api/0/feed-icons/{}", bobs_feed.id),
        format!("{}0", icon_path(&bobs_feed)),
        "/reader/api/0/feed-icons/not-a-key".to_owned(),
    ] {
        app.get(&path).reader(&auth).await.assert_not_found();
    }

    Ok(())
}
