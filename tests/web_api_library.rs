//! The browser's subscriptions and folders: listing, subscribing, renaming, refiling and removing them, for
//! the signed-in account only.

mod support;

use app::actions::feeds::{self, POLLER_LOCK};
use app::actions::subscriptions::{self, FeedUrl};
use app::models::{FailureKind, Feed, Folder, Subscription, User};
use laravel::db;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::task;
use laravel::testing::prelude::*;
use support::{Client, assert_bad_request, assert_json_error, assert_ok_body, library, parser, rss};

/// Every endpoint here, with a body for the ones that write. `{feed}` stands for a feed's id.
const ENDPOINTS: [(&str, &str, Option<&str>); 8] = [
    ("GET", "/web-api/subscriptions", None),
    (
        "POST",
        "/web-api/subscriptions",
        Some(r#"{"url":"https://example.org/new.xml"}"#),
    ),
    ("PATCH", "/web-api/subscriptions/{feed}", Some(r#"{"title":"Renamed"}"#)),
    ("DELETE", "/web-api/subscriptions/{feed}", None),
    ("POST", "/web-api/subscriptions/{feed}/refresh", None),
    ("GET", "/web-api/folders", None),
    ("PATCH", "/web-api/folders/Tech", Some(r#"{"name":"Renamed"}"#)),
    ("DELETE", "/web-api/folders/Tech", None),
];

#[laravel::test]
async fn a_guest_gets_a_json_401_from_every_endpoint(app: Application) {
    for (method, path, body) in ENDPOINTS {
        let path = path.replace("{feed}", "1");
        let response = app
            .request(method.parse().unwrap(), &path)
            .header("content-type", "application/json")
            .body(body.unwrap_or_default())
            .await;

        assert_json_error(&response, 401, &format!("{method} {path}"));
    }
}

#[laravel::test]
async fn a_cross_site_write_without_the_xsrf_token_changes_nothing(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let path = |path: &str| path.replace("{feed}", &library.blog.id.to_string());

    for (method, raw_path, body) in ENDPOINTS.into_iter().filter(|(method, ..)| *method != "GET") {
        let path = path(raw_path);
        let response = app
            .request(method.parse().unwrap(), &path)
            .acting_as(&library.alice)
            .header("sec-fetch-site", "cross-site")
            .header("content-type", "application/json")
            .body(body.unwrap_or_default())
            .await;

        assert_json_error(&response, 403, &format!("{method} {path}"));
    }

    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": library.blog.id, "title": null }),
    )
    .await;
    app.assert_database_has("folders", json!({ "user_id": library.alice.id, "name": "Tech" }))
        .await;
    app.assert_database_missing("feeds", json!({ "url": "https://example.org/new.xml" }))
        .await;

    Ok(())
}

#[laravel::test]
async fn subscriptions_list_the_accounts_own_feeds_with_folders_and_unread_counts(app: Application) {
    let library = library().await;

    app.get("/web-api/subscriptions")
        .acting_as(&library.alice)
        .await
        .assert_ok()
        .assert_json_count_at("subscriptions", 1)
        .assert_json(json!({
            "subscriptions": [{
                "feed_id": library.blog.id,
                "title": "Example Blog",
                "url": "https://example.org/feed.xml",
                "site_url": "https://example.org/",
                "folder": "Tech",
                "unread": 4,
                "status": { "state": "waiting" },
            }]
        }));

    app.get("/web-api/subscriptions")
        .acting_as(&library.bob)
        .await
        .assert_json_count_at("subscriptions", 1)
        .assert_json_path("subscriptions.0.feed_id", library.bob_feed.id)
        .assert_json_path("subscriptions.0.unread", 3)
        .assert_json_path("subscriptions.0.folder", json!(null));
}

/// The poller's claim on a feed reads as a failure in the database, so the browser API says what each
/// state means rather than handing the reader the raw text: a claim says since when it runs until it's
/// older than any refresh runs, and a failing feed says since when it has failed and when it last
/// succeeded.
#[laravel::test]
async fn each_subscription_says_where_its_feeds_polling_stands(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let url = "https://flaky.example.org/feed.xml";
    subscriptions::subscribe(user.id, &FeedUrl::parse(url).unwrap(), None).await?;
    let status =
        async || app.get("/web-api/subscriptions").acting_as(&user).await.json()["subscriptions"][0]["status"].clone();
    let feed = async || Feed::first_where(Feed::url.eq(url)).await.unwrap().unwrap();
    let _parser = parser();
    assert_eq!(status().await, json!({ "state": "waiting" }));

    let crashing = client::fake().with("flaky.example.org/*", |_: &Request| -> String {
        panic!("the process dies while refreshing this feed")
    });
    assert!(task::spawn(feeds::refresh_due_feeds()).await.is_err());
    drop(crashing);
    let crashed_at = laravel::now().timestamp();
    assert_eq!(status().await, json!({ "state": "refreshing", "since": crashed_at }));
    app.travel(3.minutes());
    assert_eq!(
        status().await,
        json!({
            "state": "failing",
            "error": "the last refresh didn't finish",
            "retry_at": feed().await.next_fetch_at,
            "since": crashed_at,
            "fetched_at": null,
        }),
        "a claim older than any refresh runs belongs to a process that stopped"
    );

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
                "since": crashed_at,
                "fetched_at": null,
            }),
            "the refresh that crashed was the first failure, and later ones keep its time"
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
    let _unreachable = client::fake().with("flaky.example.org/*", client::failed_connection());
    feeds::refresh_due_feeds().await?;
    assert_eq!(
        status().await,
        json!({
            "state": "failing",
            "error": "the server couldn't be reached",
            "retry_at": feed().await.next_fetch_at,
            "since": laravel::now().timestamp(),
            "fetched_at": fetched_at,
        })
    );

    Ok(())
}

/// The reader is told a failure by its kind alone, in one fixed sentence each, and the feed keeps the
/// full reason for the operator.
#[laravel::test]
async fn each_kind_of_failure_reaches_the_reader_as_its_fixed_sentence(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let raw = "error sending request for url (http://db.corp/feed): connection refused";
    for (kind, shown) in [
        (FailureKind::InvalidUrl, "the feed URL isn't a valid URL"),
        (FailureKind::NotHttp, "only http and https URLs are fetched"),
        (FailureKind::PrivateHost, "the host isn't a public address"),
        (FailureKind::TooManyRedirects, "more than 5 redirects"),
        (FailureKind::Status(404), "the server answered 404"),
        (FailureKind::TooLarge, "the response is larger than 10 MiB"),
        (FailureKind::TimedOut, "the server took too long to answer"),
        (FailureKind::Unreachable, "the server couldn't be reached"),
        (FailureKind::NotAFeed, "the response isn't a feed"),
        (
            FailureKind::ParseTimedOut,
            "the feed took more than 10 seconds to parse",
        ),
        (FailureKind::ParsedTooLarge, "the parsed feed is larger than 20 MiB"),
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

        let listed = app.get("/web-api/subscriptions").acting_as(&library.alice).await;

        listed.assert_json_path("subscriptions.0.status.state", "failing");
        listed.assert_json_path("subscriptions.0.status.error", shown);
        assert!(!listed.text().contains("db.corp"), "{kind:?}: {}", listed.text());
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
        let kind = serde_json::from_str::<serde_json::Value>(kind).unwrap();
        db::query!(
            "UPDATE feeds SET failure_kind = {kind}, failing_since = {since}, next_fetch_at = {since}
             WHERE id = {library.blog.id}"
        )
        .update()
        .await?;

        let listed = app.get("/web-api/subscriptions").acting_as(&library.alice).await;

        listed.assert_ok();
        listed.assert_json_path("subscriptions.0.status.state", "failing");
        listed.assert_json_path("subscriptions.0.status.error", "the last refresh failed");
    }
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
    let listed = app.get("/web-api/subscriptions").acting_as(&library.alice).await;
    listed.assert_json_path("subscriptions.0.status.error", "the server couldn't be reached");
    assert!(!listed.text().contains("db.corp"), "{}", listed.text());

    Ok(())
}

/// The row "Fetch now" answers with is the feed's item of the subscription list, as the list shows it after.
async fn listed_row(app: &Application, user: &User, feed_id: i64) -> serde_json::Value {
    let listed = app.get("/web-api/subscriptions").acting_as(user).await.json();

    listed["subscriptions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["feed_id"] == feed_id)
        .unwrap()
        .clone()
}

#[laravel::test]
async fn fetch_now_refreshes_the_feed_while_the_reader_waits_and_answers_its_row(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let path = format!("/web-api/subscriptions/{}/refresh", library.blog.id);
    let _parser = parser();
    let http = client::fake().with(
        "example.org/feed.xml",
        rss(&[("new-1", "New one"), ("new-2", "New two")]),
    );

    let refreshed = app.post(&path).acting_as(&library.alice).await;

    refreshed.assert_ok();
    http.assert_sent_count(1);
    let row = refreshed.json();
    assert_eq!(row, listed_row(&app, &library.alice, library.blog.id).await);
    assert_eq!(
        row["status"],
        json!({ "state": "fetched", "at": laravel::now().timestamp() })
    );
    assert_eq!(row["unread"], 6, "the library's 4 unread entries and the 2 new ones");
    let titles: Vec<String> = app
        .get(format!("/web-api/entries?feed={}", library.blog.id))
        .acting_as(&library.alice)
        .await
        .json()["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["title"].as_str().unwrap().to_owned())
        .collect();
    assert!(titles.contains(&"New two".to_owned()), "{titles:?}");

    Ok(())
}

/// Any refresh of a feed in the last minute, by any account or by the poller, holds "Fetch now" off for the
/// rest of the minute.
#[laravel::test]
async fn fetch_now_within_a_minute_of_a_refresh_is_refused_with_when_to_try_again(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let path = format!("/web-api/subscriptions/{}/refresh", library.blog.id);
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));
    let blog_fetches = || {
        http.sent()
            .iter()
            .filter(|request| request.url() == library.blog.url)
            .count()
    };
    subscriptions::subscribe(library.bob.id, &FeedUrl::parse(&library.blog.url).unwrap(), None).await?;
    app.post(&path).acting_as(&library.alice).await.assert_ok();

    for (waited, left, unit) in [(0, 60, "seconds"), (18, 42, "seconds"), (41, 1, "second")] {
        app.travel(waited.seconds());

        app.post(&path)
            .acting_as(&library.bob)
            .await
            .assert_too_many_requests()
            .assert_header("retry-after", &left.to_string())
            .assert_json(json!({
                "message": format!("This feed was checked in the last 60 seconds. Try again in {left} {unit}.")
            }));
    }
    assert_eq!(blog_fetches(), 1);

    app.travel(1.second());
    app.post(&path).acting_as(&library.bob).await.assert_ok();
    assert_eq!(blog_fetches(), 2);

    app.travel_to(Feed::find(library.blog.id).await?.unwrap().next_fetch_at);
    feeds::refresh_due_feeds().await?;
    assert_eq!(blog_fetches(), 3);
    app.post(&path)
        .acting_as(&library.alice)
        .await
        .assert_too_many_requests()
        .assert_header("retry-after", "60");
    assert_eq!(blog_fetches(), 3);

    Ok(())
}

/// A refresh that failed counts as a refresh: the minute runs from its end.
#[laravel::test]
async fn fetch_now_waits_a_minute_after_an_attempt_that_failed(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let path = format!("/web-api/subscriptions/{}/refresh", library.blog.id);
    let _parser = parser();
    let http = client::fake().with("example.org/feed.xml", client::response().status(503));

    let failed = app.post(&path).acting_as(&library.alice).await;

    failed.assert_ok();
    assert_eq!(failed.json()["status"]["state"], "failing");
    app.travel(59.seconds());
    app.post(&path)
        .acting_as(&library.alice)
        .await
        .assert_too_many_requests()
        .assert_header("retry-after", "1");
    http.assert_sent_count(1);

    Ok(())
}

/// A reader's extra try at a failing feed, before the poller's next one, doesn't count as another failure
/// in a row, so pressing "Fetch now" can't push the next try later for every account that reads the feed.
#[laravel::test]
async fn fetch_now_on_a_failing_feed_keeps_its_backoff(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let path = format!("/web-api/subscriptions/{}/refresh", library.blog.id);
    let _parser = parser();
    let http = client::fake().with("example.org/feed.xml", client::response().status(503));
    let now = laravel::now().timestamp();
    db::query!("UPDATE feeds SET next_fetch_at = {now} WHERE id = {library.blog.id}")
        .update()
        .await?;
    feeds::refresh_due_feeds().await?;
    let failed = Feed::find(library.blog.id).await?.unwrap();
    assert_eq!(failed.failure_count, 1);

    for _ in 0..2 {
        app.travel(61.seconds());
        let pressed = app.post(&path).acting_as(&library.alice).await;

        pressed.assert_ok();
        assert_eq!(pressed.json()["status"]["retry_at"], json!(failed.next_fetch_at));
        let feed = Feed::find(library.blog.id).await?.unwrap();
        assert_eq!(
            (feed.failure_count, feed.next_fetch_at),
            (1, failed.next_fetch_at),
            "the step and the poller's next try stay"
        );
    }
    http.assert_sent_count(3);

    app.travel_to(failed.next_fetch_at);
    feeds::refresh_due_feeds().await?;
    assert_eq!(
        Feed::find(library.blog.id).await?.unwrap().failure_count,
        2,
        "the poller's own try counts"
    );

    Ok(())
}

/// Only a refresh starts the minute, so a write to the feed's row that isn't one, such as an operator's
/// title fix, doesn't hold "Fetch now" off.
#[laravel::test]
async fn fetch_now_isnt_held_off_by_a_write_that_isnt_a_refresh(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let (now, earlier) = (laravel::now().timestamp(), laravel::now().timestamp() - 2.hours());
    db::query!(
        "UPDATE feeds SET last_fetched_at = {earlier}, title = 'Fixed', updated_at = {now}
         WHERE id = {library.blog.id}"
    )
    .update()
    .await?;
    let _parser = parser();
    let http = client::fake().with("example.org/feed.xml", rss(&[("a", "A")]));

    app.post(format!("/web-api/subscriptions/{}/refresh", library.blog.id))
        .acting_as(&library.alice)
        .await
        .assert_ok();
    http.assert_sent_count(1);

    Ok(())
}

/// The test session takes the poller's lock as another process would. The request's own attempt runs on
/// a connection of its own, so it finds the lock taken rather than waiting for the test's one connection.
#[laravel::test]
async fn fetch_now_while_another_refresh_holds_the_lock_queues_the_feed_and_answers_202(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let later = laravel::now().timestamp() + 1.hour();
    db::query!("UPDATE feeds SET next_fetch_at = {later} WHERE id = {library.blog.id}")
        .update()
        .await?;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));
    let acquired = db::query!("SELECT pg_try_advisory_xact_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    assert_eq!(acquired, Some(true), "the test session takes the lock first");

    let queued = app
        .post(format!("/web-api/subscriptions/{}/refresh", library.blog.id))
        .acting_as(&library.alice)
        .await;

    queued.assert_status(202);
    queued.assert_nothing_reported();
    http.assert_nothing_sent();
    let row = queued.json();
    assert_eq!(row["status"], json!({ "state": "waiting" }), "never fetched yet");
    assert_eq!(row, listed_row(&app, &library.alice, library.blog.id).await);
    let feed = Feed::find(library.blog.id).await?.unwrap();
    assert_eq!(
        (feed.refresh_requested_at, feed.next_fetch_at),
        (Some(laravel::now().timestamp()), later),
        "the next tick refreshes it, and its own schedule stays"
    );

    Ok(())
}

/// The test session polls, as another process would, so the press is queued for the next tick. The press
/// is admitted before anything runs, so a second press in the same minute waits.
#[laravel::test]
async fn fetch_now_queues_a_fetched_feed_while_another_process_polls_and_a_second_press_waits(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    subscriptions::subscribe(library.bob.id, &FeedUrl::parse(&library.blog.url).unwrap(), None).await?;
    let path = format!("/web-api/subscriptions/{}/refresh", library.blog.id);
    let (earlier, later) = (
        laravel::now().timestamp() - 1.hour(),
        laravel::now().timestamp() + 1.hour(),
    );
    db::query!(
        "UPDATE feeds SET last_fetched_at = {earlier}, last_refresh_at = {earlier}, next_fetch_at = {later}
         WHERE id = {library.blog.id}"
    )
    .update()
    .await?;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));
    let acquired = db::query!("SELECT pg_try_advisory_xact_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    assert_eq!(acquired, Some(true), "the test session takes the lock first");

    let queued = app.post(&path).acting_as(&library.alice).await;

    queued.assert_status(202);
    assert_eq!(queued.json()["status"], json!({ "state": "queued" }));
    assert_eq!(queued.json(), listed_row(&app, &library.alice, library.blog.id).await);
    app.post(&path)
        .acting_as(&library.bob)
        .await
        .assert_too_many_requests()
        .assert_header("retry-after", "60");
    http.assert_nothing_sent();

    Ok(())
}

/// A queued press at a failing feed says the next try is now.
#[laravel::test]
async fn fetch_now_queues_a_failing_feed_for_a_try_now(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let (since, later) = (
        laravel::now().timestamp() - 1.hour(),
        laravel::now().timestamp() + 1.hour(),
    );
    let kind = FailureKind::Status(503);
    db::query!(
        "UPDATE feeds SET failure_count = 3, failure_kind = {kind}, failing_since = {since},
             last_refresh_at = {since}, next_fetch_at = {later}
         WHERE id = {library.blog.id}"
    )
    .update()
    .await?;
    let acquired = db::query!("SELECT pg_try_advisory_xact_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    assert_eq!(acquired, Some(true), "the test session takes the lock first");

    let queued = app
        .post(format!("/web-api/subscriptions/{}/refresh", library.blog.id))
        .acting_as(&library.alice)
        .await;

    queued.assert_status(202);
    let status = &queued.json()["status"];
    assert_eq!(status["state"], "failing");
    assert_eq!(status["retry_at"], json!(laravel::now().timestamp()));

    Ok(())
}

/// The tick runs a refresh a reader asked for before the feed's own schedule, as the reader's extra try:
/// failing again keeps the feed's backoff, and either way the request is answered.
#[laravel::test]
async fn the_tick_runs_a_requested_refresh_without_counting_it_as_another_failure(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let (now, since, later) = (
        laravel::now().timestamp(),
        laravel::now().timestamp() - 1.hour(),
        laravel::now().timestamp() + 30.minutes(),
    );
    let kind = FailureKind::Status(503);
    db::query!(
        "UPDATE feeds SET failure_count = 3, failure_kind = {kind}, failing_since = {since},
             next_fetch_at = {later}, refresh_requested_at = {now}
         WHERE id = {library.blog.id}"
    )
    .update()
    .await?;
    let _parser = parser();
    let failing = client::fake().with("example.org/feed.xml", client::response().status(503));

    feeds::refresh_due_feeds().await?;

    failing.assert_sent_count(1);
    let feed = Feed::find(library.blog.id).await?.unwrap();
    assert_eq!(
        (feed.failure_count, feed.next_fetch_at, feed.refresh_requested_at),
        (3, later, None)
    );
    drop(failing);

    db::query!("UPDATE feeds SET refresh_requested_at = {now} WHERE id = {library.blog.id}")
        .update()
        .await?;
    let _healthy = client::fake().with("example.org/feed.xml", rss(&[("a", "A")]));
    feeds::refresh_due_feeds().await?;
    assert_eq!(
        listed_row(&app, &library.alice, library.blog.id).await["status"],
        json!({ "state": "fetched", "at": now })
    );

    Ok(())
}

/// Two presses at once are admitted one at a time, so one refreshes the feed and the other waits.
#[laravel::test]
async fn two_presses_at_once_refresh_the_feed_once(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    subscriptions::subscribe(library.bob.id, &FeedUrl::parse(&library.blog.url).unwrap(), None).await?;
    let path = format!("/web-api/subscriptions/{}/refresh", library.blog.id);
    let _parser = parser();
    let http = client::fake().with("example.org/feed.xml", rss(&[("a", "A")]));

    let (by_alice, by_bob) = task::join!(
        app.post(&path).acting_as(&library.alice).into_future(),
        app.post(&path).acting_as(&library.bob).into_future()
    );

    let mut statuses = [by_alice.status().as_u16(), by_bob.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 429]);
    http.assert_sent_count(1);

    Ok(())
}

/// An account's requests fetch at most one feed a minute between them, as its quickadds do; a press past
/// that is queued for the tick.
#[laravel::test]
async fn an_account_fetches_at_most_one_feed_a_minute_while_it_presses_fetch_now(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let second = Feed::factory().create().await?;
    create!(Subscription {
        user: &library.alice,
        feed: &second
    })
    .await?;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));
    let press = async |feed_id: i64| {
        app.post(format!("/web-api/subscriptions/{feed_id}/refresh"))
            .acting_as(&library.alice)
            .await
            .status()
            .as_u16()
    };

    assert_eq!(press(library.blog.id).await, 200);
    assert_eq!(press(second.id).await, 202);
    http.assert_sent_count(1);
    assert!(Feed::find(second.id).await?.unwrap().refresh_requested_at.is_some());

    app.travel(1.minutes());
    app.post("/web-api/subscriptions")
        .acting_as(&library.alice)
        .json(json!({ "url": "https://new.example.org/feed.xml" }))
        .await
        .assert_created()
        .assert_json_path("title", "Fixture");
    http.assert_sent_count(2);
    assert_eq!(
        press(library.blog.id).await,
        202,
        "the subscribe used the minute's fetch"
    );

    Ok(())
}

#[laravel::test]
async fn fetch_now_is_not_found_for_a_feed_the_account_doesnt_subscribe_to(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    for feed_id in [library.bob_feed.id, library.bob_feed.id + 1_000] {
        let response = app
            .post(format!("/web-api/subscriptions/{feed_id}/refresh"))
            .acting_as(&library.alice)
            .await;

        assert_json_error(&response, 404, &format!("feed {feed_id}"));
    }
    http.assert_nothing_sent();
    let untouched = Feed::find(library.bob_feed.id).await?.unwrap();
    assert_eq!(untouched.next_fetch_at, library.bob_feed.next_fetch_at);

    Ok(())
}

/// A site's page typed into the feed address box is the browser's ordinary mistake: its own first fetch
/// finding no feed refuses the address and keeps no subscription, so no feed is left failing forever.
#[laravel::test]
async fn subscribing_in_the_browser_to_a_page_that_isnt_a_feed_is_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let _parser = parser();
    let _http = client::fake().with("blog.example.org/*", "<!doctype html><html><body>A blog</body></html>");

    app.post("/web-api/subscriptions")
        .acting_as(&user)
        .json(json!({ "url": "https://blog.example.org/" }))
        .await
        .assert_invalid(&["url"]);

    app.assert_database_count("subscriptions", 0).await;
    let feed = Feed::first_where(Feed::url.eq("https://blog.example.org/"))
        .await?
        .unwrap();
    assert_eq!(feed.failure_kind, Some(FailureKind::NotAFeed));

    Ok(())
}

#[laravel::test]
async fn subscribing_to_a_failing_shared_feed_makes_it_due_at_once(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let later = laravel::now().timestamp() + 1.hour();
    db::query!(
        "UPDATE feeds SET last_error = 'the server answered 503', failure_count = 3, next_fetch_at = {later}
         WHERE id = {library.blog.id}"
    )
    .update()
    .await?;

    app.post("/web-api/subscriptions")
        .acting_as(&library.bob)
        .json(json!({ "url": "https://example.org/feed.xml" }))
        .await
        .assert_created()
        .assert_json_path("feed_id", library.blog.id);

    let feed = Feed::find(library.blog.id).await?.unwrap();
    assert_eq!(feed.next_fetch_at, laravel::now().timestamp());

    Ok(())
}

/// Both APIs parse text into the same types, so a native client and the browser are refused the same
/// input and allowed the same longest one.
#[laravel::test]
async fn the_browser_is_refused_what_the_reader_api_refuses(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let native = Client::new(&app, &library.alice).await;
    let blog = format!("feed/{}", library.blog.id);
    let subscription = format!("/web-api/subscriptions/{}", library.blog.id);
    let browser_patch =
        async |path: &str, body: serde_json::Value| app.patch(path).acting_as(&library.alice).json(body).await;
    let longest = "é".repeat(255);
    let too_long = "é".repeat(256);

    for (encoded, url) in [
        ("http:%2F%2F10.0.0.8%2Ffeed.xml", "http://10.0.0.8/feed.xml"),
        ("https:%2F%2Fexample.org%2F%00.xml", "https://example.org/\u{0}.xml"),
    ] {
        assert_eq!(native.quickadd(encoded).await["numResults"], json!(0), "{url}");
        app.post("/web-api/subscriptions")
            .acting_as(&library.alice)
            .json(json!({ "url": url }))
            .await
            .assert_invalid(&["url"]);
    }
    app.assert_database_count("feeds", 2).await;

    for (encoded, text) in [(too_long.as_str(), too_long.as_str()), ("Te%00ch", "Te\u{0}ch")] {
        let filed = native
            .post(
                "subscription/edit",
                format!("s={blog}&ac=edit&a=user/-/label/{encoded}"),
            )
            .await;
        assert_bad_request(&filed, "filing in the folder");
        browser_patch(&subscription, json!({ "folder": text }))
            .await
            .assert_invalid(&["folder"]);

        let renamed = native
            .post("rename-tag", format!("s=user/-/label/Tech&dest=user/-/label/{encoded}"))
            .await;
        assert_bad_request(&renamed, "renaming the folder");
        browser_patch("/web-api/folders/Tech", json!({ "name": text }))
            .await
            .assert_invalid(&["name"]);

        let titled = native
            .post("subscription/edit", format!("s={blog}&ac=edit&t={encoded}"))
            .await;
        assert_bad_request(&titled, "renaming the subscription");
        browser_patch(&subscription, json!({ "title": text }))
            .await
            .assert_invalid(&["title"]);
    }
    // An empty name is refused too; `folder: null` is how the browser unfiles...
    for dots in [".", "..", "", "   "] {
        let filed = native
            .post("subscription/edit", format!("s={blog}&ac=edit&a=user/-/label/{dots}"))
            .await;
        assert_bad_request(&filed, "filing in a dot-segment or empty folder");
        browser_patch(&subscription, json!({ "folder": dots }))
            .await
            .assert_invalid(&["folder"]);
        app.post("/web-api/subscriptions")
            .acting_as(&library.alice)
            .json(json!({ "url": "https://example.org/other.xml", "folder": dots }))
            .await
            .assert_invalid(&["folder"]);

        let renamed = native
            .post("rename-tag", format!("s=user/-/label/Tech&dest=user/-/label/{dots}"))
            .await;
        assert_bad_request(&renamed, "renaming the folder to a dot segment");
        browser_patch("/web-api/folders/Tech", json!({ "name": dots }))
            .await
            .assert_invalid(&["name"]);
    }
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": library.blog.id, "title": null }),
    )
    .await;
    assert_eq!(native.folders().await, ["user/-/label/Empty", "user/-/label/Tech"]);

    let folder = async || {
        app.get("/web-api/subscriptions").acting_as(&library.alice).await.json()["subscriptions"][0]["folder"].clone()
    };
    browser_patch(&subscription, json!({ "folder": null }))
        .await
        .assert_no_content();
    assert_ok_body(
        &native
            .post(
                "subscription/edit",
                format!("s={blog}&ac=edit&a=user/-/label/%20Tech%20"),
            )
            .await,
    );
    assert_eq!(folder().await, "Tech");
    browser_patch(&subscription, json!({ "folder": null }))
        .await
        .assert_no_content();
    browser_patch(&subscription, json!({ "folder": " Tech " }))
        .await
        .assert_no_content();
    assert_eq!(folder().await, "Tech");
    assert_eq!(native.folders().await, ["user/-/label/Empty", "user/-/label/Tech"]);

    assert_ok_body(
        &native
            .post(
                "subscription/edit",
                format!("s={blog}&ac=edit&a=user/-/label/{longest}&t={longest}"),
            )
            .await,
    );
    browser_patch(&subscription, json!({ "folder": longest, "title": longest }))
        .await
        .assert_no_content();
    app.get("/web-api/subscriptions")
        .acting_as(&library.alice)
        .await
        .assert_json_path("subscriptions.0.folder", longest.as_str())
        .assert_json_path("subscriptions.0.title", longest.as_str());

    Ok(())
}

#[laravel::test]
async fn subscribing_shares_one_feed_per_url_and_files_it_in_a_folder(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let url = "https://news.example.org/feed.xml?format=rss";
    let _parser = parser();
    let http = client::fake().with("news.example.org/*", rss(&[("a", "A")]));

    let alice = app
        .post("/web-api/subscriptions")
        .acting_as(&library.alice)
        .json(json!({ "url": format!("  {url} "), "folder": "News" }))
        .await;
    alice.assert_created().assert_json_path("title", "Fixture");
    let feed = Feed::first_where(Feed::url.eq(url)).await?.unwrap();
    alice.assert_json_path("feed_id", feed.id);
    assert_eq!(
        feed.last_fetched_at,
        Some(laravel::now().timestamp()),
        "the new feed is fetched during the request, as quickadd fetches it"
    );

    app.post("/web-api/subscriptions")
        .acting_as(&library.bob)
        .json(json!({ "url": url }))
        .await
        .assert_created()
        .assert_json_path("feed_id", feed.id)
        .assert_json_path("title", "Fixture");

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

/// Subscribing and filing commit together, so a subscription never exists without the folder it was
/// asked for.
#[laravel::test]
async fn a_subscription_that_cannot_be_filed_is_not_made(app: Application) -> laravel::Result<()> {
    let library = library().await;
    db::query!(
        "CREATE FUNCTION refuse_folders() RETURNS trigger LANGUAGE plpgsql AS
         $$ BEGIN RAISE EXCEPTION 'no new folders'; END $$"
    )
    .statement()
    .await?;
    db::query!("CREATE TRIGGER refuse_folders BEFORE INSERT ON folders FOR EACH ROW EXECUTE FUNCTION refuse_folders()")
        .statement()
        .await?;

    app.post("/web-api/subscriptions")
        .acting_as(&library.alice)
        .json(json!({ "url": "https://example.org/new.xml", "folder": "News" }))
        .await
        .assert_server_error();

    let feed = Feed::first_where(Feed::url.eq("https://example.org/new.xml"))
        .await?
        .unwrap();
    app.assert_database_missing(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": feed.id }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn only_public_web_feed_urls_can_be_subscribed_to(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let too_long = format!("https://example.org/{}", "a".repeat(2_048));

    for url in [
        "",
        "not a url",
        "ftp://example.org/feed.xml",
        "javascript:alert(1)",
        "http://localhost/feed.xml",
        "http://127.0.0.1/feed.xml",
        "http://10.0.0.8/feed.xml",
        "https://router.internal/feed.xml",
        "https://example.org/\u{0}.xml",
        too_long.as_str(),
    ] {
        app.post("/web-api/subscriptions")
            .acting_as(&user)
            .json(json!({ "url": url }))
            .await
            .assert_invalid(&["url"]);
    }
    app.assert_database_count("feeds", 0).await;

    app.post("/web-api/subscriptions")
        .acting_as(&user)
        .json(json!({ "url": "https://example.org/feed.xml", "folder": "a\u{0}b" }))
        .await
        .assert_invalid(&["folder"]);
    app.assert_database_count("feeds", 0).await;

    Ok(())
}

#[laravel::test]
async fn a_subscription_is_renamed_refiled_and_unfiled(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let path = format!("/web-api/subscriptions/{}", library.blog.id);
    let subscription = async || {
        Subscription::first_where(
            Subscription::user_id.eq(library.alice.id) & Subscription::feed_id.eq(library.blog.id),
        )
        .await
        .unwrap()
        .unwrap()
    };

    app.patch(&path)
        .acting_as(&library.alice)
        .json(json!({ "title": "My Blog" }))
        .await
        .assert_no_content();
    let renamed = subscription().await;
    assert_eq!(renamed.title.as_deref(), Some("My Blog"));
    let tech_id = renamed.folder_id;

    app.patch(&path)
        .acting_as(&library.alice)
        .json(json!({ "folder": "Reading" }))
        .await
        .assert_no_content();
    let refiled = subscription().await;
    let reading = Folder::first_where(Folder::user_id.eq(library.alice.id) & Folder::name.eq("Reading"))
        .await?
        .unwrap();
    assert_eq!(refiled.folder_id, Some(reading.id));
    assert_ne!(refiled.folder_id, tech_id);
    assert_eq!(refiled.title.as_deref(), Some("My Blog"));

    app.patch(&path)
        .acting_as(&library.alice)
        .json(json!({ "folder": null }))
        .await
        .assert_no_content();
    assert_eq!(subscription().await.folder_id, None);

    for body in [
        json!({ "title": "" }),
        json!({ "title": "x\u{0}y" }),
        json!({ "folder": "y\u{0}z" }),
    ] {
        let response = app.patch(&path).acting_as(&library.alice).json(&body).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    assert_eq!(subscription().await.title.as_deref(), Some("My Blog"));

    app.patch(&path)
        .acting_as(&library.alice)
        .json(json!({ "title": null }))
        .await
        .assert_no_content();
    assert_eq!(subscription().await.title, None, "back to the publisher's title");
    app.get("/web-api/subscriptions")
        .acting_as(&library.alice)
        .await
        .assert_json_path("subscriptions.0.title", "Example Blog");

    Ok(())
}

#[laravel::test]
async fn another_accounts_subscription_is_not_found(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let bobs = format!("/web-api/subscriptions/{}", library.bob_feed.id);

    for path in [bobs.as_str(), "/web-api/subscriptions/999999999"] {
        for change in [
            json!({ "title": "Mine now", "folder": null }),
            json!({ "folder": "Stolen" }),
        ] {
            let changed = app.patch(path).acting_as(&library.alice).json(change).await;
            assert_json_error(&changed, 404, &format!("PATCH {path}"));
        }

        let removed = app.delete(path).acting_as(&library.alice).await;
        assert_json_error(&removed, 404, &format!("DELETE {path}"));
    }
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.bob.id, "feed_id": library.bob_feed.id, "title": null }),
    )
    .await;
    app.assert_database_missing("folders", json!({ "name": "Stolen" }))
        .await;

    Ok(())
}

#[laravel::test]
async fn unsubscribing_removes_only_this_accounts_subscription(app: Application) -> laravel::Result<()> {
    let library = library().await;
    create!(Subscription {
        user: &library.bob,
        feed: &library.blog
    })
    .await?;
    let path = format!("/web-api/subscriptions/{}", library.blog.id);

    app.delete(&path).acting_as(&library.alice).await.assert_no_content();

    app.assert_database_missing(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": library.blog.id }),
    )
    .await;
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.bob.id, "feed_id": library.blog.id }),
    )
    .await;
    let again = app.delete(&path).acting_as(&library.alice).await;
    assert_json_error(&again, 404, "unsubscribing twice");

    Ok(())
}

#[laravel::test]
async fn folders_list_every_folder_with_its_unread_count(app: Application) {
    let library = library().await;

    app.get("/web-api/folders")
        .acting_as(&library.alice)
        .await
        .assert_ok()
        .assert_exact_json(json!({
            "folders": [{ "name": "Empty", "unread": 0 }, { "name": "Tech", "unread": 4 }]
        }));

    app.get("/web-api/folders")
        .acting_as(&library.bob)
        .await
        .assert_exact_json(json!({ "folders": [] }));
}

#[laravel::test]
async fn a_folder_is_renamed_by_name_even_with_a_slash_or_space(app: Application) -> laravel::Result<()> {
    let library = library().await;

    app.patch("/web-api/folders/Tech")
        .acting_as(&library.alice)
        .json(json!({ "name": "Tech / Science" }))
        .await
        .assert_no_content();
    app.assert_database_has(
        "folders",
        json!({ "user_id": library.alice.id, "name": "Tech / Science" }),
    )
    .await;

    app.patch("/web-api/folders/Tech%20%2F%20Science")
        .acting_as(&library.alice)
        .json(json!({ "name": "Science" }))
        .await
        .assert_no_content();

    app.get("/web-api/subscriptions")
        .acting_as(&library.alice)
        .await
        .assert_json_path("subscriptions.0.folder", "Science");

    Ok(())
}

#[laravel::test]
async fn renaming_onto_another_folder_is_invalid_and_a_missing_folder_is_not_found(app: Application) {
    let library = library().await;
    create!(Folder {
        user: &library.bob,
        name: "Bob's"
    })
    .await
    .unwrap();

    app.patch("/web-api/folders/Tech")
        .acting_as(&library.alice)
        .json(json!({ "name": "Empty" }))
        .await
        .assert_invalid(&["name"]);

    for path in [
        "/web-api/folders/Bob's",
        "/web-api/folders/Nope",
        "/web-api/folders/a%00b",
    ] {
        let renamed = app
            .patch(path)
            .acting_as(&library.alice)
            .json(json!({ "name": "Mine" }))
            .await;
        assert_json_error(&renamed, 404, &format!("PATCH {path}"));

        let deleted = app.delete(path).acting_as(&library.alice).await;
        assert_json_error(&deleted, 404, &format!("DELETE {path}"));
    }

    app.assert_database_has("folders", json!({ "user_id": library.alice.id, "name": "Tech" }))
        .await;
    app.assert_database_has("folders", json!({ "user_id": library.bob.id, "name": "Bob's" }))
        .await;
}

#[laravel::test]
async fn deleting_a_folder_unfiles_its_subscriptions(app: Application) {
    let library = library().await;

    app.delete("/web-api/folders/Tech")
        .acting_as(&library.alice)
        .await
        .assert_no_content();

    app.assert_database_missing("folders", json!({ "user_id": library.alice.id, "name": "Tech" }))
        .await;
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": library.blog.id, "folder_id": null }),
    )
    .await;
}
