mod support;

use std::sync::{Mutex, mpsc};
use std::time::Duration;

use app::actions::feeds::child;
use app::actions::feeds::icons::image::normalize;
use app::actions::feeds::icons::{Rule, discover};
use app::models::{FailureKind, Feed, Subscription, User};
use laravel::db;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::process::{self, Invocation, ProcessFake};
use laravel::task;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use support::{bmp_ico, icon_reader, icon_reader_answer, opaque, png, reload};

/// A feed of `site` declaring `declared`, fetched at `fetched_at`, whose icon has been due for an hour.
async fn feed_of(site: &str, declared: Option<&str>, fetched_at: Option<Timestamp>) -> Feed {
    create!(Feed::factory() {
        url: format!("https://{site}/feed.xml"),
        site_url: format!("https://{site}/"),
        declared_icon: declared,
        last_fetched_at: fetched_at,
        icon_due_at: laravel::now().timestamp() - 1.hour(),
    })
    .await
    .unwrap()
}

async fn subscribe(feed: &Feed) {
    let user = User::factory().create().await.unwrap();
    create!(Subscription {
        user: &user,
        feed: feed
    })
    .await
    .unwrap();
}

/// A subscribed feed of `site`, fetched an hour ago, whose icon is due.
async fn icon_due_feed(site: &str, declared: Option<&str>) -> Feed {
    let feed = feed_of(site, declared, Some(laravel::now().timestamp() - 1.hour())).await;
    subscribe(&feed).await;

    feed
}

async fn with_icon_due_at(feed: &Feed, at: Timestamp) -> Feed {
    db::query!("UPDATE feeds SET icon_due_at = {at} WHERE id = {feed.id}")
        .update()
        .await
        .unwrap();

    reload(feed).await
}

async fn stored_icon(feed: &Feed) -> Option<Vec<u8>> {
    db::query!("SELECT png FROM feed_icons WHERE feed_id = {feed.id}")
        .scalar::<Vec<u8>>()
        .await
        .unwrap()
}

fn reencoded(image: &[u8]) -> Vec<u8> {
    normalize(image).unwrap().png
}

fn image(body: &[u8]) -> client::FakeResponse {
    client::response().body(body.to_vec())
}

fn not_found() -> client::FakeResponse {
    client::response().status(404).body("not found")
}

const HELD_IMAGE: &[u8] = b"another check's image";

/// Fake the icon reader, with another check's run of it holding its one slot from a thread of its own
/// until the returned function is called. Only that run waits: any other request is answered at once.
fn held_icon_reader(app: &Application) -> (ProcessFake, impl FnOnce()) {
    let (held, holding) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let reader = process::fake().with("* feeds:icon", move |child: &Invocation| {
        if !child.input().unwrap_or_default().ends_with(HELD_IMAGE) {
            return icon_reader_answer(child);
        }
        held.send(()).unwrap();
        let _ = released.lock().unwrap().recv();
        process::result().exit_code(1)
    });
    let other = app.clone();
    let holder = std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(other.scope(async || child::icon(HELD_IMAGE).await))
    });
    holding
        .recv_timeout(Duration::from_secs(10))
        .expect("nothing held the icon reader's slot");

    (reader, move || {
        release.send(()).unwrap();
        assert!(holder.join().unwrap().is_err());
    })
}

#[laravel::test]
async fn a_declared_icon_of_64_px_or_more_is_stored_and_nothing_else_is_fetched(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let exact = icon_due_feed("exact.example.org", Some("https://exact.example.org/icon.png")).await;
    let larger = icon_due_feed("larger.example.org", Some("https://larger.example.org/icon.png")).await;
    let (icon, large) = (png(&opaque(64, 64)), png(&opaque(128, 128)));
    let _reader = icon_reader();
    let http = client::fake()
        .with("exact.example.org/icon.png", image(&icon))
        .with("larger.example.org/icon.png", image(&large))
        .with("*", image(&bmp_ico(&opaque(80, 80))));

    app.tick("refresh-due-icons").await?;

    http.assert_sent_count(2);
    assert_eq!(stored_icon(&exact).await, Some(reencoded(&icon)));
    assert_eq!(stored_icon(&larger).await, Some(reencoded(&large)));
    assert_eq!(
        reload(&exact).await.icon_due_at,
        laravel::now().timestamp() + (30 * 24).hours(),
        "a feed with an icon is checked again in 30 days"
    );

    Ok(())
}

#[laravel::test]
async fn a_declared_32_px_icon_loses_to_a_64_px_favicon(app: Application) -> laravel::Result<()> {
    let feed = icon_due_feed("blog.example.org", Some("https://cdn.example.org/icon.png")).await;
    let favicon = bmp_ico(&opaque(64, 64));
    let _reader = icon_reader();
    let _http = client::fake()
        .with("cdn.example.org/icon.png", image(&png(&opaque(32, 32))))
        .with("blog.example.org/favicon.ico", image(&favicon))
        .prevent_stray_requests();

    app.tick("refresh-due-icons").await?;

    assert_eq!(stored_icon(&feed).await, Some(reencoded(&favicon)));

    Ok(())
}

#[laravel::test]
async fn a_32_px_icon_is_kept_when_no_later_rule_gives_one(app: Application) -> laravel::Result<()> {
    let feed = icon_due_feed("blog.example.org", Some("https://cdn.example.org/icon.png")).await;
    let small = png(&opaque(32, 32));
    let _reader = icon_reader();
    let http = client::fake()
        .with("cdn.example.org/icon.png", image(&small))
        .with("blog.example.org/favicon.ico", not_found())
        .prevent_stray_requests();

    app.tick("refresh-due-icons").await?;

    http.assert_sent_count(2);
    assert_eq!(stored_icon(&feed).await, Some(reencoded(&small)));

    Ok(())
}

#[laravel::test]
async fn a_feed_whose_candidates_are_all_missing_or_html_stores_nothing_and_is_due_in_48_hours(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let feed = icon_due_feed("blog.example.org", Some("https://cdn.example.org/icon.png")).await;
    let _reader = icon_reader();
    let http = client::fake()
        .with("cdn.example.org/icon.png", not_found())
        .with(
            "blog.example.org/favicon.ico",
            client::response()
                .header("content-type", "image/x-icon")
                .body("<!doctype html><title>Home</title>"),
        )
        .prevent_stray_requests();

    app.tick("refresh-due-icons").await?;

    http.assert_sent_count(2);
    app.assert_database_empty("feed_icons").await;
    assert_eq!(reload(&feed).await.icon_due_at, laravel::now().timestamp() + 48.hours());

    Ok(())
}

#[laravel::test]
async fn a_failed_later_check_keeps_the_earlier_icon(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let feed = icon_due_feed("blog.example.org", Some("https://cdn.example.org/icon.png")).await;
    let icon = png(&opaque(64, 64));
    let _reader = icon_reader();
    let _http = client::fake()
        .with(
            "cdn.example.org/icon.png",
            client::sequence().push(image(&icon)).push(not_found()),
        )
        .with("blog.example.org/favicon.ico", not_found())
        .prevent_stray_requests();

    app.tick("refresh-due-icons").await?;
    app.travel(31.days());
    app.tick("refresh-due-icons").await?;

    assert_eq!(stored_icon(&feed).await, Some(reencoded(&icon)));
    assert_eq!(
        reload(&feed).await.icon_due_at,
        laravel::now().timestamp() + (30 * 24).hours()
    );

    Ok(())
}

#[laravel::test]
async fn of_two_icons_under_64_px_on_the_short_side_the_larger_is_stored_and_a_tie_keeps_the_earlier(
    app: Application,
) -> laravel::Result<()> {
    let larger = icon_due_feed("larger.example.org", Some("https://larger.example.org/icon.png")).await;
    let tied = icon_due_feed("tied.example.org", Some("https://tied.example.org/icon.png")).await;
    let (small, wide) = (png(&opaque(32, 32)), png(&opaque(40, 32)));
    let (long, bigger) = (png(&opaque(48, 64)), bmp_ico(&opaque(56, 56)));
    let _reader = icon_reader();
    let _http = client::fake()
        .with("larger.example.org/icon.png", image(&long))
        .with("larger.example.org/favicon.ico", image(&bigger))
        .with("tied.example.org/icon.png", image(&small))
        .with("tied.example.org/favicon.ico", image(&wide))
        .prevent_stray_requests();

    app.tick("refresh-due-icons").await?;

    assert_eq!(stored_icon(&larger).await, Some(reencoded(&bigger)));
    assert_eq!(
        stored_icon(&tied).await,
        Some(reencoded(&small)),
        "a tie keeps the earlier icon"
    );

    Ok(())
}

#[laravel::test]
async fn the_favicon_is_asked_at_the_origin_of_the_site_or_else_of_the_feed(app: Application) -> laravel::Result<()> {
    let an_hour_ago = laravel::now().timestamp() - 1.hour();
    for (feed_url, site) in [
        (
            "https://feeds.example.net/blog.xml",
            Some("https://www.example.org/blog/"),
        ),
        ("https://news.example.net/feed.xml", None),
    ] {
        let feed = create!(Feed::factory() {
            url: feed_url,
            site_url: site,
            last_fetched_at: an_hour_ago,
            icon_due_at: an_hour_ago,
        })
        .await?;
        subscribe(&feed).await;
    }
    let _reader = icon_reader();
    let http = client::fake().with("*", not_found());

    app.tick("refresh-due-icons").await?;

    http.assert_sent(|request| request.url() == "https://www.example.org/favicon.ico");
    http.assert_sent(|request| request.url() == "https://news.example.net/favicon.ico");
    http.assert_sent_count(2);

    Ok(())
}

#[laravel::test]
async fn a_candidate_redirecting_to_a_private_address_is_refused_and_the_next_is_used(
    app: Application,
) -> laravel::Result<()> {
    let feed = icon_due_feed("blog.example.org", Some("https://cdn.example.org/icon.png")).await;
    let favicon = bmp_ico(&opaque(64, 64));
    let _reader = icon_reader();
    let http = client::fake()
        .with(
            "cdn.example.org/*",
            client::response()
                .status(302)
                .header("location", "http://127.0.0.1/icon.png"),
        )
        .with("127.0.0.1/*", image(&png(&opaque(128, 128))))
        .with("blog.example.org/favicon.ico", image(&favicon))
        .prevent_stray_requests();

    app.tick("refresh-due-icons").await?;

    http.assert_sent(|request| request.url() == "https://cdn.example.org/icon.png");
    http.assert_not_sent(|request| request.url().contains("127.0.0.1"));
    assert_eq!(stored_icon(&feed).await, Some(reencoded(&favicon)));

    Ok(())
}

#[laravel::test]
async fn a_declared_icon_at_the_favicon_url_is_fetched_once(app: Application) -> laravel::Result<()> {
    icon_due_feed("blog.example.org", Some("https://blog.example.org/favicon.ico")).await;
    let _reader = icon_reader();
    let http = client::fake()
        .with("blog.example.org/favicon.ico", not_found())
        .prevent_stray_requests();

    app.tick("refresh-due-icons").await?;

    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn feeds_not_due_never_fetched_or_with_no_subscriber_are_skipped(app: Application) -> laravel::Result<()> {
    let not_due = icon_due_feed("later.example.org", Some("https://later.example.org/icon.png")).await;
    let not_due = with_icon_due_at(&not_due, laravel::now().timestamp() + 1.hour()).await;
    let never_fetched = feed_of("new.example.org", Some("https://new.example.org/icon.png"), None).await;
    subscribe(&never_fetched).await;
    let unsubscribed = feed_of(
        "old.example.org",
        Some("https://old.example.org/icon.png"),
        Some(laravel::now().timestamp() - 1.hour()),
    )
    .await;
    let _reader = icon_reader();
    let http = client::fake().with("*", not_found());

    app.tick("refresh-due-icons").await?;

    http.assert_sent_count(0);
    for feed in [&not_due, &never_fetched, &unsubscribed] {
        assert_eq!(reload(feed).await.icon_due_at, feed.icon_due_at);
    }

    Ok(())
}

#[laravel::test]
async fn one_tick_checks_the_ten_feeds_due_longest(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let now = laravel::now().timestamp();
    let mut feeds = Vec::new();
    for minutes in 1..=12 {
        let feed = icon_due_feed(&format!("site-{minutes}.example.org"), None).await;
        feeds.push((minutes, with_icon_due_at(&feed, now - minutes.minutes()).await));
    }
    let _reader = icon_reader();
    let http = client::fake().with("*", not_found());

    app.tick("refresh-due-icons").await?;

    http.assert_sent_count(10);
    for (minutes, feed) in &feeds {
        let claimed = *minutes > 2;
        let expected = if claimed { now + 48.hours() } else { feed.icon_due_at };
        assert_eq!(
            reload(feed).await.icon_due_at,
            expected,
            "the feed due {minutes} minutes ago, claimed: {claimed}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn an_icon_reader_that_fails_for_one_feed_doesnt_stop_the_batch(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let failing = icon_due_feed("crash.example.org", Some("https://crash.example.org/icon.png")).await;
    let working = icon_due_feed("blog.example.org", Some("https://blog.example.org/icon.png")).await;
    let icon = png(&opaque(64, 64));
    let _reader = process::fake().with("* feeds:icon", |child: &Invocation| {
        let input = child.input().unwrap_or_default();
        if input.ends_with(b"crash") {
            return process::result()
                .error_output("memory allocation of 136 bytes failed\n")
                .exit_code(134);
        }
        process::result().output(child::icon_answer(input).unwrap())
    });
    let _http = client::fake()
        .with("crash.example.org/*", "crash")
        .with("blog.example.org/icon.png", image(&icon))
        .prevent_stray_requests();

    app.tick("refresh-due-icons").await?;

    assert_eq!(stored_icon(&failing).await, None);
    assert_eq!(
        reload(&failing).await.icon_due_at,
        laravel::now().timestamp() + 48.hours()
    );
    assert_eq!(stored_icon(&working).await, Some(reencoded(&icon)));

    Ok(())
}

#[laravel::test]
async fn an_icon_check_leaves_the_feeds_polling_state_alone(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let feed = icon_due_feed("blog.example.org", Some("https://blog.example.org/icon.png")).await;
    let (kind, reason) = (FailureKind::Status(500), "the server answered 500");
    let next_fetch_at = laravel::now().timestamp() + 20.minutes();
    db::query!(
        "UPDATE feeds SET failure_count = 3, failure_kind = {kind}, last_error = {reason},
             next_fetch_at = {next_fetch_at}
         WHERE id = {feed.id}"
    )
    .update()
    .await?;
    let _reader = icon_reader();
    let _http = client::fake()
        .with("blog.example.org/icon.png", image(&png(&opaque(64, 64))))
        .prevent_stray_requests();

    app.tick("refresh-due-icons").await?;

    let checked = reload(&feed).await;
    assert!(stored_icon(&feed).await.is_some());
    assert_eq!(
        (
            checked.failure_count,
            checked.failure_kind,
            checked.last_error.as_deref(),
            checked.next_fetch_at,
            checked.last_fetched_at,
        ),
        (3, Some(kind), Some(reason), next_fetch_at, feed.last_fetched_at)
    );

    Ok(())
}

#[laravel::test]
async fn a_rule_left_out_of_the_list_is_never_tried(_app: Application) -> laravel::Result<()> {
    let feed = icon_due_feed("blog.example.org", Some("https://cdn.example.org/icon.png")).await;
    let favicon = bmp_ico(&opaque(64, 64));
    let _reader = icon_reader();
    let http = client::fake()
        .with("cdn.example.org/icon.png", image(&png(&opaque(128, 128))))
        .with("blog.example.org/favicon.ico", image(&favicon))
        .prevent_stray_requests();

    let found = discover(&feed, &[Rule::Favicon]).await;
    let nothing = discover(&feed, &[]).await;

    assert_eq!(found.map(|icon| icon.png), Some(reencoded(&favicon)));
    assert_eq!(nothing, None);
    http.assert_sent_count(1);
    http.assert_not_sent(|request| request.url().contains("cdn.example.org"));

    Ok(())
}

#[laravel::test]
async fn a_check_whose_time_has_run_out_sends_no_further_fetch_and_keeps_its_best_icon(
    app: Application,
) -> laravel::Result<()> {
    let feed = icon_due_feed("blog.example.org", Some("https://cdn.example.org/icon.png")).await;
    let small = png(&opaque(32, 32));
    let clock = app.clone();
    let _reader = process::fake().with("* feeds:icon", move |child: &Invocation| {
        clock.travel(31.seconds());
        process::result().output(child::icon_answer(child.input().unwrap_or_default()).unwrap())
    });
    let http = client::fake()
        .with("cdn.example.org/icon.png", image(&small))
        .with("blog.example.org/favicon.ico", image(&bmp_ico(&opaque(64, 64))))
        .prevent_stray_requests();

    app.tick("refresh-due-icons").await?;

    http.assert_sent_count(1);
    assert_eq!(stored_icon(&feed).await, Some(reencoded(&small)));

    Ok(())
}

#[laravel::test]
async fn a_check_whose_time_has_run_out_stops_waiting_for_the_icon_reader(app: Application) -> laravel::Result<()> {
    let feed = icon_due_feed("blog.example.org", Some("https://cdn.example.org/icon.png")).await;
    let (_reader, release) = held_icon_reader(&app);
    let (clock, icon) = (app.clone(), png(&opaque(64, 64)));
    let http = client::fake()
        .with("cdn.example.org/icon.png", move |_: &Request| {
            clock.travel(31.seconds());
            image(&icon)
        })
        .prevent_stray_requests();

    let found = task::timeout(2.seconds(), discover(&feed, &[Rule::Declared])).await;

    release();
    http.assert_sent_count(1);
    assert_eq!(found?, None);

    Ok(())
}
