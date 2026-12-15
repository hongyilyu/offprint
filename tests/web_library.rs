//! The reader's library, on every page beside the account's articles: its feeds with their folders, unread
//! counts and where their polling stands, and every folder it has, for the signed-in account only. Its stream
//! pages are named by their own handlers, so a redirect can name one.

mod support;

use app::actions::feeds;
use app::actions::subscriptions::{self, FeedUrl};
use app::http::handlers::streams;
use app::models::{FailureKind, Feed, User};
use laravel::db;
use laravel::http::client;
use laravel::testing::prelude::*;
use serde_json::Value;
use support::{library, parser, rss};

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
async fn each_subscription_says_where_its_feeds_polling_stands(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let url = "https://flaky.example.org/feed.xml";
    subscriptions::subscribe(user.id, &FeedUrl::parse(url).unwrap(), None).await?;
    let status = async || first_status(&app, &user).await.1;
    let feed = async || Feed::first_where(Feed::url.eq(url)).await.unwrap().unwrap();
    let _parser = parser();
    assert_eq!(status().await, json!({ "state": "waiting" }));
    let failed_at = laravel::now().timestamp();

    for _ in 0..2 {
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
                "since": failed_at,
            }),
            "later failures keep the first one's time"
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
    assert_eq!((fetched.failure_kind, fetched.failing_since), (None, None));

    app.travel_to(fetched.next_fetch_at);
    assert_eq!(
        status().await,
        json!({ "state": "queued" }),
        "due again, before the tick runs it"
    );
    let _unreachable = client::fake().with("flaky.example.org/*", client::failed_connection());
    feeds::refresh_due_feeds().await?;
    assert_eq!(
        status().await,
        json!({
            "state": "failing",
            "error": "the server couldn't be reached",
            "retry_at": feed().await.next_fetch_at,
            "since": laravel::now().timestamp(),
        })
    );

    Ok(())
}

/// Fetch now on a failing feed, while another refresh runs, asks the next tick for a try, so the retry is
/// due at once rather than on the feed's backoff.
#[laravel::test]
async fn a_failing_feed_asked_for_by_fetch_now_is_retried_at_once(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let (now, since, later) = (
        laravel::now().timestamp(),
        laravel::now().timestamp() - 1.hour(),
        laravel::now().timestamp() + 1.hour(),
    );
    let kind = FailureKind::Status(503);
    db::query!(
        "UPDATE feeds SET failure_kind = {kind}, failing_since = {since}, next_fetch_at = {later},
             refresh_requested_at = {now}
         WHERE id = {library.blog.id}"
    )
    .update()
    .await?;

    let (_, status) = first_status(&app, &library.alice).await;

    assert_eq!(
        status,
        json!({
            "state": "failing",
            "error": "the server answered 503",
            "retry_at": now,
            "since": since,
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
        let since = laravel::now().timestamp() - 1.hour();
        db::query!(
            "UPDATE feeds SET last_error = {raw}, failure_kind = {kind}, failing_since = {since}
             WHERE id = {library.blog.id}"
        )
        .update()
        .await?;

        let (page, status) = first_status(&app, &library.alice).await;

        assert_eq!(status["state"], "failing", "{kind:?}");
        assert_eq!(status["error"], shown, "{kind:?}");
        assert!(!page.contains("db.corp"), "{kind:?}: {page}");
        let feed = Feed::find(library.blog.id).await?.unwrap();
        assert_eq!(feed.last_error.as_deref(), Some(raw));
    }

    Ok(())
}

/// A deployment overlapping this one may record a kind this build doesn't know. The feed then reads as
/// failing in general words, and the poller still refreshes it with the rest of its batch.
#[laravel::test]
async fn a_failure_kind_from_a_newer_build_reads_as_failing_in_general_words(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let since = laravel::now().timestamp() - 1.hour();
    for kind in [r#""dns_rebound""#, r#"{"quota": 7}"#] {
        let kind = serde_json::from_str::<Value>(kind).unwrap();
        db::query!(
            "UPDATE feeds SET failure_kind = {kind}, failing_since = {since}, next_fetch_at = {since}
             WHERE id = {library.blog.id}"
        )
        .update()
        .await?;

        let (_, status) = first_status(&app, &library.alice).await;

        assert_eq!(status["state"], "failing");
        assert_eq!(status["error"], "the last refresh failed");
    }
    // A factory feed is due from when the test's transaction began, which can be before the frozen second.
    let later = laravel::now().timestamp() + 1.hour();
    db::query!("UPDATE feeds SET next_fetch_at = {later} WHERE id <> {library.blog.id}")
        .update()
        .await?;
    let _parser = parser();
    let _http = client::fake().with("example.org/feed.xml", rss(&[("a", "A")]));
    assert_eq!(
        feeds::refresh_due_feeds().await?.map(|refreshed| refreshed.len()),
        Some(1)
    );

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

#[laravel::test]
async fn each_stream_page_is_named_by_its_own_handler(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let feed = format!("/app/feeds/{}", library.blog.id);

    for (url, path) in [
        (route!(streams::index)?, "/app"),
        (route!(streams::starred::index)?, "/app/starred"),
        (route!(streams::feeds::show, library.blog.id)?, feed.as_str()),
        (
            route!(streams::folders::show, "Tech / Science")?,
            "/app/folders/Tech%20%2F%20Science",
        ),
    ] {
        assert_eq!(url, format!("http://localhost{path}"));
    }
    app.get(route!(streams::feeds::show, library.blog.id)?)
        .acting_as(&library.alice)
        .await
        .assert_inertia()
        .equals("stream", json!({ "kind": "feed", "feed_id": library.blog.id }));

    Ok(())
}
