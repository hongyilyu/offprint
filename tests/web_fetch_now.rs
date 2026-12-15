//! "Fetch now": refreshing one of the account's feeds while the reader waits.

mod support;

use app::actions::feeds::backoff;
use app::models::{FailureKind, User};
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

#[laravel::test]
async fn fetch_now_on_a_feed_that_fails_goes_back_with_the_failure_recorded(app: Application) {
    app.freeze_second();
    let library = library().await;
    let _parser = parser();
    let http = client::fake().with("example.org/feed.xml", client::response().status(503));

    fetch_now(&app, &library.alice, library.blog.id)
        .await
        .assert_redirect_back_without_errors();

    let feed = reload(&library.blog).await;
    assert_eq!(
        (feed.failure_count, feed.failure_kind, feed.next_fetch_at),
        (
            1,
            Some(FailureKind::Status(503)),
            laravel::now().timestamp() + backoff(1)
        )
    );
    http.assert_sent_count(1);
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
