mod support;

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener};

use app::actions::feeds::outbound::{
    Fetched, PublicResolver, Validators, check, feed_client, fetch, get_image, get_page, is_public, redirect_target,
};
use app::models::FailureKind;
use laravel::http::client::reqwest::dns::Resolve;
use laravel::http::client::{self, Request};
use laravel::testing::prelude::*;
use laravel::time::SignedDuration;
use support::{due_feed, entries_of, logged, parser, refresh, reload, rss};
use url::Url;

#[test]
fn only_public_unicast_addresses_are_public() {
    for public in [
        "1.1.1.1",
        "8.8.8.8",
        "93.184.215.14",
        "100.63.255.255",
        "100.128.0.0",
        "172.15.255.255",
        "172.32.0.0",
        "192.0.1.1",
        "192.169.0.1",
        "198.17.255.255",
        "198.20.0.0",
        "223.255.255.255",
        "2606:4700:4700::1111",
        "2001:4860:4860::8888",
        "2a00:1450:4001:80b::200e",
    ] {
        assert!(is_public(public.parse().unwrap()), "{public} is public");
    }

    for blocked in [
        "0.0.0.0",
        "0.1.2.3",
        "10.0.0.1",
        "10.255.255.255",
        "100.64.0.1",
        "100.127.255.255",
        "127.0.0.1",
        "127.255.255.254",
        "169.254.169.254",
        "172.16.0.1",
        "172.31.255.255",
        "192.0.0.8",
        "192.0.2.1",
        "192.88.99.1",
        "192.168.1.1",
        "198.18.0.1",
        "198.19.255.255",
        "198.51.100.7",
        "203.0.113.9",
        "224.0.0.251",
        "239.255.255.250",
        "240.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
        "::ffff:169.254.169.254",
        "::127.0.0.1",
        "::10.0.0.1",
        "100::1",
        "2001::1",
        "2001:2::1",
        "2001:db8::1",
        "2002:7f00:1::1",
        "3fff::1",
        "5f00::1",
        "fc00::1",
        "fd12:3456:789a::1",
        "fe80::1",
        "fec0::1",
        "ff02::1",
        "ff05::1:3",
    ] {
        assert!(!is_public(blocked.parse().unwrap()), "{blocked} is blocked");
    }
}

#[test]
fn urls_need_a_web_scheme_and_a_host_that_may_be_public() {
    for allowed in [
        "https://example.org/feed.xml",
        "http://feeds.example.com:8080/rss?x=1",
        "https://8.8.8.8/feed",
        "https://[2606:4700:4700::1111]/feed",
    ] {
        assert_eq!(check(&Url::parse(allowed).unwrap()), Ok(()), "{allowed}");
    }

    for blocked in [
        "ftp://example.org/feed.xml",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "http://127.0.0.1:8000/feed",
        "http://2130706433/feed",
        "http://0x7f.1/feed",
        "http://169.254.169.254/latest/meta-data/",
        "http://[::1]/feed",
        "http://[::ffff:127.0.0.1]/feed",
        "http://[fd00::1]/feed",
    ] {
        assert_eq!(
            check(&Url::parse(blocked).unwrap()),
            Err(FailureKind::PrivateHost),
            "{blocked}"
        );
    }
}

#[test]
fn a_redirect_may_name_its_target_in_unencoded_utf8() {
    let url = Url::parse("https://old.example.org/feed.xml").unwrap();
    let target = |location: &[u8]| redirect_target(&url, location).map(String::from);

    assert_eq!(
        target("/caf\u{e9}/feed.xml".as_bytes()).as_deref(),
        Some("https://old.example.org/caf%C3%A9/feed.xml")
    );
    assert_eq!(target(b"/caf\xe9/feed.xml"), None, "Latin-1 isn't guessed at");
}

#[tokio::test]
async fn the_public_resolver_drops_a_private_answer() {
    for private in ["169.254.169.254", "fd12::1"] {
        let system: Vec<SocketAddr> = tokio::net::lookup_host((private, 0)).await.unwrap().collect();
        assert!(
            system.iter().all(|address| !is_public(address.ip())),
            "{private}: {system:?}"
        );

        let resolved = PublicResolver.resolve(private.parse().unwrap()).await;

        assert!(resolved.is_err(), "{private}");
    }
}

#[laravel::test]
async fn the_feed_client_never_connects_to_a_name_that_resolves_to_loopback(_app: Application) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();

    let sent = feed_client().get(format!("http://localhost:{port}/feed.xml")).await;

    assert!(sent.is_err(), "{sent:?}");
    let accepted = listener.accept();
    assert!(
        accepted
            .as_ref()
            .is_err_and(|error| error.kind() == ErrorKind::WouldBlock),
        "the listener on 127.0.0.1:{port} saw a connection: {accepted:?}"
    );
}

#[laravel::test]
async fn icon_fetches_never_connect_to_a_name_that_resolves_to_loopback(_app: Application) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();

    let image = get_image(&url(&format!("http://localhost:{port}/favicon.ico")), TIME_LEFT).await;
    let page = get_page(&url(&format!("http://localhost:{port}/")), TIME_LEFT).await;

    assert_eq!(image.unwrap_err().kind, FailureKind::Unreachable);
    assert_eq!(page.unwrap_err().kind, FailureKind::Unreachable);
    let accepted = listener.accept();
    assert!(
        accepted
            .as_ref()
            .is_err_and(|error| error.kind() == ErrorKind::WouldBlock),
        "the listener on 127.0.0.1:{port} saw a connection: {accepted:?}"
    );
}

#[laravel::test]
async fn the_feed_client_answers_a_redirect_without_following_it(_app: Application) {
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    target.set_nonblocking(true).unwrap();
    let location = format!("http://{}/feed.xml", target.local_addr().unwrap());
    let redirecting = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/feed.xml", redirecting.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut connection, _) = redirecting.accept().unwrap();
        let _ = connection.read(&mut [0; 4096]);
        write!(
            connection,
            "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\n\r\n"
        )
        .unwrap();
    });

    let response = feed_client().get(url).timeout(5.seconds()).await;

    let accepted = target.accept();
    assert!(
        accepted
            .as_ref()
            .is_err_and(|error| error.kind() == ErrorKind::WouldBlock),
        "the redirect's target saw a connection: {accepted:?}"
    );
    assert_eq!(response.unwrap().status(), StatusCode::FOUND);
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
                "https://new.example.org/blog/other",
                Some("https://new.example.org/blog/other")
            ),
            ("x", Some("https://new.example.org/blog/post")),
        ],
        "links and link-keyed entries resolve against the URL that answered"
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

    let sneaky = reload(&sneaky).await;
    assert_eq!(sneaky.failure_count, 1);
    assert_eq!(
        sneaky.last_error.as_deref(),
        Some("the URL isn't a public http or https URL")
    );
    assert_eq!(sneaky.failure_kind, Some(FailureKind::PrivateHost));

    let looping = reload(&looping).await;
    assert_eq!(looping.last_error.as_deref(), Some("the server answered 307"));
    assert_eq!(looping.failure_kind, Some(FailureKind::Status(307)));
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
    let huge_body = "x".repeat(10 * 1024 * 1024 + 1);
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
    assert_eq!(huge.failure_kind, Some(FailureKind::TooLarge));

    Ok(())
}

const TIME_LEFT: SignedDuration = SignedDuration::from_secs(30);

fn url(url: &str) -> Url {
    Url::parse(url).unwrap()
}

#[laravel::test]
async fn icon_fetches_follow_redirects_only_to_public_addresses(_app: Application) {
    let http = client::fake()
        .with(
            "sneaky.example.org/*",
            client::response()
                .status(302)
                .header("location", "http://127.0.0.1/favicon.ico"),
        )
        .with("127.0.0.1/*", "icon")
        .with("loop.example.org/*", |request: &Request| {
            let hop: u32 = request.url().rsplit('/').next().unwrap().parse().unwrap();
            client::response()
                .status(307)
                .header("location", &format!("/{}", hop + 1))
        })
        .prevent_stray_requests();

    let image = get_image(&url("https://sneaky.example.org/favicon.ico"), TIME_LEFT).await;
    let page = get_page(&url("https://sneaky.example.org/"), TIME_LEFT).await;
    let looping = get_image(&url("https://loop.example.org/0"), TIME_LEFT).await;

    http.assert_not_sent(|request| request.url().contains("127.0.0.1"));
    assert_eq!(image.unwrap_err().kind, FailureKind::PrivateHost);
    assert_eq!(page.unwrap_err().kind, FailureKind::PrivateHost);
    assert_eq!(looping.unwrap_err().kind, FailureKind::Status(307));
    assert_eq!(
        http.sent()
            .iter()
            .filter(|request| request.url().contains("loop.example.org"))
            .count(),
        6
    );
}

#[laravel::test]
async fn fetches_log_the_hosts_they_ask_and_no_path_at_any_hop(_app: Application) {
    let _http = client::fake()
        .with(
            "feeds.example.org/*",
            client::response()
                .status(302)
                .header("location", "https://cdn.example.org/second-token/icon.png"),
        )
        .with("cdn.example.org/*", "an answer")
        .with("down.example.org/*", client::failed_connection())
        .prevent_stray_requests();
    let validators = Validators {
        etag: None,
        last_modified: None,
    };
    let logged = logged(tracing::Level::DEBUG);

    let feed = fetch(&url("https://feeds.example.org/first-token/feed.xml"), &validators).await;
    let image = get_image(&url("https://feeds.example.org/first-token/icon.png"), TIME_LEFT).await;
    let down = get_image(&url("https://down.example.org/third-token/icon.png"), TIME_LEFT).await;

    assert!(feed.is_ok() && image.is_ok() && down.is_err());
    let written = logged.text();
    for host in ["feeds.example.org", "cdn.example.org", "down.example.org"] {
        assert!(written.contains(host), "{host}: {written}");
    }
    assert!(!written.contains("token"), "{written}");
}

#[laravel::test]
async fn icon_fetches_send_no_userinfo_or_fragment_at_any_hop(_app: Application) {
    let http = client::fake()
        .with(
            "example.org/*",
            client::response()
                .status(302)
                .header("location", "https://admin:secret@cdn.example.net/icon.png#large"),
        )
        .with("cdn.example.net/*", "icon")
        .with("site.example.com/*", "<html></html>")
        .prevent_stray_requests();

    get_image(&url("https://user:pw@example.org/favicon.ico#top"), TIME_LEFT)
        .await
        .unwrap();
    get_page(&url("https://user:pw@site.example.com/#top"), TIME_LEFT)
        .await
        .unwrap();

    let sent = http.sent();
    let urls: Vec<&str> = sent.iter().map(Request::url).collect();
    assert_eq!(
        urls,
        [
            "https://example.org/favicon.ico",
            "https://cdn.example.net/icon.png",
            "https://site.example.com/"
        ]
    );
    assert!(sent.iter().all(|request| request.header("authorization").is_none()));
}

#[laravel::test]
async fn icon_fetches_identify_offprint_and_ask_for_images_or_html(_app: Application) {
    let http = client::fake()
        .with("icons.example.org/*", "icon")
        .with("site.example.org/*", "<html></html>")
        .prevent_stray_requests();

    get_image(&url("https://icons.example.org/favicon.ico"), TIME_LEFT)
        .await
        .unwrap();
    get_page(&url("https://site.example.org/"), TIME_LEFT).await.unwrap();

    let user_agent = Some(concat!("offprint/", env!("CARGO_PKG_VERSION")));
    http.assert_sent(|request| {
        request.url().contains("icons.example.org")
            && request.header("user-agent") == user_agent
            && request.header("accept").is_some_and(|accept| {
                accept.starts_with("image/") && !accept.contains("image/avif") && !accept.contains("image/svg+xml")
            })
    });
    http.assert_sent(|request| {
        request.url().contains("site.example.org")
            && request.header("user-agent") == user_agent
            && request
                .header("accept")
                .is_some_and(|accept| accept.starts_with("text/html"))
    });
}

#[laravel::test]
async fn a_feed_of_exactly_ten_mebibytes_is_read_whole(_app: Application) {
    let _http = client::fake()
        .with("fits.example.org/*", "x".repeat(10 * 1024 * 1024))
        .prevent_stray_requests();
    let validators = Validators {
        etag: None,
        last_modified: None,
    };

    let fits = fetch(&url("https://fits.example.org/feed.xml"), &validators).await;

    let Fetched::Feed { body, .. } = fits.unwrap() else {
        panic!("a 200 read as a 304")
    };
    assert_eq!(body.len(), 10 * 1024 * 1024);
}

#[laravel::test]
async fn icon_images_are_refused_over_two_mebibytes(_app: Application) {
    let _http = client::fake()
        .with("fits.example.org/*", "x".repeat(2 * 1024 * 1024))
        .with("huge.example.org/*", "x".repeat(2 * 1024 * 1024 + 1))
        .prevent_stray_requests();

    let fits = get_image(&url("https://fits.example.org/favicon.ico"), TIME_LEFT).await;
    let huge = get_image(&url("https://huge.example.org/favicon.ico"), TIME_LEFT).await;

    assert_eq!(fits.unwrap().len(), 2 * 1024 * 1024);
    let huge = huge.unwrap_err();
    assert_eq!(huge.kind, FailureKind::TooLarge);
    assert_eq!(huge.reason, "the response is larger than 2 MiB");
}

#[laravel::test]
async fn site_pages_are_cut_at_512_kibibytes(_app: Application) {
    let body = format!("<p>{}</p>\n", "x".repeat(993)).repeat(600);
    let _http = client::fake()
        .with("site.example.org/*", body.as_str())
        .prevent_stray_requests();

    let page = get_page(&url("https://site.example.org/"), TIME_LEFT).await.unwrap();

    assert_eq!(page.body, &body.as_bytes()[..512 * 1024]);
}

#[laravel::test]
async fn a_site_page_says_which_url_answered_or_fails_with_its_status(_app: Application) {
    let _http = client::fake()
        .with(
            "old.example.org/*",
            client::response()
                .status(301)
                .header("location", "https://www.example.org/home"),
        )
        .with("www.example.org/*", "<html></html>")
        .with(
            "moved.example.org/*",
            client::response()
                .status(302)
                .header("location", "https://lost.example.org/page"),
        )
        .with("lost.example.org/*", client::response().status(404).body("not here"))
        .prevent_stray_requests();

    let found = get_page(&url("https://old.example.org/"), TIME_LEFT).await.unwrap();
    let missing = get_page(&url("https://moved.example.org/"), TIME_LEFT).await;

    assert_eq!(found.fetched_from.as_str(), "https://www.example.org/home");
    assert_eq!(found.body, b"<html></html>");
    assert_eq!(missing.unwrap_err().kind, FailureKind::Status(404));
}
