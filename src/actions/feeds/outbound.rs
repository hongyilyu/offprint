//! Requests to the publishers of user-supplied feed URLs, which may reach only public addresses.
//!
//! Every hop is checked twice: its URL before it's sent, which covers IP-literal hosts that skip DNS,
//! and every address its host name resolves to when the transport connects, so a name that resolves
//! to a private address, at first or after rebinding, is never connected to.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::LazyLock;

use laravel::http::client::reqwest::dns::{Addrs, Name, Resolve, Resolving};
use laravel::http::client::{self, Client, reqwest};
use laravel::prelude::*;
use laravel::stream::TryStreamExt;
use laravel::task;
use laravel::time::SignedDuration;
use url::{Host, Url};

use super::Failure;
use crate::models::FailureKind;

const MAX_REDIRECTS: usize = 5;
pub const MAX_BODY_BYTES: usize = 10 * 1024 * 1024;
const FETCH_TIMEOUT: SignedDuration = SignedDuration::from_secs(30);
const ACCEPT: &str = "application/rss+xml, application/atom+xml, application/feed+json, application/json;q=0.9, \
                      application/xml;q=0.9, text/xml;q=0.9, */*;q=0.8";

/// Host names that never name a public host: loopback, link-local multicast DNS, private use, and
/// names reserved for documentation and testing (RFC 6761, RFC 6762, RFC 8375).
const PRIVATE_NAMES: [&str; 6] = ["localhost", "local", "internal", "home.arpa", "test", "example"];

/// The validators of a stored response, sent back so an unchanged feed answers `304`.
#[derive(Debug)]
pub struct Validators {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

#[derive(Debug)]
pub enum Fetched {
    /// A `304`, with the validators to keep: those it sent, or else the ones it was asked with.
    NotModified(Validators),
    Feed {
        body: Vec<u8>,
        /// The `charset` its `Content-Type` named, if any.
        charset: Option<String>,
        /// The URL that answered, after redirects, which relative links resolve against.
        fetched_from: Url,
        validators: Validators,
    },
}

/// Check what can be known about a URL without resolving it: an `http` or `https` scheme, and a host
/// that isn't a private name or a non-public IP literal.
pub fn check(url: &Url) -> Result<(), FailureKind> {
    let public = matches!(url.scheme(), "http" | "https")
        && match url.host() {
            Some(Host::Domain(name)) => !is_private_name(name),
            Some(Host::Ipv4(ip)) => is_public(IpAddr::V4(ip)),
            Some(Host::Ipv6(ip)) => is_public(IpAddr::V6(ip)),
            None => false,
        };

    if public { Ok(()) } else { Err(FailureKind::PrivateHost) }
}

/// Whether an address is public unicast, so a feed fetch may connect to it.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

/// Fetch a feed, following redirects, with its body size limited after decompression and its time
/// limited overall.
pub async fn fetch(url: &Url, validators: &Validators) -> Result<Fetched, Failure> {
    task::timeout(FETCH_TIMEOUT, follow(url.clone(), validators))
        .await
        .unwrap_or_else(|_| Err(Failure::of(FailureKind::TimedOut)))
}

async fn follow(mut url: Url, validators: &Validators) -> Result<Fetched, Failure> {
    let mut redirects = 0;
    loop {
        check(&url).map_err(Failure::of)?;

        let mut request = feed_client().get(url.as_str()).accept(ACCEPT);
        if let Some(etag) = &validators.etag {
            request = request.header("if-none-match", etag);
        }
        if let Some(last_modified) = &validators.last_modified {
            request = request.header("if-modified-since", last_modified);
        }
        let response = request.stream().await.map_err(network)?;

        let status = response.status();
        if status == StatusCode::NOT_MODIFIED {
            return Ok(Fetched::NotModified(Validators {
                etag: response
                    .header("etag")
                    .map(str::to_owned)
                    .or_else(|| validators.etag.clone()),
                last_modified: response
                    .header("last-modified")
                    .map(str::to_owned)
                    .or_else(|| validators.last_modified.clone()),
            }));
        }
        if status.is_redirection()
            && redirects < MAX_REDIRECTS
            && let Some(next) = response.header("location").and_then(|location| url.join(location).ok())
        {
            url = next;
            redirects += 1;
            continue;
        }
        if !status.is_success() {
            return Err(Failure::of(FailureKind::Status(status.as_u16())));
        }

        let validators = Validators {
            etag: response.header("etag").map(str::to_owned),
            last_modified: response.header("last-modified").map(str::to_owned),
        };
        let charset = response.header("content-type").and_then(charset).map(str::to_owned);
        let body = read_capped(response).await?;

        return Ok(Fetched::Feed {
            body,
            charset,
            fetched_from: url,
            validators,
        });
    }
}

/// The `charset` parameter of a `Content-Type`, such as `ISO-8859-1` in `text/xml; charset="ISO-8859-1"`.
fn charset(content_type: &str) -> Option<&str> {
    content_type
        .split(';')
        .skip(1)
        .filter_map(|parameter| parameter.split_once('='))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("charset"))
        .map(|(_, value)| value.trim().trim_matches('"'))
}

async fn read_capped(response: client::StreamedResponse) -> Result<Vec<u8>, Failure> {
    let mut body = Vec::new();
    let mut chunks = response.chunks();
    while let Some(chunk) = chunks.try_next().await.map_err(network)? {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            return Err(Failure::of(FailureKind::TooLarge));
        }
        body.extend_from_slice(&chunk);
    }

    Ok(body)
}

/// The client every feed fetch uses: no redirects of its own (each hop is checked here), no proxy
/// from the environment, and only public addresses from DNS.
pub fn feed_client() -> &'static Client {
    static CLIENT: LazyLock<Client> = LazyLock::new(|| {
        Client::new()
            .user_agent(concat!("offprint/", env!("CARGO_PKG_VERSION")))
            .configure_transport(|transport| {
                transport
                    .redirect(reqwest::redirect::Policy::none())
                    .no_proxy()
                    .dns_resolver(PublicResolver)
            })
    });

    &CLIENT
}

/// Resolves a host name with the system resolver and keeps only its public addresses.
pub struct PublicResolver;

impl Resolve for PublicResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();

        Box::pin(async move {
            let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .filter(|address| is_public(address.ip()))
                .collect();
            if addresses.is_empty() {
                return Err(format!("`{host}` has no public address").into());
            }

            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

fn is_private_name(name: &str) -> bool {
    let name = name.trim_end_matches('.');

    PRIVATE_NAMES
        .iter()
        .any(|private| name == *private || name.strip_suffix(private).is_some_and(|prefix| prefix.ends_with('.')))
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    const BLOCKED: [(Ipv4Addr, u8); 15] = [
        (Ipv4Addr::new(0, 0, 0, 0), 8),       // this network
        (Ipv4Addr::new(10, 0, 0, 0), 8),      // private
        (Ipv4Addr::new(100, 64, 0, 0), 10),   // carrier-grade NAT
        (Ipv4Addr::new(127, 0, 0, 0), 8),     // loopback
        (Ipv4Addr::new(169, 254, 0, 0), 16),  // link-local
        (Ipv4Addr::new(172, 16, 0, 0), 12),   // private
        (Ipv4Addr::new(192, 0, 0, 0), 24),    // IETF protocol assignments
        (Ipv4Addr::new(192, 0, 2, 0), 24),    // documentation
        (Ipv4Addr::new(192, 88, 99, 0), 24),  // 6to4 relay anycast
        (Ipv4Addr::new(192, 168, 0, 0), 16),  // private
        (Ipv4Addr::new(198, 18, 0, 0), 15),   // benchmarking
        (Ipv4Addr::new(198, 51, 100, 0), 24), // documentation
        (Ipv4Addr::new(203, 0, 113, 0), 24),  // documentation
        (Ipv4Addr::new(224, 0, 0, 0), 4),     // multicast
        (Ipv4Addr::new(240, 0, 0, 0), 4),     // reserved, and broadcast
    ];

    let bits = u32::from(ip);
    !BLOCKED
        .iter()
        .any(|(network, prefix)| bits >> (32 - prefix) == u32::from(*network) >> (32 - prefix))
}

/// Global unicast (2000::/3) outside its special-purpose blocks, or an IPv4 address embedded by
/// NAT64 that is itself public.
fn is_public_v6(ip: Ipv6Addr) -> bool {
    const BLOCKED: [(u128, u8); 4] = [
        (0x2001_0000 << 96, 23), // IETF protocol assignments, Teredo, benchmarking
        (0x2001_0db8 << 96, 32), // documentation
        (0x2002 << 112, 16),     // 6to4
        (0x3fff << 112, 20),     // documentation
    ];
    const NAT64: u128 = 0x0064_ff9b << 96;

    let bits = u128::from(ip);
    if bits >> 32 == NAT64 >> 32 {
        return is_public_v4(Ipv4Addr::from(bits as u32));
    }

    bits >> 125 == 1
        && !BLOCKED
            .iter()
            .any(|(network, prefix)| bits >> (128 - prefix) == network >> (128 - prefix))
}

/// A transport error, before the response or while its body arrives, kept in the network's own words
/// unless it timed out.
fn network(error: client::Error) -> Failure {
    match error {
        client::Error::Connection(error) if error.is_timeout() => Failure::of(FailureKind::TimedOut),
        error => Failure {
            kind: FailureKind::Unreachable,
            reason: error.to_string(),
        },
    }
}
