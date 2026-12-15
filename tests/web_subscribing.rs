//! The reader's Subscribe: subscribing to a feed URL and opening its page, the first fetch of a feed no
//! account reads yet during the request, refusing a page that isn't a feed, and filing the subscription in
//! the same step.

mod support;

use std::sync::Arc;

use app::actions::feeds::{self, POLLER_LOCK, backoff};
use app::models::{FailureKind, Feed, Folder, Subscription, User};
use laravel::db;
use laravel::http::client;
use laravel::task;
use laravel::testing::TestRequest;
use laravel::testing::prelude::*;
use serde_json::Value;
use support::{assert_refused, inertia_form, library, parser, rss};
use tokio::sync::Notify;

const NOT_A_FEED: &str = "That address isn't a feed. Enter the address of the site's RSS or Atom feed.";

/// A subscribe from the reader's Subscribe dialog, on the page of every article.
fn subscribe(app: &Application, user: &User, body: Value) -> TestRequest {
    inertia_form(app.post("/app/subscriptions").acting_as(user), body).from("/app")
}

async fn feed_at(url: &str) -> Feed {
    Feed::first_where(Feed::url.eq(url)).await.unwrap().unwrap()
}

/// A site's page typed into the feed address box is the browser's ordinary mistake: its own first fetch
/// finding no feed refuses the address and keeps no subscription or folder, so no feed is left failing forever.
/// The same address typed again is fetched and refused again.
#[laravel::test]
async fn subscribing_to_a_page_that_isnt_a_feed_is_refused(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let _parser = parser();
    let http = client::fake().with("blog.example.org/*", "<!doctype html><html><body>A blog</body></html>");

    let body = json!({ "url": "https://blog.example.org/", "folder": "News" });
    let refused = subscribe(&app, &user, body.clone()).await;
    assert_refused(&refused, "url", NOT_A_FEED);
    app.travel(5.seconds());
    let refused = subscribe(&app, &user, body).await;
    assert_refused(&refused, "url", NOT_A_FEED);

    http.assert_sent_count(2);
    app.assert_database_count("subscriptions", 0).await;
    app.assert_database_count("folders", 0).await;
    assert_eq!(
        feed_at("https://blog.example.org/").await.failure_kind,
        Some(FailureKind::NotAFeed)
    );

    Ok(())
}

#[laravel::test]
async fn subscribing_opens_the_feed_shared_by_its_url_and_files_it_in_a_folder(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let url = "https://news.example.org/feed.xml?format=rss";
    let _parser = parser();
    let http = client::fake().with("news.example.org/*", rss(&[("a", "A")]));

    let by_alice = subscribe(
        &app,
        &library.alice,
        json!({ "url": format!("  {url} "), "folder": "News" }),
    )
    .await;
    let feed = feed_at(url).await;
    by_alice.assert_redirect_to(format!("/app/feeds/{}", feed.id));
    assert_eq!(
        feed.last_fetched_at,
        Some(laravel::now().timestamp()),
        "the new feed is fetched during the request, as quickadd fetches it"
    );

    subscribe(&app, &library.bob, json!({ "url": url }))
        .await
        .assert_redirect_to(format!("/app/feeds/{}", feed.id));

    http.assert_sent_count(1);
    app.assert_database_count("feeds", 3).await;
    let news = Folder::first_where(Folder::user_id.eq(library.alice.id) & Folder::name.eq("News"))
        .await?
        .unwrap();
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": feed.id, "folder_id": news.id }),
    )
    .await;
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.bob.id, "feed_id": feed.id, "folder_id": null }),
    )
    .await;

    Ok(())
}

/// An add that meets another refresh holding the poller's lock fetches nothing: it answers at once, filed,
/// and leaves the feed due for the tick, and the account's next new feed still gets its first fetch. The
/// test session holds the lock as another process would, in a session lock it can let go of before the
/// test ends.
#[laravel::test]
async fn an_add_that_met_a_held_lock_leaves_the_feed_due_for_the_tick(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    let held = db::query!("SELECT pg_try_advisory_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    assert_eq!(held, Some(true), "the test session takes the lock first");
    let added = subscribe(
        &app,
        &user,
        json!({ "url": "https://one.example.org/feed.xml", "folder": "News" }),
    )
    .await;
    db::query!("SELECT pg_advisory_unlock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    let one = feed_at("https://one.example.org/feed.xml").await;
    added
        .assert_redirect_to(format!("/app/feeds/{}", one.id))
        .assert_nothing_reported();
    http.assert_nothing_sent();
    assert!(one.next_fetch_at <= laravel::now().timestamp(), "it is due");
    assert_filed_in_news(&user, &one).await?;
    subscribe(
        &app,
        &user,
        json!({ "url": "https://two.example.org/feed.xml", "folder": "News" }),
    )
    .await
    .assert_redirect();

    http.assert_sent_count(1);

    Ok(())
}

async fn assert_filed_in_news(user: &User, feed: &Feed) -> laravel::Result<()> {
    let news = Folder::first_where(Folder::user_id.eq(user.id) & Folder::name.eq("News"))
        .await?
        .unwrap();
    let subscription = Subscription::first_where(Subscription::user_id.eq(user.id) & Subscription::feed_id.eq(feed.id))
        .await?
        .unwrap();
    assert_eq!(subscription.folder_id, Some(news.id), "{} is filed in News", feed.url);

    Ok(())
}

/// A reader who reloads or closes the tab while a new feed's first fetch runs drops the request there. It
/// was never answered, so it leaves nothing for the account, for a feed or a page alike, and the fetch
/// still finishes on its own.
#[laravel::test]
async fn a_subscribe_dropped_during_its_first_fetch_leaves_nothing(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let _parser = parser();
    let fetching = Arc::new(Notify::new());
    let _http = client::fake().with("*.example.org/*", {
        let fetching = fetching.clone();
        move |request: &client::Request| {
            fetching.notify_one();
            if request.url().starts_with("https://news.") {
                rss(&[("a", "A")])
            } else {
                "<!doctype html><html><body>A blog</body></html>".to_owned()
            }
        }
    });

    for url in ["https://news.example.org/feed.xml", "https://blog.example.org/"] {
        let subscribing = subscribe(&app, &user, json!({ "url": url, "folder": "News" }));
        task::select! {
            _ = subscribing => panic!("the subscribe answered before its fetch reached the publisher"),
            () = fetching.notified() => {}
        }
        task::timeout(5.seconds(), async {
            while feeds::refresh_due_feeds().await?.is_none() {}
            Ok::<_, laravel::Error>(())
        })
        .await
        .expect("the detached first fetch lets go of the poller's lock")?;
    }

    app.assert_database_count("subscriptions", 0).await;
    app.assert_database_count("folders", 0).await;
    let feed = feed_at("https://news.example.org/feed.xml").await;
    assert!(feed.last_fetched_at.is_some(), "the fetch finished without the request");
    assert_eq!(
        feed_at("https://blog.example.org/").await.failure_kind,
        Some(FailureKind::NotAFeed)
    );

    Ok(())
}

#[laravel::test]
async fn a_new_feed_whose_first_fetch_fails_is_filed_and_due_again_on_its_backoff(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let url = "https://news.example.org/feed.xml";
    let _parser = parser();
    let failing = client::fake().with("news.example.org/*", client::response().status(503));

    subscribe(&app, &user, json!({ "url": url, "folder": "News" }))
        .await
        .assert_redirect();
    let feed = feed_at(url).await;
    assert_filed_in_news(&user, &feed).await?;
    assert_eq!(
        (feed.failure_count, feed.next_fetch_at, feed.refresh_requested_at),
        (1, laravel::now().timestamp() + backoff(1), None)
    );

    failing.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn only_public_web_feed_urls_can_be_subscribed_to(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let refused = subscribe(&app, &user, json!({ "url": "http://10.0.0.8/feed.xml" })).await;
    assert_refused(
        &refused,
        "url",
        "Enter the address of a feed on the public web, starting with http:// or https://.",
    );
    app.assert_database_count("feeds", 0).await;

    let refused = subscribe(
        &app,
        &user,
        json!({ "url": "https://example.org/feed.xml", "folder": "." }),
    )
    .await;
    assert_refused(&refused, "folder", "A folder name can't be empty");
    app.assert_database_count("feeds", 0).await;
    app.assert_database_count("folders", 0).await;

    Ok(())
}
