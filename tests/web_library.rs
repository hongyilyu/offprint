//! The reader's library, on every page beside the account's articles: its feeds with their folders, unread
//! counts, where their polling stands and their icons, and every folder it has, for the signed-in account only.

mod support;

use app::actions::feeds;
use app::actions::subscriptions::{self, FeedUrl};
use app::models::{FailureKind, Feed, Subscription, User};
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::Value;
use support::{library, parser, store_icon};

/// The reader's page for the account, as text and as the status of its first feed.
async fn first_status(app: &Application, user: &User) -> (String, Value) {
    let page = app.get("/app").acting_as(user).await;
    let status = page.assert_inertia().page().props["library"]["subscriptions"][0]["status"].clone();

    (page.text(), status)
}

#[laravel::test]
async fn the_library_lists_the_accounts_own_feeds_with_folders_and_unread_counts(app: Application) {
    let library = library().await;

    app.get("/app")
        .acting_as(&library.alice)
        .await
        .assert_inertia()
        .equals(
            "library.subscriptions",
            json!([{
                "feed_id": library.blog.id,
                "title": "Example Blog",
                "url": "https://example.org/feed.xml",
                "folder": "Tech",
                "unread": 4,
                "status": { "state": "waiting" },
                "icon_url": null,
            }]),
        )
        .equals(
            "library.folders",
            json!([{ "name": "Empty", "unread": 0 }, { "name": "Tech", "unread": 4 }]),
        );

    app.get("/app")
        .acting_as(&library.bob)
        .await
        .assert_inertia()
        .has_count("library.subscriptions", 1)
        .equals("library.subscriptions.0.feed_id", library.bob_feed.id)
        .equals("library.subscriptions.0.unread", 3)
        .equals("library.subscriptions.0.folder", json!(null))
        .equals("library.folders", json!([]));
}

#[laravel::test]
async fn a_shared_feed_counts_only_the_accounts_own_unread_articles(app: Application) {
    let library = library().await;
    create!(Subscription {
        user: &library.bob,
        feed: &library.blog
    })
    .await
    .unwrap();

    app.get("/app")
        .acting_as(&library.alice)
        .await
        .assert_inertia()
        .equals("library.subscriptions.0.unread", 4)
        .equals(
            "library.folders",
            json!([{ "name": "Empty", "unread": 0 }, { "name": "Tech", "unread": 4 }]),
        );
}

#[laravel::test]
async fn a_feed_with_a_stored_icon_has_its_path_and_one_without_has_none(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let news = Feed::factory().create().await?;
    create!(Subscription {
        user: &library.alice,
        feed: &news
    })
    .await?;
    store_icon(&library.blog, b"\x89PNG").await;
    let icon_url = format!("/feed-icons/{}", library.blog.icon_key);

    app.get("/app")
        .acting_as(&library.alice)
        .await
        .assert_inertia()
        .equals("library.subscriptions.0.feed_id", news.id)
        .equals("library.subscriptions.0.icon_url", json!(null))
        .equals("library.subscriptions.1.feed_id", library.blog.id)
        .equals("library.subscriptions.1.icon_url", &icon_url);
    app.get(&icon_url)
        .acting_as(&library.alice)
        .await
        .assert_ok()
        .assert_header("content-type", "image/png");

    Ok(())
}

#[laravel::test]
async fn each_subscription_says_where_its_feeds_polling_stands(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let url = "https://flaky.example.org/feed.xml";
    subscriptions::subscribe(user.id, &FeedUrl::parse(url).unwrap(), None).await?;
    let status = async || first_status(&app, &user).await.1;
    let feed = async || Feed::first_where(Feed::url.eq(url)).await.unwrap().unwrap();
    let _parser = parser();
    assert_eq!(status().await, json!({ "state": "waiting" }));

    for failures in 1..=2 {
        app.travel_to(feed().await.next_fetch_at);
        let failing = client::fake().with("flaky.example.org/*", client::response().status(503));
        feeds::refresh_due_feeds().await?;
        drop(failing);
        let failed = feed().await;
        assert!(failed.next_fetch_at > laravel::now().timestamp());
        assert_eq!(
            status().await,
            json!({
                "state": "failing",
                "error": "the server answered 503",
                "retry_at": failed.next_fetch_at,
                "failures": failures,
            })
        );
    }

    app.travel_to(feed().await.next_fetch_at);
    let healthy = client::fake().with(
        "flaky.example.org/*",
        r#"<rss version="2.0"><channel><title>Flaky</title></channel></rss>"#,
    );
    feeds::refresh_due_feeds().await?;
    drop(healthy);
    let fetched_at = laravel::now().timestamp();
    assert_eq!(status().await, json!({ "state": "fetched", "at": fetched_at }));
    let fetched = feed().await;
    assert_eq!(fetched.failure_kind, None);

    app.travel_to(fetched.next_fetch_at);
    let _unreachable = client::fake().with("flaky.example.org/*", client::failed_connection());
    feeds::refresh_due_feeds().await?;
    assert_eq!(
        status().await,
        json!({
            "state": "failing",
            "error": "the server couldn't be reached",
            "retry_at": feed().await.next_fetch_at,
            "failures": 1,
        })
    );

    Ok(())
}

#[laravel::test]
async fn each_kind_of_failure_reaches_the_reader_as_its_fixed_sentence(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let raw = "error sending request for url (http://db.corp/feed): connection refused";
    for (kind, shown) in [
        (FailureKind::PrivateHost, "the URL isn't a public http or https URL"),
        (FailureKind::Status(404), "the server answered 404"),
        (FailureKind::TooLarge, "the response is larger than 10 MiB"),
        (FailureKind::TimedOut, "the server took too long to answer"),
        (FailureKind::Unreachable, "the server couldn't be reached"),
        (FailureKind::NotAFeed, "the response isn't a feed"),
        (FailureKind::ParseFailed, "the feed couldn't be parsed"),
        (FailureKind::NotStored, "the feed couldn't be stored"),
    ] {
        db::query!("UPDATE feeds SET last_error = {raw}, failure_kind = {kind} WHERE id = {library.blog.id}")
            .update()
            .await?;

        let (page, status) = first_status(&app, &library.alice).await;

        assert_eq!(status["state"], "failing", "{kind:?}");
        assert_eq!(status["error"], shown, "{kind:?}");
        assert!(!page.contains("db.corp"), "{kind:?}: {page}");
    }

    Ok(())
}

/// A redirect can point the poller at a host only the server's network knows, and the network's error
/// names it; the reader learns only that the server couldn't be reached.
#[laravel::test]
async fn a_network_error_naming_an_internal_host_never_reaches_the_browser(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let now = laravel::now().timestamp();
    db::query!("UPDATE feeds SET next_fetch_at = {now} WHERE id = {library.blog.id}")
        .update()
        .await?;
    let _parser = parser();
    let _http = client::fake()
        .with(
            "example.org/feed.xml",
            client::response()
                .status(302)
                .header("location", "http://db.corp/feed.xml"),
        )
        .with("db.corp/*", client::failed_connection());

    feeds::refresh_due_feeds().await?;

    let feed = Feed::find(library.blog.id).await?.unwrap();
    assert!(
        feed.last_error.as_deref().unwrap().contains("db.corp"),
        "{:?}",
        feed.last_error
    );
    assert_eq!(feed.failure_kind, Some(FailureKind::Unreachable));
    let (page, status) = first_status(&app, &library.alice).await;
    assert_eq!(status["error"], "the server couldn't be reached");
    assert!(!page.contains("db.corp"), "{page}");

    Ok(())
}
