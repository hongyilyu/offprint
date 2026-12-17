mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app::actions::feeds::{self, POLLER_LOCK, backoff};
use app::actions::subscriptions::{self, FeedUrl};
use app::models::{Enclosure, FailureKind, Feed, Subscription, User};
use laravel::db;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use support::{
    ReaderRequest, due_feed, entries_of, fixture, item_refs, logged, parser, refresh, reload, rss, set_state, sign_in,
    store_icon,
};

#[laravel::test]
async fn the_refresh_tick_fetches_an_overdue_feed_and_stores_its_entries(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (feed, _) = due_feed("https://blog.example.org/feed.xml").await;
    let _parser = parser();
    let http = client::fake().with(
        "blog.example.org/feed.xml",
        client::response()
            .header("etag", "\"v1\"")
            .header("last-modified", "Tue, 10 Nov 2026 10:00:00 GMT")
            .body(fixture("rss2.xml")),
    );

    app.tick("refresh-due-feeds").await?;

    http.assert_sent_count(1);
    let now = laravel::now().timestamp();
    let feed = reload(&feed).await;
    assert_eq!(feed.title, "Example & Co");
    assert_eq!(feed.site_url.as_deref(), Some("https://blog.example.org/"));
    assert_eq!(feed.etag.as_deref(), Some("\"v1\""));
    assert_eq!(feed.last_modified.as_deref(), Some("Tue, 10 Nov 2026 10:00:00 GMT"));
    assert_eq!(feed.last_fetched_at, Some(now));
    assert_eq!(feed.next_fetch_at, now + 30.minutes());
    assert_eq!((feed.failure_count, feed.last_error.as_deref()), (0, None));

    let stored = entries_of(&feed).await;
    let keys: Vec<&str> = stored.iter().map(|entry| entry.source_item_key.as_str()).collect();
    assert_eq!(keys, ["post-1", "post-2"], "the older post gets the lower id");
    assert!(stored.iter().all(|entry| entry.first_seen_at == now));

    Ok(())
}

#[laravel::test]
async fn two_subscribers_share_one_upstream_request(app: Application) -> laravel::Result<()> {
    let (feed, alice) = due_feed("https://blog.example.org/feed.xml").await;
    let bob = User::factory().create().await?;
    create!(Subscription {
        user: &bob,
        feed: &feed
    })
    .await?;
    let _parser = parser();
    let http = client::fake().with("blog.example.org/*", fixture("rss2.xml"));

    assert_eq!(refresh().await, Some(1));

    http.assert_sent_count(1);
    for user in [&alice, &bob] {
        let auth = sign_in(&app, user).await;
        let ids = app
            .get(format!("/reader/api/0/stream/items/ids?s=feed/{}", feed.id))
            .reader(&auth)
            .await;
        assert_eq!(item_refs(&ids).len(), 2);
    }

    Ok(())
}

#[laravel::test]
async fn replaying_a_feed_keeps_ids_arrival_times_and_reading_state(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (feed, alice) = due_feed("https://blog.example.org/feed.xml").await;
    let _parser = parser();
    let http = client::fake().with(
        "blog.example.org/*",
        client::sequence()
            .push(rss(&[("b", "Second"), ("a", "First")]))
            .push(rss(&[("b", "Second"), ("a", "First")]))
            .push(rss(&[("c", "Third"), ("b", "Second, corrected"), ("a", "First")])),
    );

    refresh().await;
    let first = entries_of(&feed).await;
    set_state(&alice, &first[0], Some(true), Some(true)).await;

    app.travel(31.minutes());
    refresh().await;
    let replayed = entries_of(&feed).await;
    assert_eq!(
        replayed
            .iter()
            .map(|entry| (entry.id, entry.first_seen_at))
            .collect::<Vec<_>>(),
        first
            .iter()
            .map(|entry| (entry.id, entry.first_seen_at))
            .collect::<Vec<_>>(),
    );

    app.travel(31.minutes());
    refresh().await;
    http.assert_sent_count(3);
    let changed = entries_of(&feed).await;
    let [a, b, c] = &changed[..] else { panic!("{changed:?}") };
    assert_eq!((a.id, a.first_seen_at), (first[0].id, first[0].first_seen_at));
    assert_eq!(
        (b.id, b.first_seen_at, b.title.as_str()),
        (first[1].id, first[1].first_seen_at, "Second, corrected")
    );
    assert!(c.id > b.id && c.first_seen_at == laravel::now().timestamp());

    let state = db::query!("SELECT is_read AND is_starred FROM entry_states WHERE entry_id = {a.id}")
        .scalar::<bool>()
        .await?;
    assert_eq!(state, Some(true));

    Ok(())
}

#[laravel::test]
async fn a_feed_too_large_for_one_insert_stores_every_entry_oldest_first(app: Application) -> laravel::Result<()> {
    let (feed, _) = due_feed("https://podcast.example.org/feed.xml").await;
    let _parser = parser();
    let paragraph = "<p>Show notes.</p>".repeat(1_500);
    let items: String = (0..40)
        .rev()
        .map(|n| {
            let notes = if n == 20 { paragraph.repeat(12) } else { paragraph.clone() };
            format!("<item><guid>episode-{n}</guid><title>Episode {n}</title><description><![CDATA[{notes}]]></description></item>")
        })
        .collect();
    let _http = client::fake().with(
        "podcast.example.org/*",
        format!(r#"<rss version="2.0"><channel><title>Podcast</title>{items}</channel></rss>"#),
    );
    let inserts = Arc::new(Mutex::new(0));
    db::listen({
        let inserts = inserts.clone();
        move |query| {
            if query.sql.starts_with("INSERT INTO entries") {
                *inserts.lock().unwrap() += 1;
            }
        }
    });

    refresh().await;
    assert!(
        *inserts.lock().unwrap() > 1,
        "the feed's entries went out in one INSERT"
    );
    let stored = entries_of(&feed).await;
    let keys: Vec<String> = stored.iter().map(|entry| entry.source_item_key.clone()).collect();
    let expected: Vec<String> = (0..40).map(|n| format!("episode-{n}")).collect();
    assert_eq!(keys, expected);
    assert_eq!(stored[20].content_html.len(), 12 * paragraph.len());

    app.travel(31.minutes());
    refresh().await;
    let replayed: Vec<i64> = entries_of(&feed).await.iter().map(|entry| entry.id).collect();
    assert_eq!(replayed, stored.iter().map(|entry| entry.id).collect::<Vec<_>>());

    Ok(())
}

/// A tick and a request can store one feed at once. They take turns at the feed's row only when each writes it
/// before its entries, which two responses can list in different orders.
#[laravel::test]
async fn a_refresh_writes_the_feeds_row_before_its_entries(_app: Application) {
    due_feed("https://blog.example.org/feed.xml").await;
    let _parser = parser();
    let _http = client::fake().with("*", rss(&[("a", "A")]));
    let written = Arc::new(Mutex::new(Vec::new()));
    db::listen({
        let written = written.clone();
        move |query| {
            for (statement, what) in [("UPDATE feeds", "the feed"), ("INSERT INTO entries", "its entries")] {
                if query.sql.starts_with(statement) {
                    written.lock().unwrap().push(what);
                }
            }
        }
    });

    refresh().await;

    assert_eq!(*written.lock().unwrap(), ["the feed", "its entries"]);
}

#[laravel::test]
async fn a_feed_with_more_entries_than_one_insert_can_bind_stores_them_all(_app: Application) {
    let (feed, _) = due_feed("https://archive.example.org/feed.xml").await;
    let _parser = parser();
    let guids: Vec<String> = (0..7_300).map(|n| n.to_string()).collect();
    let items: Vec<(&str, &str)> = guids.iter().map(|guid| (guid.as_str(), "")).collect();
    let _http = client::fake().with("archive.example.org/*", rss(&items));

    refresh().await;

    assert_eq!(
        entries_of(&feed).await.len(),
        7_300,
        "at 9 bind parameters a row, 7,300 rows of a few bytes each are more than one statement can carry"
    );
}

#[laravel::test]
async fn guid_less_updates_sharing_a_link_stay_one_entry_as_they_come_and_go(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (feed, alice) = due_feed("https://status.example.org/feed.xml").await;
    let status = |updates: &[&str]| {
        let items: String = updates
            .iter()
            .map(|update| {
                format!("<item><title>{update} API errors</title><link>https://status.example.org/incidents/42</link><description>{update}</description></item>")
            })
            .collect();
        format!(r#"<rss version="2.0"><channel><title>Status</title>{items}</channel></rss>"#)
    };
    let _parser = parser();
    let _http = client::fake().with(
        "status.example.org/*",
        client::sequence()
            .push(status(&["Investigating"]))
            .push(status(&["Resolved", "Investigating"]))
            .push(status(&["Resolved"])),
    );
    let stored = async || -> Vec<(i64, String, String)> {
        entries_of(&feed)
            .await
            .into_iter()
            .map(|entry| (entry.id, entry.source_item_key, entry.title))
            .collect()
    };

    refresh().await;
    let first = entries_of(&feed).await;
    set_state(&alice, &first[0], Some(true), Some(true)).await;
    let mut seen = vec![stored().await];
    for _ in 0..2 {
        app.travel(31.minutes());
        refresh().await;
        seen.push(stored().await);
    }

    let incident = (first[0].id, "https://status.example.org/incidents/42".to_owned());
    let titles: Vec<&str> = seen
        .iter()
        .map(|entries| {
            let [(id, key, title)] = &entries[..] else {
                panic!("{seen:?}")
            };
            assert_eq!((*id, key.clone()), incident, "{seen:?}");
            title.as_str()
        })
        .collect();
    assert_eq!(
        titles,
        ["Investigating API errors", "Resolved API errors", "Resolved API errors"]
    );
    let entry_id = first[0].id;
    let state = db::query!("SELECT is_read AND is_starred FROM entry_states WHERE entry_id = {entry_id}")
        .scalar::<bool>()
        .await?;
    assert_eq!(state, Some(true));

    Ok(())
}

#[laravel::test]
async fn an_episodes_enclosures_are_stored_and_a_moved_file_updates_them_in_place(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let (feed, _) = due_feed("https://cast.example.org/feed.xml").await;
    let episode = |audio: &str| {
        format!(
            r#"<rss version="2.0"><channel><title>Cast</title><item><guid>ep-1</guid><title>Episode</title>
            <enclosure url="https://cast.example.org/{audio}" length="1234" type="audio/mpeg"/></item>
            <item><guid>post</guid><title>Post</title><link>https://cast.example.org/post</link></item></channel></rss>"#
        )
    };
    let _parser = parser();
    let _http = client::fake().with(
        "cast.example.org/*",
        client::sequence().push(episode("1.mp3")).push(episode("1-fixed.mp3")),
    );
    let stored = async || -> Vec<(i64, Option<String>, Vec<Enclosure>)> {
        entries_of(&feed)
            .await
            .into_iter()
            .map(|entry| (entry.id, entry.url, entry.enclosures.0))
            .collect()
    };

    refresh().await;
    let first = stored().await;
    app.travel(31.minutes());
    refresh().await;
    let moved = stored().await;

    let file = |name: &str| Enclosure {
        href: format!("https://cast.example.org/{name}"),
        media_type: "audio/mpeg".to_owned(),
        length: 1234,
    };
    let [(post, post_url, post_files), (episode, episode_url, files)] = &first[..] else {
        panic!("{first:?}")
    };
    assert_eq!(
        (post_url.as_deref(), post_files.len()),
        (Some("https://cast.example.org/post"), 0)
    );
    assert_eq!(episode_url.as_deref(), Some("https://cast.example.org/1.mp3"));
    assert_eq!(files, &[file("1.mp3")]);
    assert_eq!(
        moved,
        [
            (*post, post_url.clone(), Vec::new()),
            (
                *episode,
                Some("https://cast.example.org/1-fixed.mp3".to_owned()),
                vec![file("1-fixed.mp3")]
            )
        ]
    );

    Ok(())
}

#[laravel::test]
async fn a_304_moves_only_the_schedule(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (feed, _) = due_feed("https://blog.example.org/feed.xml").await;
    let _parser = parser();
    let http = client::fake().with(
        "blog.example.org/*",
        client::sequence()
            .push(
                client::response()
                    .header("etag", "\"v1\"")
                    .header("last-modified", "Tue, 10 Nov 2026 10:00:00 GMT")
                    .body(fixture("rss2.xml")),
            )
            .push(|request: &Request| {
                assert_eq!(request.header("if-none-match"), Some("\"v1\""));
                assert_eq!(
                    request.header("if-modified-since"),
                    Some("Tue, 10 Nov 2026 10:00:00 GMT")
                );
                client::response()
                    .status(304)
                    .header("etag", "\"v2\"")
                    .header("location", "https://elsewhere.example.org/feed.xml")
            }),
    );

    refresh().await;
    let before = entries_of(&feed).await;
    app.travel(31.minutes());
    refresh().await;

    http.assert_not_sent(|request| request.url().contains("elsewhere.example.org"));
    http.assert_sent_count(2);
    let after = entries_of(&feed).await;
    assert_eq!(format!("{after:?}"), format!("{before:?}"));
    let feed = reload(&feed).await;
    let now = laravel::now().timestamp();
    assert_eq!(feed.last_fetched_at, Some(now));
    assert_eq!(feed.next_fetch_at, now + 30.minutes());
    assert_eq!(
        (feed.etag.as_deref(), feed.last_modified.as_deref()),
        (Some("\"v1\""), Some("Tue, 10 Nov 2026 10:00:00 GMT"))
    );

    Ok(())
}

#[laravel::test]
async fn a_200_replaces_the_icon_a_feed_declares_and_only_starting_to_declare_one_makes_the_icon_due(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let (feed, _) = due_feed("https://blog.example.org/feed.xml").await;
    let _parser = parser();
    let declaring = |icon: Option<&str>| {
        let image = icon.map_or(String::new(), |url| format!("<image><url>{url}</url></image>"));
        client::response().body(format!(
            r#"<rss version="2.0"><channel><title>Blog</title><link>https://blog.example.org/</link>{image}
            <item><guid>a</guid></item></channel></rss>"#
        ))
    };
    let (a, b) = ("https://blog.example.org/a.png", "https://blog.example.org/b.png");
    let _http = client::fake().with(
        "blog.example.org/*",
        client::sequence()
            .push(declaring(Some(a)))
            .push(client::response().status(304))
            .push(declaring(Some(a)))
            .push(declaring(Some(b)))
            .push(declaring(None))
            .push(declaring(None))
            .push(declaring(Some(a))),
    );
    let due_at = async |at: Timestamp| {
        db::query!("UPDATE feeds SET icon_due_at = {at} WHERE id = {feed.id}")
            .update()
            .await
            .unwrap();
    };

    // Each poll, the hours until the icon is due before it, the icon declared after it, and whether it
    // makes the icon due now.
    for (poll, due_in_hours, declared, makes_due) in [
        ("a 200 that starts declaring an icon", 480, Some(a), true),
        ("a 304, a poll that worked", 480, Some(a), false),
        ("a 200 declaring the same icon", 480, Some(a), false),
        ("a 200 declaring another icon", 480, Some(b), false),
        ("a 200 that drops the icon", 480, None, false),
        ("a 200 that still declares none", 480, None, false),
        (
            "a 200 that declares one again, the icon already due",
            -1,
            Some(a),
            false,
        ),
    ] {
        app.travel(31.minutes());
        let due_before = laravel::now().timestamp() + due_in_hours.hours();
        due_at(due_before).await;

        refresh().await;

        let polled = reload(&feed).await;
        let due = if makes_due {
            laravel::now().timestamp()
        } else {
            due_before
        };
        assert_eq!(
            (
                polled.declared_icon.as_deref(),
                polled.icon_due_at,
                polled.failure_count
            ),
            (declared, due, 0),
            "{poll}"
        );
    }

    Ok(())
}

/// A feed's validators can change between a poll's request and its answer, as when a request's refresh
/// stores a modified document while the tick's poll of the feed is under way.
#[laravel::test]
async fn a_304_keeps_the_validators_the_feed_has_now(_app: Application) -> laravel::Result<()> {
    let (feed, _) = due_feed("https://blog.example.org/feed.xml").await;
    db::query!(
        "UPDATE feeds SET etag = '\"v1\"', last_modified = 'Tue, 10 Nov 2026 10:00:00 GMT' WHERE id = {feed.id}"
    )
    .update()
    .await?;
    let asked_with = reload(&feed).await;
    db::query!("UPDATE feeds SET etag = NULL, last_modified = NULL WHERE id = {feed.id}")
        .update()
        .await?;
    let http = client::fake().with("blog.example.org/*", client::response().status(304));

    feeds::refresh(asked_with).await.unwrap();

    http.assert_sent(|request: &Request| request.header("if-none-match") == Some("\"v1\""));
    let feed = reload(&feed).await;
    assert_eq!((feed.etag, feed.last_modified), (None, None));

    Ok(())
}

#[laravel::test]
async fn a_new_feeds_icon_is_due_at_the_applications_now(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    // Far from the database's clock, which the column's default reads.
    app.travel(30.days());
    let user = User::factory().create().await?;
    let url = "https://blog.example.org/feed.xml";

    subscriptions::subscribe(user.id, &FeedUrl::parse(url).unwrap(), None).await?;

    let feed = Feed::first_where(Feed::url.eq(url)).await?.unwrap();
    assert_eq!(feed.icon_due_at, laravel::now().timestamp());

    Ok(())
}

#[laravel::test]
async fn every_feed_has_its_own_icon_key(_app: Application) -> laravel::Result<()> {
    let blog = Feed::factory().create().await?;
    let news = Feed::factory().create().await?;

    assert_ne!(blog.icon_key, news.icon_key);

    Ok(())
}

#[laravel::test]
async fn deleting_a_feed_deletes_its_icon(app: Application) -> laravel::Result<()> {
    let feed = Feed::factory().create().await?;
    store_icon(&feed, b"\x89PNG").await;

    db::query!("DELETE FROM feeds WHERE id = {feed.id}").delete().await?;

    app.assert_database_empty("feed_icons").await;

    Ok(())
}

#[laravel::test]
async fn polling_skips_feeds_nobody_subscribes_to_and_feeds_not_yet_due(app: Application) -> laravel::Result<()> {
    let (shared, alice) = due_feed("https://shared.example.org/feed.xml").await;
    let bob = User::factory().create().await?;
    create!(Subscription {
        user: &bob,
        feed: &shared
    })
    .await?;
    let (abandoned, carol) = due_feed("https://abandoned.example.org/feed.xml").await;
    subscriptions::unsubscribe(carol.id, abandoned.id).await?;
    create!(Feed::factory() { url: "https://never.example.org/feed.xml", next_fetch_at: laravel::now().timestamp() - 1.hour() }).await?;
    let (later, _) = due_feed("https://later.example.org/feed.xml").await;
    let next = laravel::now().timestamp() + 5.minutes();
    db::query!("UPDATE feeds SET next_fetch_at = {next} WHERE id = {later.id}")
        .update()
        .await?;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    subscriptions::unsubscribe(alice.id, shared.id).await?;
    assert_eq!(refresh().await, Some(1));

    http.assert_sent_count(1);
    http.assert_sent(|request| request.url() == "https://shared.example.org/feed.xml");

    subscriptions::unsubscribe(bob.id, shared.id).await?;
    app.travel(31.minutes());
    assert_eq!(refresh().await, Some(1));
    http.assert_sent_count(2);
    http.assert_sent(|request| request.url() == "https://later.example.org/feed.xml");

    Ok(())
}

#[laravel::test]
async fn failures_back_off_and_a_success_resets_them(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (feed, _) = due_feed("https://flaky.example.org/feed.xml").await;
    let _parser = parser();
    let http = client::fake().with(
        "flaky.example.org/*",
        client::sequence()
            .push(503)
            .push(client::failed_connection())
            .push("<!doctype html><title>Not a feed</title>")
            .push(rss(&[("a", "A")])),
    );

    for (failures, error, kind) in [
        (1, "the server answered 503", FailureKind::Status(503)),
        (2, "the connection failed", FailureKind::Unreachable),
        (3, "the response isn't a feed", FailureKind::NotAFeed),
    ] {
        refresh().await;
        let feed = reload(&feed).await;
        let now = laravel::now().timestamp();
        assert_eq!(feed.failure_count, failures);
        assert_eq!(feed.next_fetch_at, now + backoff(failures));
        assert!(
            feed.last_error.as_deref().unwrap().contains(error),
            "{:?}",
            feed.last_error
        );
        assert_eq!(feed.failure_kind, Some(kind));
        assert_eq!(feed.last_fetched_at, None);

        app.travel_to(feed.next_fetch_at - 1.second());
        assert_eq!(refresh().await, Some(0));
        app.travel_to(feed.next_fetch_at);
    }

    refresh().await;
    http.assert_sent_count(4);
    let feed = reload(&feed).await;
    assert_eq!((feed.failure_count, feed.last_error.as_deref()), (0, None));
    assert_eq!(feed.failure_kind, None);
    assert_eq!(entries_of(&feed).await.len(), 1);

    Ok(())
}

#[laravel::test]
async fn a_failure_reason_keeps_none_of_the_publishers_control_characters(_app: Application) -> laravel::Result<()> {
    let (feed, _) = due_feed("https://escapes.example.org/feed.json").await;
    let _parser = parser();
    let _http = client::fake().with(
        "*",
        r#"{"version":"\u001b]0;pwned\u0007\u001b[2J\u001b[31mRED\nsecond line","title":"x","items":[]}"#,
    );

    assert_eq!(refresh().await, Some(1));

    assert_eq!(
        reload(&feed).await.last_error.as_deref(),
        Some("the response isn't a feed: unsupported version: ]0;pwned[2J[31mREDsecond line")
    );

    Ok(())
}

#[laravel::test]
async fn each_failed_feed_of_a_poll_logs_one_warning_with_its_id_and_reason(_app: Application) -> laravel::Result<()> {
    let (private, _) = due_feed("https://reader:secret@private.example.org/feed.xml").await;
    let (broken, _) = due_feed("https://broken.example.org/feed.xml").await;
    due_feed("https://healthy.example.org/feed.xml").await;
    let _parser = parser();
    let _http = client::fake()
        .with("private.example.org/*", client::failed_connection())
        .with("broken.example.org/*", "<!doctype html><title>Not a feed</title>")
        .with("*", rss(&[("a", "A")]));
    let logged = logged(tracing::Level::INFO);

    assert_eq!(refresh().await, Some(3));

    let written = logged.text();
    let warnings: Vec<&str> = written.lines().filter(|line| line.contains("WARN")).collect();
    assert_eq!(warnings.len(), 2, "{written}");
    for (feed, reason) in [
        (&private, "the connection failed"),
        (&broken, "the response isn't a feed"),
    ] {
        let id = format!("feed.id={}", feed.id);
        assert!(
            warnings.iter().any(|line| line.contains(&id) && line.contains(reason)),
            "{id}: {written}"
        );
    }
    assert!(!written.contains("secret"), "{written}");

    Ok(())
}

#[test]
fn backoff_doubles_from_ten_minutes_up_to_a_day() {
    let minutes = |failures| backoff(failures).get_minutes();

    assert_eq!([1, 2, 3, 4].map(minutes), [10, 20, 40, 80]);
    assert_eq!(minutes(8), 1_280);
    assert_eq!([9, 10, 1_000, i32::MAX].map(minutes), [1_440; 4]);
}

#[laravel::test]
async fn a_batch_returns_only_after_its_slowest_fetch_finishes(_app: Application) -> laravel::Result<()> {
    let (slow, _) = due_feed("https://slow.example.org/feed.xml").await;
    let (quick, _) = due_feed("https://quick.example.org/feed.xml").await;
    due_feed("https://stalled.example.org/feed.xml").await;
    let _parser = parser();
    let _http = client::fake()
        .with("slow.example.org/*", |_: &Request| {
            std::thread::sleep(Duration::from_millis(300));
            rss(&[("slow", "Slow")])
        })
        .with("stalled.example.org/*", |_: &Request| {
            std::thread::sleep(Duration::from_millis(300));
            client::response().status(503)
        })
        .with("quick.example.org/*", rss(&[("quick", "Quick")]));

    let started = Instant::now();
    let refreshed = feeds::refresh_due_feeds().await?.unwrap();

    assert!(started.elapsed() >= Duration::from_millis(300));
    assert_eq!(
        (
            refreshed.len(),
            refreshed.iter().filter(|result| result.is_err()).count()
        ),
        (3, 1),
        "the batch answers with how each fetch went"
    );
    assert_eq!(entries_of(&slow).await.len(), 1);
    assert_eq!(entries_of(&quick).await.len(), 1);
    assert!(reload(&slow).await.last_fetched_at.is_some());

    Ok(())
}

#[laravel::test]
async fn a_tick_skips_while_the_test_session_holds_the_poller_lock(_app: Application) -> laravel::Result<()> {
    due_feed("https://blog.example.org/feed.xml").await;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    let acquired = db::query!("SELECT pg_try_advisory_xact_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    assert_eq!(acquired, Some(true), "the test session takes the lock first");

    assert_eq!(refresh().await, None);
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn a_stale_failure_increments_the_live_count_and_never_overwrites_a_newer_success(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let (feed, _) = due_feed("https://flaky.example.org/feed.xml").await;
    let stale = reload(&feed).await;
    let _parser = parser();
    let _http = client::fake().with(
        "flaky.example.org/*",
        client::sequence()
            .push(503)
            .push(503)
            .push(rss(&[("fresh", "Fresh")]))
            .push(503),
    );

    assert_eq!(feeds::refresh_in_request(&[feed.id]).await?, [FailureKind::Status(503)]);
    assert!(feeds::refresh(stale.clone()).await.is_err());
    assert_eq!(reload(&feed).await.failure_count, 2);

    assert_eq!(feeds::refresh_in_request(&[feed.id]).await?, []);
    assert!(feeds::refresh(stale).await.is_err());

    let feed = reload(&feed).await;
    let now = laravel::now().timestamp();
    assert_eq!(
        (
            feed.failure_count,
            feed.failure_kind,
            feed.last_error.as_deref(),
            feed.last_fetched_at,
            feed.next_fetch_at
        ),
        (0, None, None, Some(now), now + 30.minutes())
    );
    assert_eq!(entries_of(&feed).await.len(), 1);

    Ok(())
}
