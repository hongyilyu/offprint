mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app::actions::feeds::{self, POLLER_LOCK, backoff};
use app::actions::subscriptions;
use app::models::{Enclosure, FailureKind, Feed, Subscription, User};
use laravel::db;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::task;
use laravel::testing::prelude::*;
use support::{
    Client, ReaderRequest, due_feed, entries_of, fixture, item_refs, parser, refresh, reload, rss, set_state, sign_in,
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
            .map(|entry| (entry.id, entry.first_seen_at, entry.updated_at))
            .collect::<Vec<_>>(),
        first
            .iter()
            .map(|entry| (entry.id, entry.first_seen_at, entry.updated_at))
            .collect::<Vec<_>>(),
    );

    app.travel(31.minutes());
    refresh().await;
    http.assert_sent_count(3);
    let changed = entries_of(&feed).await;
    let [a, b, c] = &changed[..] else { panic!("{changed:?}") };
    assert_eq!((a.id, a.updated_at), (first[0].id, first[0].updated_at));
    assert_eq!(
        (b.id, b.first_seen_at, b.title.as_str()),
        (first[1].id, first[1].first_seen_at, "Second, corrected")
    );
    assert_eq!(b.updated_at, laravel::now().timestamp());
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

    refresh().await;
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

/// Each INSERT of a feed's entries is at most 256 KiB, its SQL text and its entries' text and files' JSON
/// included, so a pooled connection never keeps a buffer as large as a whole feed. The notes' 1,000 entries
/// hold 200 bytes of text each, which is little, but each row also brings its 11 placeholders to the SQL
/// text. The podcast's 1,000 short entries each list 8 files whose relative addresses resolve against a long
/// feed URL to almost 2 KB, about 16 MiB in all. The pair's two entries share an INSERT only when it sets
/// aside 400 bytes or less for the statement's own SQL, and that SQL then puts the INSERT a byte over.
#[laravel::test]
async fn every_insert_of_a_feeds_entries_stays_within_256_kib_counting_its_sql_and_files(
    _app: Application,
) -> laravel::Result<()> {
    let directory = "a".repeat(1_950);
    let podcast: String = (0..1_000)
        .map(|n| {
            let files: String = (0..8)
                .map(|k| format!(r#"<enclosure url="{n}-{k}.mp3" type="audio/mpeg" length="1"/>"#))
                .collect();
            format!(
                "<item><guid>episode-{n}</guid><link>https://podcast.example.org/{n}</link><title>Episode {n}</title>{files}</item>"
            )
        })
        .collect();
    let text = "a".repeat(200);
    let notes: String = (0..1_000)
        .map(|n| {
            format!(
                "<item><guid>note-{n}</guid><link>https://notes.example.org/{n}</link><title>Note {n}</title><description>{text}</description></item>"
            )
        })
        .collect();
    let half = "a".repeat(130_612);
    let pair = format!(
        "<item><guid>1</guid><title>1</title><description>{half}</description></item><item><guid>2</guid><title>2</title><description>{half}</description></item>"
    );
    let channel = |items: &str| format!(r#"<rss version="2.0"><channel><title>Feed</title>{items}</channel></rss>"#);
    let _parser = parser();
    let _http = client::fake()
        .with("podcast.example.org/*", channel(&podcast))
        .with("notes.example.org/*", channel(&notes))
        .with("pair.example.org/*", channel(&pair));
    let inserts = Arc::new(Mutex::new(Vec::new()));
    db::listen({
        let inserts = inserts.clone();
        move |query| {
            if query.sql.starts_with("INSERT INTO entries") {
                // Each row binds 11 values, as the INSERT's VALUES list them.
                inserts
                    .lock()
                    .unwrap()
                    .push((query.bindings.len() / 11, query.sql.len()));
            }
        }
    });

    for (name, url, count, files) in [
        ("notes", "https://notes.example.org/feed.xml".to_owned(), 1_000, 0),
        (
            "podcast",
            format!("https://podcast.example.org/{directory}/feed.xml"),
            1_000,
            8,
        ),
        ("pair", "https://pair.example.org/feed.xml".to_owned(), 2, 0),
    ] {
        let (feed, _) = due_feed(&url).await;
        refresh().await;

        let sent = std::mem::take(&mut *inserts.lock().unwrap());
        let stored = entries_of(&feed).await;
        assert_eq!(stored.len(), count, "{name}");
        assert!(stored.iter().all(|entry| entry.enclosures.0.len() == files));
        let mut rest = &stored[..];
        for (rows, sql_bytes) in sent {
            let (inserted, tail) = rest.split_at(rows);
            let entry_bytes: usize = inserted
                .iter()
                .map(|entry| {
                    entry.source_item_key.len()
                        + entry.url.as_ref().map_or(0, String::len)
                        + entry.title.len()
                        + entry.author.as_ref().map_or(0, String::len)
                        + entry.content_html.len()
                        + serde_json::to_vec(&entry.enclosures.0).unwrap().len()
                })
                .sum();
            let bytes = sql_bytes + entry_bytes;
            assert!(
                bytes <= 256 * 1024,
                "{name}: an INSERT of {rows} entries carried {bytes} bytes"
            );
            rest = tail;
        }
        assert!(rest.is_empty(), "every entry came from a counted INSERT");
    }

    Ok(())
}

#[laravel::test]
async fn replaying_a_future_dated_entry_without_a_guid_or_link_keeps_one_unchanged_row(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let (feed, _) = due_feed("https://events.example.org/feed.xml").await;
    let body = r#"<rss version="2.0"><channel><title>Events</title>
        <item><title>Launch</title><pubDate>Sat, 01 Jan 2100 00:00:00 GMT</pubDate><description>Soon</description></item>
        </channel></rss>"#;
    let _parser = parser();
    let _http = client::fake().with("events.example.org/*", body);

    refresh().await;
    let first = entries_of(&feed).await;
    app.travel(31.minutes());
    refresh().await;

    let replayed = entries_of(&feed).await;
    assert_eq!(replayed.len(), 1, "{replayed:?}");
    assert_eq!(
        (replayed[0].id, replayed[0].updated_at, replayed[0].published_at),
        (first[0].id, first[0].updated_at, None)
    );

    Ok(())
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
async fn a_feed_that_declares_no_encoding_is_read_in_the_charset_its_response_names(
    _app: Application,
) -> laravel::Result<()> {
    let (feed, _) = due_feed("https://latin.example.org/feed.xml").await;
    let body = b"<rss version=\"2.0\"><channel><title>Caf\xe9</title><item><guid>1</guid><title>Na\xefve</title></item></channel></rss>";
    let declared = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><rss version=\"2.0\"><channel><title>Caf\xc3\xa9</title></channel></rss>";
    let _parser = parser();
    let _http = client::fake()
        .with(
            "latin.example.org/feed.xml",
            client::response()
                .header("content-type", "text/xml; charset=\"ISO-8859-1\"")
                .body(&body[..]),
        )
        .with(
            "declared.example.org/*",
            client::response()
                .header("content-type", "text/xml; charset=ISO-8859-1")
                .body(&declared[..]),
        );
    let (declared_feed, _) = due_feed("https://declared.example.org/feed.xml").await;

    assert_eq!(refresh().await, Some(2));

    assert_eq!(reload(&feed).await.title, "Café");
    assert_eq!(entries_of(&feed).await[0].title, "Naïve");
    assert_eq!(
        reload(&declared_feed).await.title,
        "Café",
        "the document's own declaration wins"
    );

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
            .push(client::response().header("etag", "\"v1\"").body(fixture("rss2.xml")))
            .push(|request: &Request| {
                assert_eq!(request.header("if-none-match"), Some("\"v1\""));
                client::response().status(304)
            })
            .push(|request: &Request| {
                assert_eq!(request.header("if-none-match"), Some("\"v1\""));
                client::response().status(304).header("etag", "\"v2\"")
            }),
    );

    refresh().await;
    let before = entries_of(&feed).await;
    app.travel(31.minutes());
    refresh().await;

    http.assert_sent_count(2);
    let after = entries_of(&feed).await;
    assert_eq!(format!("{after:?}"), format!("{before:?}"));
    let feed = reload(&feed).await;
    let now = laravel::now().timestamp();
    assert_eq!(feed.last_fetched_at, Some(now));
    assert_eq!(feed.next_fetch_at, now + 30.minutes());
    assert_eq!(feed.etag.as_deref(), Some("\"v1\""));

    app.travel(31.minutes());
    refresh().await;
    assert_eq!(
        reload(&feed).await.etag.as_deref(),
        Some("\"v2\""),
        "a 304 refreshes the validators it sends"
    );
    assert_eq!(format!("{:?}", entries_of(&feed).await), format!("{before:?}"));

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
    subscriptions::unsubscribe(carol.id, &[abandoned.id]).await?;
    create!(Feed::factory() { url: "https://never.example.org/feed.xml", next_fetch_at: laravel::now().timestamp() - 1.hour() }).await?;
    let (later, _) = due_feed("https://later.example.org/feed.xml").await;
    let next = laravel::now().timestamp() + 5.minutes();
    db::query!("UPDATE feeds SET next_fetch_at = {next} WHERE id = {later.id}")
        .update()
        .await?;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    subscriptions::unsubscribe(alice.id, &[shared.id]).await?;
    assert_eq!(refresh().await, Some(1));

    http.assert_sent_count(1);
    http.assert_sent(|request| request.url() == "https://shared.example.org/feed.xml");

    subscriptions::unsubscribe(bob.id, &[shared.id]).await?;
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

    let first_failed_at = laravel::now().timestamp();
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
        assert_eq!(
            feed.failing_since,
            Some(first_failed_at),
            "the first failure says since when, and later ones keep it"
        );
        assert_eq!(feed.last_fetched_at, None);

        app.travel_to(feed.next_fetch_at - 1.second());
        assert_eq!(refresh().await, Some(0));
        app.travel_to(feed.next_fetch_at);
    }

    refresh().await;
    http.assert_sent_count(4);
    let feed = reload(&feed).await;
    assert_eq!((feed.failure_count, feed.last_error.as_deref()), (0, None));
    assert_eq!((feed.failure_kind, feed.failing_since), (None, None));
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
async fn a_feed_that_kills_the_process_mid_refresh_backs_off_instead_of_crashing_every_restart(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let (feed, _) = due_feed("https://poison.example.org/feed.xml").await;
    let _parser = parser();
    let crashing = client::fake().with("poison.example.org/*", |_: &Request| -> String {
        panic!("the process dies while refreshing this feed")
    });

    assert!(task::spawn(feeds::refresh_due_feeds()).await.is_err());
    drop(crashing);

    let http = client::fake().with("poison.example.org/*", rss(&[("a", "A")]));
    assert_eq!(
        refresh().await,
        Some(0),
        "the restart's immediate tick leaves the feed alone"
    );
    http.assert_nothing_sent();
    let interrupted = reload(&feed).await;
    assert_eq!(interrupted.failure_count, 1);
    assert_eq!(interrupted.next_fetch_at, laravel::now().timestamp() + backoff(1));
    assert_eq!(
        interrupted.last_error.as_deref(),
        Some("the last refresh didn't finish")
    );
    assert_eq!(interrupted.failure_kind, Some(FailureKind::Unfinished));

    app.travel_to(interrupted.next_fetch_at);
    assert_eq!(refresh().await, Some(1));
    let refreshed = reload(&feed).await;
    assert_eq!((refreshed.failure_count, refreshed.last_error.as_deref()), (0, None));
    assert_eq!(entries_of(&feed).await.len(), 1);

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
    let written = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&written);
    let logger = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || Sink(Arc::clone(&sink)))
        .finish();
    // While one subscriber exists, tracing caches a log line's interest from the subscriber of the
    // thread that reaches it first, so a test failing a feed beside this one would turn the warning
    // off here too. A second one makes tracing ask every subscriber...
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());

    let _logging = tracing::subscriber::set_default(logger);
    assert_eq!(refresh().await, Some(3));

    let written = String::from_utf8(written.lock().unwrap().clone()).unwrap();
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

/// A log writer that keeps every line in memory.
struct Sink(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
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
    let _parser = parser();
    let _http = client::fake()
        .with("slow.example.org/*", |_: &Request| {
            std::thread::sleep(Duration::from_millis(300));
            rss(&[("slow", "Slow")])
        })
        .with("quick.example.org/*", rss(&[("quick", "Quick")]));

    let started = Instant::now();
    assert_eq!(refresh().await, Some(2));

    assert!(started.elapsed() >= Duration::from_millis(300));
    assert_eq!(entries_of(&slow).await.len(), 1);
    assert_eq!(entries_of(&quick).await.len(), 1);
    assert!(reload(&slow).await.last_fetched_at.is_some());

    Ok(())
}

#[laravel::test]
async fn a_feed_title_never_renames_an_accounts_own_title(app: Application) -> laravel::Result<()> {
    let (feed, alice) = due_feed("https://blog.example.org/feed.xml").await;
    let bob = User::factory().create().await?;
    create!(Subscription {
        user: &bob,
        feed: &feed,
        title: "Bob's name"
    })
    .await?;
    let _parser = parser();
    let _http = client::fake().with("blog.example.org/*", fixture("rss2.xml"));

    refresh().await;

    for (user, title) in [(&alice, "Example & Co"), (&bob, "Bob's name")] {
        let auth = sign_in(&app, user).await;
        let list = app
            .get("/reader/api/0/subscription/list?output=json")
            .reader(&auth)
            .await;
        assert_eq!(list.json()["subscriptions"][0]["title"], title);
    }

    Ok(())
}

#[laravel::test]
async fn quickadd_leaves_a_new_feed_due_for_the_tick_while_another_refresh_holds_the_lock(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let auth = sign_in(&app, &User::factory().create().await?).await;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));
    let acquired = db::query!("SELECT pg_try_advisory_xact_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    assert_eq!(acquired, Some(true), "the test session takes the lock first");

    let added = app
        .post("/reader/api/0/subscription/quickadd")
        .reader(&auth)
        .form_body("quickadd=https:%2F%2Fblog.example.org%2Ffeed.xml")
        .await;

    http.assert_nothing_sent();
    added.assert_nothing_reported();
    assert_eq!(added.json()["streamName"], "https://blog.example.org/feed.xml");
    let feed = Feed::first_where(Feed::url.eq("https://blog.example.org/feed.xml"))
        .await?
        .unwrap();
    assert_eq!(
        (feed.next_fetch_at, feed.last_fetched_at, feed.failure_count),
        (laravel::now().timestamp(), None, 0),
        "the feed is due at once"
    );

    Ok(())
}

#[laravel::test]
async fn an_account_fetches_at_most_one_new_feed_a_minute_while_it_quickadds(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let alice = Client::new(&app, &User::factory().create().await?).await;
    let bob = Client::new(&app, &User::factory().create().await?).await;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    let first = alice.quickadd("https:%2F%2Fone.example.org%2Ffeed").await;
    let second = alice.quickadd("https:%2F%2Ftwo.example.org%2Ffeed").await;
    let by_bob = bob.quickadd("https:%2F%2Fthree.example.org%2Ffeed").await;

    http.assert_sent_count(2);
    assert_eq!(
        [&first, &second, &by_bob].map(|added| added["streamName"].clone()),
        [
            json!("Fixture"),
            json!("https://two.example.org/feed"),
            json!("Fixture")
        ]
    );
    let second = Feed::first_where(Feed::url.eq("https://two.example.org/feed"))
        .await?
        .unwrap();
    assert_eq!(
        (second.next_fetch_at, second.last_fetched_at),
        (laravel::now().timestamp(), None),
        "left due for the tick"
    );

    app.travel(1.minutes());
    let later = alice.quickadd("https:%2F%2Ffour.example.org%2Ffeed").await;
    http.assert_sent_count(3);
    assert_eq!(later["streamName"], "Fixture");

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
async fn a_finished_tick_leaves_the_poller_lock_free(_app: Application) -> laravel::Result<()> {
    due_feed("https://blog.example.org/feed.xml").await;
    let _parser = parser();
    let _http = client::fake().with("*", rss(&[("a", "A")]));

    assert_eq!(refresh().await, Some(1));

    let free = db::query!("SELECT pg_try_advisory_xact_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    assert_eq!(free, Some(true));

    Ok(())
}
