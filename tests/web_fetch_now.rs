//! "Fetch now": refreshing one of the account's feeds while the reader waits, queued when no refresh can
//! start, and at most once a minute, said beside the button when it is too soon.

mod support;

use app::actions::feeds::{self, POLLER_LOCK};
use app::actions::subscriptions::{self, FeedUrl};
use app::actions::unread_counts;
use app::models::{FailureKind, Feed, User};
use laravel::db;
use laravel::http::client;
use laravel::task;
use laravel::testing::prelude::*;
use laravel::testing::{TestRequest, TestResponse};
use support::{entries_of, inertia_form, library, parser, reload, rss};

/// "Fetch now", pressed in the feed's settings on its page.
fn fetch_now(app: &Application, user: &User, feed: &Feed) -> TestRequest {
    inertia_form(
        app.post(format!("/app/subscriptions/{}/refresh", feed.id))
            .acting_as(user),
        json!({}),
    )
    .from(&format!("/app/feeds/{}", feed.id))
}

fn assert_too_soon(response: &TestResponse) {
    response
        .assert_redirect_back_with_errors(&["refresh"])
        .assert_invalid_messages(&[(
            "refresh",
            "This feed was checked or asked for in the last minute. Try again in a minute.",
        )]);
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

    fetch_now(&app, &library.alice, &library.blog)
        .await
        .assert_found()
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
    assert_eq!(
        unread_counts::for_feed(library.alice.id, library.blog.id).await?,
        6,
        "the library's 4 unread entries and the 2 new ones"
    );

    Ok(())
}

#[laravel::test]
async fn fetch_now_within_a_minute_of_a_refresh_is_refused(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));
    let blog_fetches = || {
        http.sent()
            .iter()
            .filter(|request| request.url() == library.blog.url)
            .count()
    };
    subscriptions::subscribe(library.bob.id, &FeedUrl::parse(&library.blog.url).unwrap(), None).await?;
    fetch_now(&app, &library.alice, &library.blog)
        .await
        .assert_redirect_back_without_errors();

    for waited in [0, 18, 41] {
        app.travel(waited.seconds());

        assert_too_soon(&fetch_now(&app, &library.bob, &library.blog).await);
    }
    assert_eq!(blog_fetches(), 1);

    app.travel(1.second());
    fetch_now(&app, &library.bob, &library.blog)
        .await
        .assert_redirect_back_without_errors();
    assert_eq!(blog_fetches(), 2);

    app.travel_to(reload(&library.blog).await.next_fetch_at);
    feeds::refresh_due_feeds().await?;
    assert_eq!(blog_fetches(), 3);
    assert_too_soon(&fetch_now(&app, &library.alice, &library.blog).await);
    assert_eq!(blog_fetches(), 3);

    Ok(())
}

#[laravel::test]
async fn fetch_now_waits_a_minute_after_an_attempt_that_failed(app: Application) {
    app.freeze_second();
    let library = library().await;
    let _parser = parser();
    let http = client::fake().with("example.org/feed.xml", client::response().status(503));

    fetch_now(&app, &library.alice, &library.blog)
        .await
        .assert_redirect_back_without_errors();

    assert_eq!(reload(&library.blog).await.failure_kind, Some(FailureKind::Status(503)));
    app.travel(59.seconds());
    assert_too_soon(&fetch_now(&app, &library.alice, &library.blog).await);
    http.assert_sent_count(1);
}

#[laravel::test]
async fn fetch_now_on_a_failing_feed_keeps_its_backoff(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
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
    let failed = reload(&library.blog).await;
    assert_eq!(failed.failure_count, 1);

    for _ in 0..2 {
        app.travel(61.seconds());
        fetch_now(&app, &library.alice, &library.blog)
            .await
            .assert_redirect_back_without_errors();

        let feed = reload(&library.blog).await;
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
        reload(&library.blog).await.failure_count,
        2,
        "the poller's own try counts"
    );

    Ok(())
}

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

    fetch_now(&app, &library.alice, &library.blog)
        .await
        .assert_redirect_back_without_errors();
    http.assert_sent_count(1);

    Ok(())
}

/// The test session takes the poller's lock as another process would. The request's own attempt runs on
/// a connection of its own, so it finds the lock taken rather than waiting for the test's one connection.
#[laravel::test]
async fn fetch_now_while_another_refresh_holds_the_lock_queues_the_feed(app: Application) -> laravel::Result<()> {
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

    fetch_now(&app, &library.alice, &library.blog)
        .await
        .assert_redirect_back_without_errors()
        .assert_nothing_reported();

    http.assert_nothing_sent();
    let feed = reload(&library.blog).await;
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
async fn fetch_now_queues_a_feed_while_another_process_polls_and_a_second_press_waits(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    subscriptions::subscribe(library.bob.id, &FeedUrl::parse(&library.blog.url).unwrap(), None).await?;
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

    fetch_now(&app, &library.alice, &library.blog)
        .await
        .assert_redirect_back_without_errors();

    assert_eq!(
        reload(&library.blog).await.refresh_requested_at,
        Some(laravel::now().timestamp())
    );
    assert_too_soon(&fetch_now(&app, &library.bob, &library.blog).await);
    http.assert_nothing_sent();

    Ok(())
}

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
    let feed = reload(&library.blog).await;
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
    let feed = reload(&library.blog).await;
    assert_eq!((feed.last_fetched_at, feed.failure_kind), (Some(now), None));

    Ok(())
}

#[laravel::test]
async fn two_presses_at_once_refresh_the_feed_once(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    subscriptions::subscribe(library.bob.id, &FeedUrl::parse(&library.blog.url).unwrap(), None).await?;
    let _parser = parser();
    let http = client::fake().with("example.org/feed.xml", rss(&[("a", "A")]));

    let (by_alice, by_bob) = task::join!(
        fetch_now(&app, &library.alice, &library.blog).into_future(),
        fetch_now(&app, &library.bob, &library.blog).into_future()
    );

    let refused = [&by_alice, &by_bob]
        .iter()
        .filter(|press| press.session("errors.default.refresh").is_some())
        .count();
    assert_eq!(refused, 1);
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn fetch_now_is_not_found_for_a_feed_the_account_doesnt_subscribe_to(app: Application) {
    let library = library().await;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));
    let missing = Feed {
        id: library.bob_feed.id + 1_000,
        ..library.bob_feed.clone()
    };

    for feed in [&library.bob_feed, &missing] {
        fetch_now(&app, &library.alice, feed).await.assert_not_found();
    }

    http.assert_nothing_sent();
    assert_eq!(
        reload(&library.bob_feed).await.next_fetch_at,
        library.bob_feed.next_fetch_at
    );
}
