//! The reader's Refresh and Refresh all feeds: refreshing one of the account's feeds, a folder's or every one
//! while the reader waits.

mod support;

use std::time::{Duration, Instant};

use app::actions::feeds::{REQUEST_REFRESH_SECONDS, backoff};
use app::models::{FailureKind, Feed, Folder, Subscription, User};
use laravel::http::client;
use laravel::model::create;
use laravel::task;
use laravel::testing::TestRequest;
use laravel::testing::prelude::*;
use serde_json::Value;
use support::{Library, entries_of, library, parser, reload, rss};

/// A refresh as the reader asks for it, naming the feeds in its body.
fn refresh(app: &Application, user: &User, body: Value) -> TestRequest {
    app.post("/app/feed-refreshes").acting_as(user).json(body)
}

/// A second feed of Alice's, in no folder.
async fn unfiled_feed(library: &Library) -> Feed {
    let feed = create!(Feed::factory() { url: "https://other.example.org/feed.xml" })
        .await
        .unwrap();
    create!(Subscription {
        user: &library.alice,
        feed: &feed
    })
    .await
    .unwrap();

    feed
}

#[laravel::test]
async fn refreshing_a_feed_fetches_it_while_the_reader_waits(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let _parser = parser();
    let http = client::fake().with(
        "example.org/feed.xml",
        rss(&[("new-1", "New one"), ("new-2", "New two")]),
    );

    refresh(&app, &library.alice, json!({ "feed": library.blog.id }))
        .await
        .assert_no_content();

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
async fn refreshing_a_feed_that_fails_answers_with_the_failure_recorded(app: Application) {
    app.freeze_second();
    let library = library().await;
    let _parser = parser();
    let http = client::fake().with("example.org/feed.xml", client::response().status(503));

    refresh(&app, &library.alice, json!({ "feed": library.blog.id }))
        .await
        .assert_no_content();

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
async fn refreshing_a_folder_fetches_its_feeds_and_no_other(app: Application) {
    app.freeze_second();
    let library = library().await;
    let other = unfiled_feed(&library).await;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    refresh(&app, &library.alice, json!({ "folder": "Tech" }))
        .await
        .assert_no_content();

    http.assert_sent_count(1);
    assert_eq!(
        reload(&library.blog).await.last_fetched_at,
        Some(laravel::now().timestamp())
    );
    for feed in [&other, &library.bob_feed] {
        assert_eq!(reload(feed).await.next_fetch_at, feed.next_fetch_at);
    }
}

#[laravel::test]
async fn refreshing_all_fetches_every_feed_the_account_subscribes_to_and_no_other(app: Application) {
    app.freeze_second();
    let library = library().await;
    let other = unfiled_feed(&library).await;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    refresh(&app, &library.alice, json!({ "all": true }))
        .await
        .assert_no_content();

    http.assert_sent_count(2);
    for feed in [&library.blog, &other] {
        assert_eq!(reload(feed).await.last_fetched_at, Some(laravel::now().timestamp()));
    }
    assert_eq!(
        reload(&library.bob_feed).await.next_fetch_at,
        library.bob_feed.next_fetch_at
    );
}

#[laravel::test]
async fn refreshing_an_empty_folder_or_library_fetches_nothing(app: Application) {
    let library = library().await;
    let newcomer = User::factory().create().await.unwrap();
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    refresh(&app, &library.alice, json!({ "folder": "Empty" }))
        .await
        .assert_no_content();
    refresh(&app, &newcomer, json!({ "all": true }))
        .await
        .assert_no_content();

    http.assert_nothing_sent();
}

#[laravel::test]
async fn refreshing_what_the_account_doesnt_have_is_not_found(app: Application) {
    let library = library().await;
    create!(Folder {
        user: &library.bob,
        name: "Bob's"
    })
    .await
    .unwrap();
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    for body in [
        json!({ "feed": library.bob_feed.id }),
        json!({ "feed": 999_999_999 }),
        json!({ "folder": "Missing" }),
        json!({ "folder": "Bob's" }),
    ] {
        refresh(&app, &library.alice, body).await.assert_not_found();
    }

    http.assert_nothing_sent();
    assert_eq!(
        reload(&library.bob_feed).await.next_fetch_at,
        library.bob_feed.next_fetch_at
    );
}

#[laravel::test]
async fn a_refresh_names_one_scope(app: Application) {
    let library = library().await;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    for body in [
        json!({}),
        json!({ "feed": library.blog.id, "all": true }),
        json!({ "feed": library.blog.id, "folder": "Tech" }),
        json!({ "starred": true }),
    ] {
        refresh(&app, &library.alice, body)
            .await
            .assert_unprocessable()
            .assert_invalid(&["all"]);
    }

    http.assert_nothing_sent();
}

#[laravel::test]
async fn a_guest_refreshes_nothing(app: Application) {
    library().await;
    let http = client::fake().with("*", rss(&[("a", "A")]));

    app.post("/app/feed-refreshes")
        .json(json!({ "all": true }))
        .await
        .assert_unauthorized();

    http.assert_nothing_sent();
}

/// Every fetch answers only once the request's wait is over, so the two feeds due last are never started: the one
/// already due keeps its time, and the one not due yet is made due.
#[laravel::test]
async fn feeds_the_wait_never_reached_are_made_due(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let now = laravel::now().timestamp();
    let alice = User::factory().create().await?;
    let mut feeds = Vec::new();
    for (name, due) in (1..=9)
        .map(|hours| (format!("due-{hours}"), now - (10 - hours).hours()))
        .chain([("not-due".to_owned(), now + 1.hours())])
    {
        let feed = create!(Feed::factory() {
            url: format!("https://slow.example.org/{name}.xml"),
            next_fetch_at: due,
        })
        .await?;
        create!(Subscription {
            user: &alice,
            feed: &feed
        })
        .await?;
        feeds.push(feed);
    }
    let _parser = parser();
    let answer_at = Instant::now() + Duration::from_secs(REQUEST_REFRESH_SECONDS + 1);
    let http = client::fake().with("slow.example.org/*", move |_: &client::Request| {
        std::thread::sleep(answer_at.saturating_duration_since(Instant::now()));
        rss(&[("a", "A")])
    });

    refresh(&app, &alice, json!({ "all": true })).await.assert_no_content();

    let [first, .., last_due, not_due] = feeds.as_slice() else {
        unreachable!("ten feeds")
    };
    task::timeout(5.seconds(), async {
        while reload(not_due).await.next_fetch_at != now {}
        while reload(first).await.last_fetched_at.is_none() {}
    })
    .await
    .expect("the feed the wait never reached is made due, and a refresh under way still ends");
    assert_eq!(reload(last_due).await.next_fetch_at, last_due.next_fetch_at);
    http.assert_sent(|request| request.url() == first.url);
    for unreached in [last_due, not_due] {
        http.assert_not_sent(|request| request.url() == unreached.url);
    }

    Ok(())
}
