mod support;

use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, Instant};

use app::actions::feeds::{self, POLLER_LOCK, backoff, child, parse};
use app::actions::subscriptions;
use app::models::{Entry, Feed, Subscription, User};
use laravel::db;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::process::{self, Invocation};
use laravel::task;
use laravel::testing::prelude::*;
use support::{ReaderRequest, binary_parser, fixture, item_refs, parser, set_state, sign_in};
use url::Url;

fn rss(items: &[(&str, &str)]) -> String {
    let items: String = items
        .iter()
        .map(|(guid, title)| {
            format!("<item><guid>{guid}</guid><title>{title}</title><description>{title}</description></item>")
        })
        .collect();

    format!(
        r#"<rss version="2.0"><channel><title>Fixture</title><link>https://blog.example.org/</link>{items}</channel></rss>"#
    )
}

async fn due_feed(url: &str) -> (Feed, User) {
    let feed = create!(Feed::factory() {
        url: url,
        next_fetch_at: laravel::now().timestamp() - 1.hour(),
    })
    .await
    .unwrap();
    let user = User::factory().create().await.unwrap();
    create!(Subscription {
        user: &user,
        feed: &feed
    })
    .await
    .unwrap();

    (feed, user)
}

async fn entries_of(feed: &Feed) -> Vec<Entry> {
    Entry::query()
        .filter(Entry::feed_id.eq(feed.id))
        .order_by(Entry::id)
        .get()
        .await
        .unwrap()
}

async fn reload(feed: &Feed) -> Feed {
    Feed::find(feed.id).await.unwrap().unwrap()
}

/// The input the poller gives a parser child for `body`, fetched from the feed's own URL at the
/// test's frozen time.
fn parser_input(feed: &Feed, body: &str) -> Vec<u8> {
    let url = Url::parse(&feed.url).unwrap();

    child::request(&url, &url, laravel::now().timestamp(), body.as_bytes())
}

async fn refresh() -> Option<usize> {
    feeds::refresh_due_feeds()
        .await
        .unwrap()
        .map(|refreshed| refreshed.len())
}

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

    for (failures, error) in [
        (1, "the server answered 503"),
        (2, "the connection failed"),
        (3, "the response isn't a feed"),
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
        assert_eq!(feed.last_fetched_at, None);

        app.travel_to(feed.next_fetch_at - 1.second());
        assert_eq!(refresh().await, Some(0));
        app.travel_to(feed.next_fetch_at);
    }

    refresh().await;
    http.assert_sent_count(4);
    let feed = reload(&feed).await;
    assert_eq!((feed.failure_count, feed.last_error.as_deref()), (0, None));
    assert_eq!(entries_of(&feed).await.len(), 1);

    Ok(())
}

#[laravel::test]
async fn a_feed_the_parser_chokes_on_backs_off_without_stopping_the_batch(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (nul_version, _) = due_feed("https://nul.example.org/feed.json").await;
    let (overflowing, _) = due_feed("https://podcast.example.org/feed.xml").await;
    let (healthy, _) = due_feed("https://healthy.example.org/feed.xml").await;
    let version = format!("\\u0000{}", "v".repeat(5_000));
    let bodies = [
        (&nul_version, format!(r#"{{"version":"{version}","title":"x","items":[]}}"#)),
        (
            &overflowing,
            r#"<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"><channel><title>p</title>
            <item><guid>1</guid><title>t</title><itunes:duration>99999999999999999999</itunes:duration></item></channel></rss>"#
                .to_owned(),
        ),
        (&healthy, rss(&[("a", "A")])),
    ];
    let (_parser, _) = binary_parser(bodies.iter().map(|(feed, body)| parser_input(feed, body)));
    let mut http = client::fake();
    for (feed, body) in &bodies {
        http = http.with(&format!("{}*", feed.url), body.clone());
    }

    assert_eq!(refresh().await, Some(3));

    assert_eq!(entries_of(&healthy).await.len(), 1);
    assert_eq!(reload(&healthy).await.failure_count, 0);
    let now = laravel::now().timestamp();
    for (feed, reason) in [
        (nul_version, "the response isn't a feed"),
        (overflowing, "the feed parser stopped: panic at"),
    ] {
        let feed = reload(&feed).await;
        assert_eq!(feed.failure_count, 1, "{}", feed.url);
        assert_eq!(feed.next_fetch_at, now + backoff(1), "{}", feed.url);
        let error = feed.last_error.unwrap();
        assert!(error.starts_with(reason), "{error}");
        assert!(!error.contains('\0') && error.chars().count() <= 500, "{error}");
    }

    Ok(())
}

/// The most a parser child may hold: the 256 MiB it may map beyond what it starts with, and the start.
const CHILD_PEAK_BOUND: u64 = (256 + 64) * 1024 * 1024;

/// One RSS item linking to `link` whose description is `html`.
fn rss_item(link: &str, html: &str) -> String {
    format!(
        r#"<rss version="2.0"><channel><title>t</title><link>https://poison.example.org/</link><item><guid>1</guid><title>t</title><link>{link}</link><description><![CDATA[{html}]]></description></item></channel></rss>"#
    )
}

/// `depth` nested `<itunes:category>`, which feed-rs reads by recursing once per level.
fn nested_categories(title: &str, depth: usize) -> String {
    format!(
        r#"<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"><channel><title>{title}</title>{}{}</channel></rss>"#,
        r#"<itunes:category text="a">"#.repeat(depth),
        "</itunes:category>".repeat(depth)
    )
}

/// Bodies that each cost a parser far more than their size when parsing ran inside the server.
fn hostile_bodies() -> Vec<(&'static str, String)> {
    let post = "https://poison.example.org/post";
    // S2-R3-1: 3,000 distinct <b> that html5ever rebuilds after each of 3,000 <p>; 2.0 GB in process.
    let opened: String = (0..3_000).map(|i| format!("<b id={i}>")).collect();
    let rebuilt = format!("<p>{opened}{}", "<p>x".repeat(3_000));
    // B1: 200 rebuilt <b> carrying 20 KB titles each; 805 MB of HTML from 4 MB.
    let fill = "A".repeat(20_000);
    let titled: String = (0..200).map(|i| format!(r#"<b title="{i}{fill}">"#)).collect();
    let titled = format!("<p>{titled}{}", "<p>x".repeat(200));
    // Shape A: a 100 KB link that ammonia joins to each of 2,000 relative images; 200 MB of HTML.
    let images: String = (0..2_000).map(|i| format!("<img src={i}>")).collect();
    let long_link = format!("https://poison.example.org/{}/", "a".repeat(100_000));
    // Shape B: 1.65 million prefixed names, each looked up through 31,250 namespace bindings; 87 s.
    let mut namespaces =
        String::from(r#"<rss version="2.0"><channel><title>t</title><item><guid>1</guid><title>a</title></item>"#);
    for level in 0..125 {
        namespaces.push_str("<x");
        for i in 0..250 {
            namespaces.push_str(&if level == 0 && i == 0 {
                r#" xmlns:a="u""#.to_owned()
            } else {
                format!(r#" xmlns:b{level}_{i}="u""#)
            });
        }
        namespaces.push('>');
    }
    namespaces.push_str(&"<a:y/>".repeat(1_650_000));
    namespaces.push_str(&"</x>".repeat(125));
    namespaces.push_str("</channel></rss>");

    vec![
        ("rebuilt", rss_item(post, &rebuilt)),
        ("titled", rss_item(post, &titled)),
        ("long-link", rss_item(&long_link, &images)),
        ("namespaces", namespaces),
        // S2-R1-30 and S2-R2-1's dangling `&`, deep enough to overflow any thread's stack.
        ("nested", nested_categories("AT&T", 20_000)),
    ]
}

#[laravel::test]
async fn hostile_feeds_end_only_their_parser_child_and_back_off(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let mut bodies = Vec::new();
    let mut hostile = Vec::new();
    for (name, body) in hostile_bodies() {
        let (feed, _) = due_feed(&format!("https://{name}.example.org/feed.xml")).await;
        hostile.push(feed.clone());
        bodies.push((feed, body));
    }
    let (healthy, _) = due_feed("https://healthy.example.org/feed.xml").await;
    let (shallow, _) = due_feed("https://shallow.example.org/feed.xml").await;
    bodies.push((healthy.clone(), rss(&[("a", "A")])));
    bodies.push((shallow.clone(), nested_categories("AT&T", 1_000)));
    let mut http = client::fake();
    for (feed, body) in &bodies {
        http = http.with(&format!("{}*", feed.url), body.clone());
    }
    let (_parser, runs) = binary_parser(bodies.iter().map(|(feed, body)| parser_input(feed, body)));

    assert_eq!(refresh().await, Some(7));

    assert_eq!(entries_of(&healthy).await.len(), 1);
    assert_eq!(reload(&healthy).await.failure_count, 0);
    let now = laravel::now().timestamp();
    for feed in hostile {
        let feed = reload(&feed).await;
        assert_eq!(
            (feed.failure_count, feed.next_fetch_at),
            (1, now + backoff(1)),
            "{}",
            feed.url
        );
        let error = feed.last_error.as_deref().unwrap_or_default();
        assert!(error.starts_with("the feed parser stopped"), "{}: {error}", feed.url);
        assert!(entries_of(&feed).await.is_empty(), "{}", feed.url);
    }
    assert_eq!(
        reload(&shallow).await.failure_count,
        0,
        "1,000 levels fit the child's main-thread stack"
    );

    for run in runs.iter() {
        let peak = run.peak_rss_bytes;
        assert!(
            peak < CHILD_PEAK_BOUND,
            "{} peaked at {} MiB",
            run.feed_url(),
            peak >> 20
        );
        assert!(
            run.output.len() < 4 * 1024,
            "{} answered {} bytes",
            run.feed_url(),
            run.output.len()
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_parser_child_that_answers_too_much_runs_too_long_or_stops_backs_its_feed_off(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let (verbose, _) = due_feed("https://verbose.example.org/feed.xml").await;
    let (slow, _) = due_feed("https://slow.example.org/feed.xml").await;
    let (stopped, _) = due_feed("https://stopped.example.org/feed.xml").await;
    let (chatty, _) = due_feed("https://chatty.example.org/feed.xml").await;
    let (healthy, _) = due_feed("https://healthy.example.org/feed.xml").await;
    let _http = client::fake().with("*", rss(&[("a", "A")]));
    let _parser = process::fake().with("* feeds:parse", |child: &Invocation| {
        let input = child.input().unwrap_or_default();
        if input.starts_with(b"https://verbose.") {
            process::result().output(vec![b' '; 20 * 1024 * 1024 + 1])
        } else if input.starts_with(b"https://slow.") {
            process::result().timed_out()
        } else if input.starts_with(b"https://stopped.") {
            process::result()
                .error_output(
                    "memory allocation of 136 bytes failed\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n",
                )
                .exit_code(134)
        } else if input.starts_with(b"https://chatty.") {
            let earlier = "warning: a line before the reason\n".repeat(200);
            process::result()
                .error_output(format!("{earlier}memory allocation of 136 bytes failed\n"))
                .exit_code(134)
        } else {
            process::result().output(child::answer(input).unwrap())
        }
    });

    assert_eq!(refresh().await, Some(5));

    assert_eq!(entries_of(&healthy).await.len(), 1);
    for (feed, reason) in [
        (verbose, "the parsed feed is larger than 20 MiB"),
        (slow, "the feed took more than 10 seconds to parse"),
        (
            stopped,
            "the feed parser stopped: memory allocation of 136 bytes failed",
        ),
        (chatty, "the feed parser stopped: memory allocation of 136 bytes failed"),
    ] {
        let feed = reload(&feed).await;
        assert_eq!(feed.failure_count, 1, "{}", feed.url);
        assert_eq!(feed.last_error.as_deref(), Some(reason));
        assert!(entries_of(&feed).await.is_empty(), "{}", feed.url);
    }

    Ok(())
}

#[laravel::test]
async fn the_parser_child_gets_the_body_on_stdin_and_none_of_the_servers_environment(
    _app: Application,
) -> laravel::Result<()> {
    due_feed("https://blog.example.org/feed.xml").await;
    let _http = client::fake().with("blog.example.org/*", fixture("rss2.xml"));
    let parser = parser();

    assert_eq!(refresh().await, Some(1));

    parser.assert_ran_where(|child| {
        child.program() == "/proc/self/exe"
            && child.arguments() == ["feeds:parse"]
            && child.path() == Path::new("/")
            && !child.inherits_env()
            && child.env("MIMALLOC_ARENA_RESERVE") == Some(OsStr::new("0"))
            && child.env("LOG_LEVEL") == Some(OsStr::new("off"))
            && child.env("DATABASE_URL").is_none()
            && child.timeout() == Some(10.seconds().into())
            && child.input().is_some_and(|input| {
                input.starts_with(b"https://blog.example.org/feed.xml\nhttps://blog.example.org/feed.xml\n")
                    && input.ends_with(fixture("rss2.xml").as_bytes())
            })
    });

    Ok(())
}

/// A feed as large as the biggest real ones, with the markup real entries hold.
fn large_feed() -> String {
    let items: String = (0..2_000)
        .map(|n| {
            format!(
                r#"<item><title>Post {n}: caf&#233; &amp; more</title><link>/posts/{n}</link><pubDate>Tue, 10 Nov 2026 10:{:02}:00 GMT</pubDate>
                <description><![CDATA[<h2>Part {n}</h2><p>Some <em>text</em> with <a href="related/{n}">a link</a>, <code>code &lt;T&gt;</code>
                and an image <img src="/images/{n}.png" alt="Ünïcode {n}"></p><blockquote><p>Quoted — “typographic” text.</p></blockquote>
                <pre>fn main() {{ println!("{n}"); }}</pre><ul><li>one</li><li>two</li></ul>{}]]></description></item>"#,
                n % 60,
                "<p>Filler paragraph with enough words to look like an article body.</p>".repeat(32)
            )
        })
        .collect();

    format!(
        r#"<rss version="2.0"><channel><title>Large</title><link>https://large.example.org/</link>{items}</channel></rss>"#
    )
}

#[laravel::test]
async fn an_ordinary_large_feed_parses_through_the_real_child_unchanged(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (feed, _) = due_feed("https://large.example.org/feed.xml").await;
    let body = large_feed();
    let _http = client::fake().with("large.example.org/*", body.clone());
    let (_parser, runs) = binary_parser([parser_input(&feed, &body)]);

    assert_eq!(refresh().await, Some(1));

    let url = Url::parse(&feed.url).unwrap();
    let parsed = parse::parse(body.as_bytes(), &url, &url, laravel::now().timestamp()).unwrap();
    let stored = entries_of(&feed).await;
    assert_eq!(stored.len(), 2_000);
    assert_eq!(stored.len(), parsed.entries.len());
    for (stored, parsed) in stored.iter().zip(&parsed.entries) {
        assert_eq!(
            (
                &stored.source_item_key,
                &stored.url,
                &stored.title,
                &stored.author,
                &stored.content_html,
                stored.published_at
            ),
            (
                &parsed.source_item_key,
                &parsed.url,
                &parsed.title,
                &parsed.author,
                &parsed.content_html,
                parsed.published_at
            )
        );
    }
    assert!(
        runs[0].status.success(),
        "{:?}",
        String::from_utf8_lossy(&runs[0].errors)
    );
    assert!(runs[0].peak_rss_bytes < CHILD_PEAK_BOUND);
    assert!(body.len() > 5_000_000, "{}", body.len());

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

    app.travel_to(interrupted.next_fetch_at);
    assert_eq!(refresh().await, Some(1));
    let refreshed = reload(&feed).await;
    assert_eq!((refreshed.failure_count, refreshed.last_error.as_deref()), (0, None));
    assert_eq!(entries_of(&feed).await.len(), 1);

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
async fn a_feed_on_a_private_address_is_never_requested_and_backs_off(_app: Application) -> laravel::Result<()> {
    let _parser = parser();
    let http = client::fake();
    let mut blocked = Vec::new();
    for url in [
        "http://127.0.0.1:8080/feed.xml",
        "http://localhost/feed.xml",
        "http://[::1]/feed.xml",
        "http://10.1.2.3/feed.xml",
        "file:///etc/passwd",
    ] {
        blocked.push(due_feed(url).await.0);
    }

    refresh().await;

    http.assert_nothing_sent();
    for feed in blocked {
        let feed = reload(&feed).await;
        assert_eq!(feed.failure_count, 1, "{}", feed.url);
        assert!(feed.next_fetch_at > laravel::now().timestamp());
        assert!(feed.last_error.is_some());
    }

    Ok(())
}

#[laravel::test]
async fn redirects_are_followed_only_to_public_addresses(_app: Application) -> laravel::Result<()> {
    let (moved, _) = due_feed("https://old.example.org/feed.xml").await;
    let (moved_json, _) = due_feed("https://old-json.example.org/feed.json").await;
    let (sneaky, _) = due_feed("https://sneaky.example.org/feed.xml").await;
    let (looping, _) = due_feed("https://loop.example.org/0").await;
    let _parser = parser();
    let http = client::fake()
        .with(
            "old.example.org/*",
            client::response()
                .status(301)
                .header("location", "https://new.example.org/blog/feed.xml"),
        )
        .with(
            "new.example.org/*",
            r#"<rss version="2.0"><channel><title>Moved</title><link>./</link>
            <item><guid>x</guid><title>X</title><link>post</link></item>
            <item><title>Y</title><link>other</link></item></channel></rss>"#,
        )
        .with(
            "old-json.example.org/*",
            client::response()
                .status(308)
                .header("location", "https://new-json.example.org/blog/feed.json"),
        )
        .with(
            "new-json.example.org/*",
            r#"{"version":"https://jsonfeed.org/version/1.1","title":"Moved JSON","home_page_url":"./",
            "items":[{"id":"j","url":"post","content_html":"<img src=\"pic.png\">"}]}"#,
        )
        .with(
            "sneaky.example.org/*",
            client::response()
                .status(302)
                .header("location", "http://169.254.169.254/latest/meta-data/"),
        )
        .with("loop.example.org/*", |request: &Request| {
            let hop: u32 = request.url().rsplit('/').next().unwrap().parse().unwrap();
            client::response()
                .status(307)
                .header("location", &format!("/{}", hop + 1))
        })
        .prevent_stray_requests();

    refresh().await;

    let moved = reload(&moved).await;
    assert_eq!((moved.failure_count, moved.title.as_str()), (0, "Moved"));
    assert_eq!(moved.url, "https://old.example.org/feed.xml");
    assert_eq!(moved.site_url.as_deref(), Some("https://new.example.org/blog/"));
    let entries = entries_of(&moved).await;
    let links: Vec<(&str, Option<&str>)> = entries
        .iter()
        .map(|entry| (entry.source_item_key.as_str(), entry.url.as_deref()))
        .collect();
    assert_eq!(
        links,
        [
            (
                "https://old.example.org/other",
                Some("https://new.example.org/blog/other")
            ),
            ("x", Some("https://new.example.org/blog/post")),
        ],
        "links resolve against the URL that answered, and a link-keyed entry keeps the stored URL's key"
    );
    let moved_json = reload(&moved_json).await;
    assert_eq!(
        moved_json.site_url.as_deref(),
        Some("https://new-json.example.org/blog/")
    );
    let entry = &entries_of(&moved_json).await[0];
    assert_eq!(entry.url.as_deref(), Some("https://new-json.example.org/blog/post"));
    assert!(
        entry
            .content_html
            .contains(r#"src="https://new-json.example.org/blog/pic.png""#),
        "{}",
        entry.content_html
    );

    http.assert_not_sent(|request| request.url().contains("169.254"));
    let sneaky = reload(&sneaky).await;
    assert_eq!(sneaky.failure_count, 1);
    assert_eq!(sneaky.last_error.as_deref(), Some("the host isn't a public address"));

    let looping = reload(&looping).await;
    assert_eq!(looping.last_error.as_deref(), Some("more than 5 redirects"));
    assert_eq!(
        http.sent()
            .iter()
            .filter(|request| request.url().contains("loop.example.org"))
            .count(),
        6
    );

    Ok(())
}

#[laravel::test]
async fn fetches_identify_offprint_ask_for_feeds_and_stop_at_ten_mebibytes(_app: Application) -> laravel::Result<()> {
    let (small, _) = due_feed("https://small.example.org/feed.xml").await;
    let (huge, _) = due_feed("https://huge.example.org/feed.xml").await;
    let huge_body = format!(
        "<rss version=\"2.0\"><channel>{}</channel></rss>",
        "x\n".repeat(5 * 1024 * 1024 + 1)
    );
    let _parser = parser();
    let http = client::fake()
        .with("small.example.org/*", rss(&[("a", "A")]))
        .with("huge.example.org/*", huge_body);

    refresh().await;

    http.assert_sent(|request| {
        request.url().contains("small.example.org")
            && request.header("user-agent") == Some(concat!("offprint/", env!("CARGO_PKG_VERSION")))
            && request
                .header("accept")
                .is_some_and(|accept| accept.starts_with("application/rss+xml, application/atom+xml"))
            && request.header("if-none-match").is_none()
    });
    assert_eq!(reload(&small).await.failure_count, 0);
    let huge = reload(&huge).await;
    assert_eq!(huge.failure_count, 1);
    assert_eq!(huge.last_error.as_deref(), Some("the response is larger than 10 MiB"));
    assert!(entries_of(&huge).await.is_empty());

    Ok(())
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
async fn a_quickadded_feed_is_fetched_by_the_next_tick(app: Application) -> laravel::Result<()> {
    let alice = User::factory().create().await?;
    let auth = sign_in(&app, &alice).await;
    let added = app
        .post("/reader/api/0/subscription/quickadd")
        .reader(&auth)
        .form_body("quickadd=https:%2F%2Fblog.example.org%2Ffeed.xml")
        .await;
    let stream = added.json()["streamId"].as_str().unwrap().to_owned();
    let since = laravel::now().timestamp().as_second() - 1;
    let _parser = parser();
    let _http = client::fake().with("blog.example.org/*", fixture("rss2.xml"));

    app.tick("refresh-due-feeds").await?;

    let ids = app
        .get(format!(
            "/reader/api/0/stream/items/ids?n=1000&output=json&ot={since}&s={stream}"
        ))
        .reader(&auth)
        .await;
    assert_eq!(item_refs(&ids).len(), 2);
    let list = app
        .get("/reader/api/0/subscription/list?output=json")
        .reader(&auth)
        .await;
    assert_eq!(list.json()["subscriptions"][0]["title"], "Example & Co");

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

/// Every body in a directory of real feeds, such as the Stage 5 corpus, parses through the real child
/// as it does in this process. The corpus isn't checked in, so this runs only when named:
/// `OFFPRINT_FEED_CORPUS=<dir> cargo test --test feed_polling -- --ignored real_feeds`.
#[laravel::test]
#[ignore = "needs OFFPRINT_FEED_CORPUS, a directory of real feed bodies"]
async fn real_feeds_parse_through_the_real_child_unchanged(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let dir = std::env::var("OFFPRINT_FEED_CORPUS").expect("OFFPRINT_FEED_CORPUS names a directory of feed bodies");
    let mut paths: Vec<_> = std::fs::read_dir(&dir)?.map(|entry| entry.unwrap().path()).collect();
    paths.sort();
    let mut bodies = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        let (feed, _) = due_feed(&format!("https://corpus-{index}.example.org/feed")).await;
        bodies.push((feed, std::fs::read(path)?));
    }
    let mut http = client::fake();
    for (feed, body) in &bodies {
        http = http.with(&format!("{}*", feed.url), client::response().body(body.clone()));
    }
    let inputs = bodies.iter().map(|(feed, body)| {
        let url = Url::parse(&feed.url).unwrap();
        child::request(&url, &url, laravel::now().timestamp(), body)
    });
    let (_parser, runs) = binary_parser(inputs);

    assert_eq!(refresh().await, Some(bodies.len()));

    for ((feed, body), path) in bodies.iter().zip(&paths) {
        let url = Url::parse(&feed.url).unwrap();
        let parsed = parse::parse(body, &url, &url, laravel::now().timestamp()).unwrap();
        let stored = entries_of(feed).await;
        let stored: Vec<_> = stored
            .iter()
            .map(|entry| {
                (
                    &entry.source_item_key,
                    &entry.url,
                    &entry.title,
                    &entry.content_html,
                    entry.published_at,
                )
            })
            .collect();
        let expected: Vec<_> = parsed
            .entries
            .iter()
            .map(|entry| {
                (
                    &entry.source_item_key,
                    &entry.url,
                    &entry.title,
                    &entry.content_html,
                    entry.published_at,
                )
            })
            .collect();
        assert_eq!(stored, expected, "{}", path.display());
    }
    let peak = runs.iter().map(|run| run.peak_rss_bytes).max().unwrap_or_default();
    println!(
        "{} real feeds; the largest child peaked at {} MiB",
        runs.len(),
        peak >> 20
    );
    assert!(peak < CHILD_PEAK_BOUND);

    Ok(())
}
