use std::io::ErrorKind;
use std::net::{SocketAddr, TcpListener};

use app::actions::feeds::outbound::{Blocked, PublicResolver, check, feed_client, is_public};
use laravel::http::client::reqwest::dns::Resolve;
use laravel::testing::prelude::*;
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
        "::ffff:8.8.8.8",
        "64:ff9b::808:808",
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
        "64:ff9b::7f00:1",
        "64:ff9b::a9fe:a9fe",
        "64:ff9b:1::1",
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
        "https://localhost.example.org/feed",
        "https://mytest.org/feed",
    ] {
        assert_eq!(check(&Url::parse(allowed).unwrap()), Ok(()), "{allowed}");
    }

    for (blocked, why) in [
        ("ftp://example.org/feed.xml", Blocked::Scheme),
        ("file:///etc/passwd", Blocked::Scheme),
        ("javascript:alert(1)", Blocked::Scheme),
        ("http://localhost/feed", Blocked::PrivateHost),
        ("http://LOCALHOST./feed", Blocked::PrivateHost),
        ("http://api.localhost:8000/feed", Blocked::PrivateHost),
        ("http://printer.local/feed", Blocked::PrivateHost),
        ("http://router.home.arpa/feed", Blocked::PrivateHost),
        ("http://metadata.internal/feed", Blocked::PrivateHost),
        ("https://not-a-feed.invalid/", Blocked::PrivateHost),
        ("https://feed.test/", Blocked::PrivateHost),
        ("https://feeds.example/", Blocked::PrivateHost),
        ("http://127.0.0.1:8000/feed", Blocked::PrivateHost),
        ("http://2130706433/feed", Blocked::PrivateHost),
        ("http://0x7f.1/feed", Blocked::PrivateHost),
        ("http://169.254.169.254/latest/meta-data/", Blocked::PrivateHost),
        ("http://[::1]/feed", Blocked::PrivateHost),
        ("http://[::ffff:127.0.0.1]/feed", Blocked::PrivateHost),
        ("http://[fd00::1]/feed", Blocked::PrivateHost),
    ] {
        assert_eq!(check(&Url::parse(blocked).unwrap()), Err(why), "{blocked}");
    }
}

#[tokio::test]
async fn the_public_resolver_drops_every_loopback_address_of_a_name() {
    let system: Vec<SocketAddr> = tokio::net::lookup_host(("localhost", 0)).await.unwrap().collect();
    assert!(!system.is_empty() && system.iter().all(|address| address.ip().is_loopback()));

    let resolved = PublicResolver.resolve("localhost".parse().unwrap()).await;

    assert!(resolved.is_err());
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
