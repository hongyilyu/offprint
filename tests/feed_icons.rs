mod support;

use std::sync::{Mutex, mpsc};
use std::time::Duration;

use app::actions::feeds::child;
use app::actions::feeds::icons::image::normalize;
use app::actions::feeds::icons::{Rule, check, discover};
use app::models::{FailureKind, Feed, Subscription, User};
use laravel::db;
use laravel::http::client::{self, HttpFake, Request};
use laravel::model::create;
use laravel::process::{self, Invocation, ProcessFake};
use laravel::task;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use support::{bmp_ico, icon_reader, icon_reader_answer, opaque, parser, png, refresh, reload, store_icon};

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

/// The URLs `http` was asked for, in order.
fn asked(http: &HttpFake) -> Vec<String> {
    http.sent().iter().map(|request| request.url().to_owned()).collect()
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
        let _ = holder.join().unwrap();
    })
}

/// The icon reader, except that it fails, as a child that ran out of memory does, on a body that ends
/// with `crash`.
fn crashing_icon_reader() -> ProcessFake {
    process::fake().with("* feeds:icon", |child: &Invocation| {
        let input = child.input().unwrap_or_default();
        if input.ends_with(b"crash") {
            return process::result()
                .error_output("memory allocation of 136 bytes failed\n")
                .exit_code(134);
        }
        icon_reader_answer(child)
    })
}

/// A site page whose head holds `links`.
fn page(links: &str) -> client::FakeResponse {
    client::response().body(format!(
        "<!doctype html><html><head><title>Blog</title>{links}</head><body></body></html>"
    ))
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

    let mut asked = asked(&http);
    asked.sort();
    assert_eq!(
        asked,
        [
            "https://exact.example.org/icon.png",
            "https://larger.example.org/icon.png"
        ]
    );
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
    let http = client::fake()
        .with("cdn.example.org/icon.png", image(&png(&opaque(32, 32))))
        .with("blog.example.org/", page(""))
        .with("blog.example.org/favicon.ico", image(&favicon))
        .with("*", not_found());

    app.tick("refresh-due-icons").await?;

    assert_eq!(
        asked(&http),
        [
            "https://cdn.example.org/icon.png",
            "https://blog.example.org/",
            "https://blog.example.org/favicon.ico"
        ]
    );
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
        .with("blog.example.org/", page(""))
        .with("*", not_found());

    app.tick("refresh-due-icons").await?;

    assert_eq!(
        asked(&http),
        [
            "https://cdn.example.org/icon.png",
            "https://blog.example.org/",
            "https://blog.example.org/favicon.ico"
        ]
    );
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
        .with("blog.example.org/", page(""))
        .with(
            "blog.example.org/favicon.ico",
            client::response()
                .header("content-type", "image/x-icon")
                .body("<!doctype html><title>Home</title>"),
        )
        .with("*", not_found());

    app.tick("refresh-due-icons").await?;

    assert_eq!(
        asked(&http),
        [
            "https://cdn.example.org/icon.png",
            "https://blog.example.org/",
            "https://blog.example.org/favicon.ico"
        ]
    );
    app.assert_database_empty("feed_icons").await;
    assert_eq!(reload(&feed).await.icon_due_at, laravel::now().timestamp() + 48.hours());

    Ok(())
}

#[laravel::test]
async fn an_icon_a_feed_starts_declaring_is_stored_at_the_next_tick(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let now = laravel::now().timestamp();
    let feed = create!(Feed::factory() {
        url: "https://feeds.example.org/f/token.xml",
        last_fetched_at: now - 1.hour(),
        next_fetch_at: now - 1.hour(),
        // What a check that found nothing leaves.
        icon_due_at: now + 48.hours(),
    })
    .await?;
    subscribe(&feed).await;
    let icon = png(&opaque(64, 64));
    let _children = parser().with("* feeds:icon", icon_reader_answer);
    let _http = client::fake()
        .with(
            "feeds.example.org/f/token.xml",
            r#"<rss version="2.0"><channel><title>Saved</title>
            <image><url>https://feeds.example.org/media/icon.png</url></image>
            <item><guid>a</guid></item></channel></rss>"#,
        )
        .with("feeds.example.org/media/icon.png", image(&icon))
        .prevent_stray_requests();

    refresh().await;
    app.travel(1.minutes());
    app.tick("refresh-due-icons").await?;

    assert_eq!(stored_icon(&feed).await, Some(reencoded(&icon)));

    Ok(())
}

/// A poll that finds a feed starting to declare an icon makes the icon due, and can do so while a check
/// of that feed runs.
#[laravel::test]
async fn a_check_whose_feed_was_made_due_since_gives_a_first_icon_and_changes_nothing_else(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let now = laravel::now().timestamp();
    let feed = icon_due_feed("blog.example.org", None).await;
    let claimed = with_icon_due_at(&feed, now + 48.hours()).await;
    let (first, larger) = (bmp_ico(&opaque(32, 32)), png(&opaque(64, 64)));
    let _reader = icon_reader();
    let _http = client::fake()
        .with("blog.example.org/", page(""))
        .with(
            "blog.example.org/favicon.ico",
            client::sequence().push(image(&first)).push(image(&larger)),
        )
        .prevent_stray_requests();
    with_icon_due_at(&feed, now).await;

    assert!(check(&claimed).await?);
    assert_eq!(stored_icon(&feed).await, Some(reencoded(&first)));

    assert!(check(&claimed).await?);
    assert_eq!(stored_icon(&feed).await, Some(reencoded(&first)), "a stored icon stays");
    assert_eq!(reload(&feed).await.icon_due_at, now);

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
        .with("blog.example.org/", page(""))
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
    let tall = icon_due_feed("tall.example.org", Some("https://tall.example.org/icon.png")).await;
    let broad = icon_due_feed("broad.example.org", Some("https://broad.example.org/icon.png")).await;
    let tied = icon_due_feed("tied.example.org", Some("https://tied.example.org/icon.png")).await;
    let (small, wide, bigger) = (png(&opaque(32, 32)), png(&opaque(40, 32)), bmp_ico(&opaque(56, 56)));
    let _reader = icon_reader();
    let _http = client::fake()
        .with("tall.example.org/icon.png", image(&png(&opaque(48, 64))))
        .with("tall.example.org/", page(""))
        .with("tall.example.org/favicon.ico", image(&bigger))
        .with("broad.example.org/icon.png", image(&png(&opaque(64, 48))))
        .with("broad.example.org/", page(""))
        .with("broad.example.org/favicon.ico", image(&bigger))
        .with("tied.example.org/icon.png", image(&small))
        .with("tied.example.org/", page(""))
        .with("tied.example.org/favicon.ico", image(&wide))
        .prevent_stray_requests();

    app.tick("refresh-due-icons").await?;

    for larger in [&tall, &broad] {
        assert_eq!(stored_icon(larger).await, Some(reencoded(&bigger)));
    }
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

    let mut asked = asked(&http);
    asked.sort();
    assert_eq!(
        asked,
        [
            "https://news.example.net/",
            "https://news.example.net/favicon.ico",
            "https://www.example.org/blog/",
            "https://www.example.org/favicon.ico"
        ]
    );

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
        .with("blog.example.org/", page(""))
        .with("blog.example.org/favicon.ico", image(&favicon))
        .with("*", not_found());

    app.tick("refresh-due-icons").await?;

    assert_eq!(
        asked(&http),
        [
            "https://cdn.example.org/icon.png",
            "https://blog.example.org/",
            "https://blog.example.org/favicon.ico"
        ]
    );
    assert_eq!(stored_icon(&feed).await, Some(reencoded(&favicon)));

    Ok(())
}

#[laravel::test]
async fn a_declared_icon_at_the_favicon_url_is_fetched_once(app: Application) -> laravel::Result<()> {
    icon_due_feed("blog.example.org", Some("https://blog.example.org/favicon.ico")).await;
    let _reader = icon_reader();
    let http = client::fake()
        .with("blog.example.org/", page(""))
        .with("*", not_found());

    app.tick("refresh-due-icons").await?;

    assert_eq!(
        asked(&http),
        ["https://blog.example.org/favicon.ico", "https://blog.example.org/"]
    );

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

    http.assert_sent_count(20);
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
    let _reader = crashing_icon_reader();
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
        .with("*", not_found());

    let found = discover(&feed, &[Rule::Favicon]).await;
    let nothing = discover(&feed, &[]).await;

    assert_eq!(found.icon.map(|icon| icon.png), Some(reencoded(&favicon)));
    assert_eq!(nothing.icon, None);
    assert_eq!(asked(&http), ["https://blog.example.org/favicon.ico"]);

    Ok(())
}

#[laravel::test]
async fn a_check_cut_before_its_site_page_stores_its_32_px_find_but_not_over_a_stored_icon(
    app: Application,
) -> laravel::Result<()> {
    let feed = icon_due_feed("blog.example.org", Some("https://cdn.example.org/icon.png")).await;
    let small = png(&opaque(32, 32));
    let clock = app.clone();
    let _reader = process::fake().with("* feeds:icon", move |child: &Invocation| {
        clock.travel(31.seconds());
        icon_reader_answer(child)
    });
    let http = client::fake()
        .with("cdn.example.org/icon.png", image(&small))
        .with("blog.example.org/favicon.ico", image(&bmp_ico(&opaque(64, 64))))
        .with("*", not_found());

    app.tick("refresh-due-icons").await?;

    assert_eq!(asked(&http), ["https://cdn.example.org/icon.png"]);
    assert_eq!(stored_icon(&feed).await, Some(reencoded(&small)));

    // The same check again, over a stored 64 px icon: its site page couldn't be asked, so that one stays.
    let stored = reencoded(&png(&opaque(64, 64)));
    db::query!("UPDATE feed_icons SET png = {stored} WHERE feed_id = {feed.id}")
        .update()
        .await?;
    with_icon_due_at(&feed, laravel::now().timestamp() - 1.hour()).await;

    app.tick("refresh-due-icons").await?;

    assert_eq!(asked(&http), ["https://cdn.example.org/icon.png"; 2]);
    assert_eq!(stored_icon(&feed).await, Some(stored));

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
    assert_eq!(found?.icon, None);

    Ok(())
}

#[laravel::test]
async fn after_a_declared_32_px_icon_the_site_page_is_read_and_its_192_px_icon_is_stored(
    app: Application,
) -> laravel::Result<()> {
    let an_hour_ago = laravel::now().timestamp() - 1.hour();
    let feed = create!(Feed::factory() {
        url: "https://feeds.example.net/blog.xml",
        site_url: "https://www.example.org/blog/",
        declared_icon: "https://cdn.example.org/icon.png",
        last_fetched_at: an_hour_ago,
        icon_due_at: an_hour_ago,
    })
    .await?;
    subscribe(&feed).await;
    let large = png(&opaque(192, 192));
    let _reader = icon_reader();
    let http = client::fake()
        .with("cdn.example.org/icon.png", image(&png(&opaque(32, 32))))
        .with(
            "www.example.org/blog/",
            page(r#"<link rel="icon" sizes="192x192" href="/icon-192.png">"#),
        )
        .with("www.example.org/icon-192.png", image(&large))
        .with("*", not_found());

    app.tick("refresh-due-icons").await?;

    assert_eq!(
        asked(&http),
        [
            "https://cdn.example.org/icon.png",
            "https://www.example.org/blog/",
            "https://www.example.org/icon-192.png"
        ]
    );
    assert_eq!(stored_icon(&feed).await, Some(reencoded(&large)));

    Ok(())
}

#[laravel::test]
async fn the_favicon_is_asked_at_the_origin_a_redirected_site_page_answered_from(
    app: Application,
) -> laravel::Result<()> {
    let feed = icon_due_feed("blog.example.org", None).await;
    let favicon = bmp_ico(&opaque(64, 64));
    let _reader = icon_reader();
    let http = client::fake()
        .with(
            "blog.example.org/",
            client::response()
                .status(301)
                .header("location", "https://www.example.net/"),
        )
        .with("www.example.net/", page(r#"<link rel="icon" href="icon.png">"#))
        .with("www.example.net/favicon.ico", image(&favicon))
        .with("*", not_found());

    app.tick("refresh-due-icons").await?;

    assert_eq!(
        asked(&http),
        [
            "https://blog.example.org/",
            "https://www.example.net/",
            "https://www.example.net/icon.png",
            "https://www.example.net/favicon.ico"
        ]
    );
    assert_eq!(stored_icon(&feed).await, Some(reencoded(&favicon)));

    Ok(())
}

#[laravel::test]
async fn a_check_that_finds_no_64_px_icon_makes_six_fetches_the_site_page_among_them(
    app: Application,
) -> laravel::Result<()> {
    icon_due_feed("blog.example.org", Some("https://cdn.example.org/icon.png")).await;
    let _reader = icon_reader();
    let http = client::fake()
        .with("cdn.example.org/icon.png", image(&png(&opaque(32, 32))))
        .with(
            "blog.example.org/",
            page(r#"<link rel="icon" href="/a.png"><link rel="icon" href="/b.png"><link rel="icon" href="/c.png">"#),
        )
        .with("*", not_found());

    app.tick("refresh-due-icons").await?;

    assert_eq!(
        asked(&http),
        [
            "https://cdn.example.org/icon.png",
            "https://blog.example.org/",
            "https://blog.example.org/a.png",
            "https://blog.example.org/b.png",
            "https://blog.example.org/c.png",
            "https://blog.example.org/favicon.ico"
        ]
    );

    Ok(())
}

#[laravel::test]
async fn a_recheck_that_couldnt_read_the_site_page_replaces_the_stored_icon_only_with_one_of_64_px(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let down = icon_due_feed("down.example.org", None).await;
    let garbled = icon_due_feed("garbled.example.org", None).await;
    let read = icon_due_feed("read.example.org", None).await;
    let stored = reencoded(&png(&opaque(128, 128)));
    for feed in [&down, &garbled, &read] {
        store_icon(feed, &stored).await;
    }
    let (short, exact) = (png(&opaque(64, 48)), bmp_ico(&opaque(64, 64)));
    let favicon = || client::sequence().push(image(&short)).push(image(&exact));
    let _reader = crashing_icon_reader();
    let _http = client::fake()
        .with("down.example.org/", client::response().status(503))
        .with("garbled.example.org/", "crash")
        .with("read.example.org/", page(""))
        .with("down.example.org/favicon.ico", favicon())
        .with("garbled.example.org/favicon.ico", favicon())
        .with("read.example.org/favicon.ico", favicon())
        .prevent_stray_requests();

    app.tick("refresh-due-icons").await?;

    assert_eq!(
        stored_icon(&down).await.as_ref(),
        Some(&stored),
        "the page didn't answer"
    );
    assert_eq!(
        stored_icon(&garbled).await.as_ref(),
        Some(&stored),
        "the icon reader couldn't read the page"
    );
    assert_eq!(stored_icon(&read).await, Some(reencoded(&short)), "the page was read");
    for feed in [&down, &garbled, &read] {
        assert_eq!(
            reload(feed).await.icon_due_at,
            laravel::now().timestamp() + (30 * 24).hours()
        );
    }

    app.travel(31.days());
    app.tick("refresh-due-icons").await?;

    for feed in [&down, &garbled, &read] {
        assert_eq!(stored_icon(feed).await, Some(reencoded(&exact)));
    }

    Ok(())
}

#[laravel::test]
async fn a_check_whose_time_has_run_out_stops_waiting_for_the_icon_reader_to_read_its_site_page(
    app: Application,
) -> laravel::Result<()> {
    let feed = icon_due_feed("blog.example.org", None).await;
    let (_reader, release) = held_icon_reader(&app);
    let clock = app.clone();
    let http = client::fake()
        .with("blog.example.org/", move |_: &Request| {
            clock.travel(31.seconds());
            page("")
        })
        .with("*", not_found());

    let found = task::timeout(2.seconds(), discover(&feed, &[Rule::PageLinks])).await;

    release();
    assert_eq!(asked(&http), ["https://blog.example.org/"]);
    assert!(!found?.every_rule_looked);

    Ok(())
}

#[laravel::test]
async fn without_the_page_rule_no_page_is_fetched_and_the_favicon_is_asked_at_the_site(
    _app: Application,
) -> laravel::Result<()> {
    let feed = create!(Feed::factory() {
        url: "https://feeds.example.net/blog.xml",
        site_url: "https://www.example.org/blog/",
    })
    .await?;
    let _reader = icon_reader();
    let http = client::fake().with("*", not_found());

    let found = discover(&feed, &[Rule::Declared, Rule::Favicon]).await;

    assert_eq!(asked(&http), ["https://www.example.org/favicon.ico"]);
    assert!(found.every_rule_looked);

    Ok(())
}
