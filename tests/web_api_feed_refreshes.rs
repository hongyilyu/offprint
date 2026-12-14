//! Where each of the browser's feeds stands in its polling, and "Fetch now": refreshing one of the
//! account's feeds while the reader waits, queued when no refresh can start, and at most once a minute.

mod support;

use app::actions::feeds::{self, InRequest, POLLER_LOCK, PollerLock};
use app::actions::subscriptions::{self, FeedUrl};
use app::models::{FailureKind, Feed, Subscription, User};
use laravel::db;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::task;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use support::{assert_json_error, library, parser, rss};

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
                "message": format!("This feed was checked or asked for in the last 60 seconds. Try again in {left} {unit}.")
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
    let (now, later) = (laravel::now().timestamp(), laravel::now().timestamp() + 1.hour());
    db::query!("UPDATE feeds SET next_fetch_at = {now} WHERE id = {library.blog.id}")
        .update()
        .await?;
    // A factory feed is due from when the test's transaction began, which can be before the frozen second.
    db::query!("UPDATE feeds SET next_fetch_at = {later} WHERE id <> {library.blog.id}")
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

/// A database that ran the migration adding failure kinds before it also added refresh times gets them
/// from a later migration, which counts the last fetch or failed attempt from before the upgrade as the
/// feed's last refresh, so an upgrade doesn't open the minute early.
#[laravel::test]
async fn fetch_now_after_an_upgrade_waits_a_minute_from_the_last_refresh_before_it(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let (fetched_at, failed_at, earlier) = (
        laravel::now().timestamp() - 10.seconds(),
        laravel::now().timestamp() - 20.seconds(),
        laravel::now().timestamp() - 2.hours(),
    );
    db::query!(
        "UPDATE feeds SET last_fetched_at = {fetched_at}, updated_at = {fetched_at} WHERE id = {library.blog.id}"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE feeds SET last_fetched_at = {earlier}, failure_count = 2, updated_at = {failed_at}
         WHERE id = {library.bob_feed.id}"
    )
    .update()
    .await?;
    db::query!(
        "ALTER TABLE feeds DROP CONSTRAINT feeds_failing_since_with_kind,
             DROP COLUMN last_refresh_at, DROP COLUMN refresh_requested_at"
    )
    .statement()
    .await?;
    db::query!("DELETE FROM migrations WHERE migration = '2026_12_13_100600_add_refresh_times_to_feeds_table'")
        .delete()
        .await?;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    app.command("migrate").await.assert_successful();

    for (user, feed, left) in [
        (&library.alice, &library.blog, "50"),
        (&library.bob, &library.bob_feed, "40"),
    ] {
        app.post(format!("/web-api/subscriptions/{}/refresh", feed.id))
            .acting_as(user)
            .await
            .assert_too_many_requests()
            .assert_header("retry-after", left);
    }
    http.assert_nothing_sent();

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

/// A feed whose refresh claimed it at `claimed_at`, after it was fetched once, and hasn't said how it went.
async fn claim(feed_id: i64, claimed_at: Timestamp) -> laravel::Result<()> {
    let (kind, fetched_at, next) = (
        FailureKind::Unfinished,
        claimed_at - 1.hour(),
        claimed_at + 10.minutes(),
    );
    db::query!(
        "UPDATE feeds SET failure_count = 1, failure_kind = {kind}, failing_since = {claimed_at},
             last_refresh_at = {claimed_at}, last_fetched_at = {fetched_at}, next_fetch_at = {next}
         WHERE id = {feed_id}"
    )
    .update()
    .await?;

    Ok(())
}

/// A press that can't start a refresh, at a feed whose last refresh stopped with its process, is queued and
/// says the last refresh didn't finish, never that one is running: whether another refresh holds the
/// poller's lock or the account fetched during a request in the last minute.
#[laravel::test]
async fn fetch_now_queued_at_an_interrupted_refresh_says_it_didnt_finish(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let fresh = Feed::factory().create().await?;
    create!(Subscription {
        user: &library.alice,
        feed: &fresh
    })
    .await?;
    let claimed_at = laravel::now().timestamp() - 3.minutes();
    claim(library.blog.id, claimed_at).await?;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));
    let press = async |feed_id: i64| {
        app.post(format!("/web-api/subscriptions/{feed_id}/refresh"))
            .acting_as(&library.alice)
            .await
    };
    let interrupted = json!({
        "state": "failing",
        "error": "the last refresh didn't finish",
        "retry_at": laravel::now().timestamp(),
        "since": claimed_at,
        "fetched_at": claimed_at - 1.hour(),
    });

    press(fresh.id).await.assert_ok();
    let over_budget = press(library.blog.id).await;

    over_budget.assert_status(202);
    assert_eq!(over_budget.json()["status"], interrupted);
    http.assert_sent_count(1);

    claim(library.blog.id, claimed_at).await?;
    db::query!("UPDATE feeds SET refresh_requested_at = NULL WHERE id = {library.blog.id}")
        .update()
        .await?;
    app.travel(1.minutes());
    let acquired = db::query!("SELECT pg_try_advisory_xact_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    assert_eq!(acquired, Some(true), "the test session takes the lock first");
    let lock_held = press(library.blog.id).await;

    lock_held.assert_status(202);
    let status = lock_held.json()["status"].clone();
    assert_eq!(status["state"], "failing");
    assert_eq!(status["error"], "the last refresh didn't finish");
    assert_eq!(status["since"], json!(claimed_at));
    assert_eq!(status["retry_at"], json!(laravel::now().timestamp()));
    http.assert_sent_count(1);

    Ok(())
}

/// A press while a refresh of the feed runs, started more than a minute ago, leaves the running refresh's
/// start as the time it says the refresh runs since.
#[laravel::test]
async fn fetch_now_during_a_running_refresh_keeps_its_start(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let claimed_at = laravel::now().timestamp() - 70.seconds();
    claim(library.blog.id, claimed_at).await?;
    let acquired = db::query!("SELECT pg_try_advisory_xact_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    assert_eq!(acquired, Some(true), "the running refresh's process holds the lock");

    let pressed = app
        .post(format!("/web-api/subscriptions/{}/refresh", library.blog.id))
        .acting_as(&library.alice)
        .await;

    pressed.assert_status(202);
    assert_eq!(
        pressed.json()["status"],
        json!({ "state": "refreshing", "since": claimed_at })
    );
    let feed = Feed::find(library.blog.id).await?.unwrap();
    assert_eq!(feed.last_refresh_at, Some(claimed_at));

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
    // A factory feed is due from when the test's transaction began, which can be before the frozen second.
    db::query!("UPDATE feeds SET next_fetch_at = {later} WHERE id <> {library.blog.id}")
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

/// A press at a feed fetched an hour ago, admitted as "Fetch now" admits one, whose refresh a tick runs
/// before the press's request asks for it. Answers how the request's own try went, which it finds before
/// it takes the lock.
async fn press_after_a_tick_ran_it(url: &str) -> laravel::Result<InRequest> {
    let user = User::factory().create().await?;
    let (earlier, now, later) = (
        laravel::now().timestamp() - 1.hour(),
        laravel::now().timestamp(),
        laravel::now().timestamp() + 1.hour(),
    );
    let feed = create!(Feed::factory() {
        url: url,
        last_fetched_at: earlier,
        last_refresh_at: earlier,
        next_fetch_at: later,
    })
    .await?;
    create!(Subscription {
        user: &user,
        feed: &feed
    })
    .await?;
    db::query!("UPDATE feeds SET refresh_requested_at = {now} WHERE id = {feed.id}")
        .update()
        .await?;

    feeds::refresh_due_feeds().await?;
    feeds::refresh_in_request(user.id, feed.id).await
}

/// The tick runs the press because it was asked for, and its refresh answers the press, which sends
/// nothing more.
#[laravel::test]
async fn a_press_a_tick_ran_first_answers_with_the_ticks_fetch(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    let answered = press_after_a_tick_ran_it("https://news.example.org/feed.xml").await?;

    assert_eq!(answered, InRequest::Fetched);
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn a_press_a_tick_ran_first_answers_with_the_ticks_failure(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let _parser = parser();
    let http = client::fake().with("*", client::response().status(503));

    let answered = press_after_a_tick_ran_it("https://news.example.org/feed.xml").await?;

    assert_eq!(answered, InRequest::Failed(FailureKind::Status(503)));
    http.assert_sent_count(1);

    Ok(())
}

/// Under the poller's lock no refresh runs or starts, so a request looks at its feed again there: a refresh
/// that ran after the request's first look, such as a tick's, answered it, and it sends nothing and
/// spends nothing. A feed no refresh has answered is refreshed.
#[laravel::test]
async fn under_the_lock_a_request_refreshes_only_a_feed_no_refresh_has_answered(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let (now, later) = (laravel::now().timestamp(), laravel::now().timestamp() + 1.hour());
    let answered = create!(Feed::factory() {
        last_fetched_at: now,
        last_refresh_at: now,
        next_fetch_at: later,
    })
    .await?;
    let new = Feed::factory().create().await?;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));
    let lock = PollerLock::take().await?.expect("no refresh runs yet");

    let after_a_tick = feeds::refresh_unanswered(&lock, user.id, answered.id).await;
    let first_fetch = feeds::refresh_unanswered(&lock, user.id, new.id).await;
    lock.release().await?;

    assert_eq!(after_a_tick?, InRequest::Fetched);
    assert_eq!(first_fetch?, InRequest::Fetched);
    let sent: Vec<String> = http.sent().iter().map(|request| request.url().to_owned()).collect();
    assert_eq!(sent, [new.url]);

    Ok(())
}

/// A tick can claim a pressed feed between the press's admission and its request's look at the row. The
/// claim clears the press and moves the feed's next try, but says nothing yet of how the refresh goes, so
/// the request meets the tick's lock and is queued, answering 202, rather than answered with the claim.
/// The test session holds the lock as the tick's process would.
#[laravel::test]
async fn a_press_a_running_tick_claimed_first_meets_the_ticks_lock(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let (earlier, now, later) = (
        laravel::now().timestamp() - 1.hour(),
        laravel::now().timestamp(),
        laravel::now().timestamp() + 1.hour(),
    );
    let feed = create!(Feed::factory() {
        last_fetched_at: earlier,
        last_refresh_at: earlier,
        next_fetch_at: later,
        refresh_requested_at: now,
    })
    .await?;
    create!(Subscription {
        user: &user,
        feed: &feed
    })
    .await?;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));
    let (kind, retry) = (FailureKind::Unfinished, now + 10.minutes());
    db::query!(
        "UPDATE feeds SET failure_count = 1, failure_kind = {kind}, failing_since = {now}, last_refresh_at = {now},
             refresh_requested_at = NULL, next_fetch_at = {retry}
         WHERE id = {feed.id}"
    )
    .update()
    .await?;
    let held = db::query!("SELECT pg_try_advisory_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    assert_eq!(held, Some(true), "the tick's process holds the lock");

    let answered = feeds::refresh_in_request(user.id, feed.id).await;
    db::query!("SELECT pg_advisory_unlock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;

    assert_eq!(answered?, InRequest::LockHeld);
    http.assert_nothing_sent();

    Ok(())
}

/// A request that the feed's row or the account's budget already answers doesn't take the poller's lock, so
/// a burst of them can't keep a tick from taking it. The test session holds the lock as another process
/// would, in a session lock it can let go of before the test ends.
#[laravel::test]
async fn a_request_the_row_or_the_budget_answers_leaves_the_lock_alone(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let (just_now, later) = (
        laravel::now().timestamp() - 10.seconds(),
        laravel::now().timestamp() + 1.hour(),
    );
    let fetched = create!(Feed::factory() {
        last_fetched_at: just_now,
        last_refresh_at: just_now,
        next_fetch_at: later,
    })
    .await?;
    let (first, second) = (Feed::factory().create().await?, Feed::factory().create().await?);
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    let hold = async || {
        let held = db::query!("SELECT pg_try_advisory_lock({POLLER_LOCK})")
            .scalar::<bool>()
            .await
            .unwrap();
        assert_eq!(held, Some(true), "the test session takes the lock");
    };
    let release = async || {
        db::query!("SELECT pg_advisory_unlock({POLLER_LOCK})")
            .scalar::<bool>()
            .await
            .unwrap();
    };

    hold().await;
    let answered = feeds::refresh_in_request(user.id, fetched.id).await;
    release().await;
    assert_eq!(
        answered?,
        InRequest::Fetched,
        "a feed fetched 10 seconds ago, neither due nor asked for"
    );
    assert_eq!(feeds::refresh_in_request(user.id, first.id).await?, InRequest::Fetched);
    hold().await;
    let over_budget = feeds::refresh_in_request(user.id, second.id).await;
    release().await;
    assert_eq!(
        over_budget?,
        InRequest::OverBudget,
        "the account fetched during a request this minute"
    );

    http.assert_sent_count(1);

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
