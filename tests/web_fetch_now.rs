//! "Fetch now": refreshing one of the account's feeds while the reader waits.

mod support;

use app::actions::feeds::POLLER_LOCK;
use app::models::User;
use laravel::db;
use laravel::http::client;
use laravel::testing::TestRequest;
use laravel::testing::prelude::*;
use support::{entries_of, inertia_form, library, parser, reload, rss};

/// "Fetch now", pressed in the feed's settings on its page.
fn fetch_now(app: &Application, user: &User, feed_id: i64) -> TestRequest {
    inertia_form(
        app.post(format!("/app/subscriptions/{feed_id}/refresh"))
            .acting_as(user),
        json!({}),
    )
    .from(&format!("/app/feeds/{feed_id}"))
}

#[laravel::test]
async fn fetch_now_refreshes_the_feed_while_the_reader_waits(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let _parser = parser();
    let http = client::fake().with(
        "example.org/feed.xml",
        rss(&[("new-1", "New one"), ("new-2", "New two")]),
    );

    fetch_now(&app, &library.alice, library.blog.id)
        .await
        .assert_redirect_back_without_errors();

    http.assert_sent_count(1);
    let feed = reload(&library.blog).await;
    assert_eq!(
        (feed.last_fetched_at, feed.failure_kind),
        (Some(laravel::now().timestamp()), None)
    );
    let titles: Vec<String> = entries_of(&library.blog)
        .await
        .into_iter()
        .map(|entry| entry.title)
        .collect();
    assert!(titles.contains(&"New two".to_owned()), "{titles:?}");
    let page = app.get("/app").acting_as(&library.alice).await;
    assert_eq!(
        page.assert_inertia().page().props["library"]["subscriptions"][0]["unread"],
        6,
        "the library's 4 unread entries and the 2 new ones"
    );

    Ok(())
}

/// The test session takes the poller's lock as another process would. The request's own attempt runs on
/// a connection of its own, so it finds the lock taken rather than waiting for the test's one connection.
#[laravel::test]
async fn fetch_now_while_another_refresh_holds_the_lock_leaves_the_feed_as_it_stood(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let (earlier, later) = (
        laravel::now().timestamp() - 1.hour(),
        laravel::now().timestamp() + 1.hour(),
    );
    db::query!("UPDATE feeds SET last_fetched_at = {earlier}, next_fetch_at = {later} WHERE id = {library.blog.id}")
        .update()
        .await?;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));
    let acquired = db::query!("SELECT pg_try_advisory_xact_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    assert_eq!(acquired, Some(true), "the test session takes the lock first");

    fetch_now(&app, &library.alice, library.blog.id)
        .await
        .assert_redirect_back_without_errors()
        .assert_nothing_reported();

    http.assert_nothing_sent();
    let feed = reload(&library.blog).await;
    assert_eq!((feed.last_fetched_at, feed.next_fetch_at), (Some(earlier), later));
    app.get("/app")
        .acting_as(&library.alice)
        .await
        .assert_inertia()
        .equals("library.subscriptions.0.status.at", earlier);

    Ok(())
}

#[laravel::test]
async fn fetch_now_is_not_found_for_a_feed_the_account_doesnt_subscribe_to(app: Application) {
    let library = library().await;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    for feed_id in [library.bob_feed.id, 999_999_999] {
        fetch_now(&app, &library.alice, feed_id).await.assert_not_found();
    }

    http.assert_nothing_sent();
    assert_eq!(
        reload(&library.bob_feed).await.next_fetch_at,
        library.bob_feed.next_fetch_at
    );
}
