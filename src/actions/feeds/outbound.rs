//! Requests to the publishers of user-supplied feed URLs, which may reach only public addresses.
//!
//! Every hop is checked twice: its URL before it's sent, which covers IP-literal hosts that skip DNS,
//! and every address its host name resolves to when the transport connects, so a name that resolves
//! to a private address, at first or after rebinding, is never connected to.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::LazyLock;

use laravel::http::client::reqwest::dns::{Addrs, Name, Resolve, Resolving};
use laravel::http::client::{self, Client, reqwest};
use laravel::prelude::*;
use laravel::stream::TryStreamExt;
use laravel::task;
use laravel::time::SignedDuration;
use url::{Host, Url};

use crate::models::FailureKind;

pub const MAX_REDIRECTS: usize = 5;
pub const MAX_BODY_BYTES: usize = 10 * 1024 * 1024;
const FETCH_TIMEOUT: SignedDuration = SignedDuration::from_secs(30);
const ACCEPT: &str = "application/rss+xml, application/atom+xml, application/feed+json, application/json;q=0.9, \
                      application/xml;q=0.9, text/xml;q=0.9, */*;q=0.8";

/// Host names that never name a public host: loopback, link-local multicast DNS, private use, and
/// names reserved for documentation and testing (RFC 6761, RFC 6762, RFC 8375).
const PRIVATE_NAMES: [&str; 7] = [
    "localhost",
    "local",
    "internal",
    "home.arpa",
    "invalid",
    "test",
    "example",
];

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

#[derive(Debug)]
pub enum FetchError {
    InvalidUrl,
    Blocked(Blocked),
    TooManyRedirects,
    Status(u16),
    TooLarge,
    TimedOut,
    Network(String),
}

/// Why a URL may not be fetched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    Scheme,
    PrivateHost,
}

/// Check what can be known about a URL without resolving it: an `http` or `https` scheme, and a host
/// that isn't a private name or a non-public IP literal.
pub fn check(url: &Url) -> Result<(), Blocked> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(Blocked::Scheme);
    }

    let public = match url.host() {
        Some(Host::Domain(name)) => !is_private_name(name),
        Some(Host::Ipv4(ip)) => is_public(IpAddr::V4(ip)),
        Some(Host::Ipv6(ip)) => is_public(IpAddr::V6(ip)),
        None => false,
    };

    if public { Ok(()) } else { Err(Blocked::PrivateHost) }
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
pub async fn fetch(url: &Url, validators: &Validators) -> Result<Fetched, FetchError> {
    task::timeout(FETCH_TIMEOUT, follow(url.clone(), validators))
        .await
        .unwrap_or(Err(FetchError::TimedOut))
}

async fn follow(mut url: Url, validators: &Validators) -> Result<Fetched, FetchError> {
    for _ in 0..=MAX_REDIRECTS {
        check(&url).map_err(FetchError::Blocked)?;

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
        if status.is_redirection() {
            let location = response.header("location").ok_or(FetchError::Status(status.as_u16()))?;
            url = url.join(location).map_err(|_| FetchError::InvalidUrl)?;
            continue;
        }
        if !status.is_success() {
            return Err(FetchError::Status(status.as_u16()));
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

    Err(FetchError::TooManyRedirects)
}

/// The `charset` parameter of a `Content-Type`, such as `ISO-8859-1` in `text/xml; charset="ISO-8859-1"`,
/// when it's a name of visible ASCII characters, as every charset's is.
fn charset(content_type: &str) -> Option<&str> {
    content_type
        .split(';')
        .skip(1)
        .filter_map(|parameter| parameter.split_once('='))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("charset"))
        .map(|(_, value)| value.trim().trim_matches('"'))
        .filter(|name| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_graphic()))
}

async fn read_capped(response: client::StreamedResponse) -> Result<Vec<u8>, FetchError> {
    let declared = response
        .header("content-length")
        .and_then(|length| length.parse::<usize>().ok());
    if declared.is_some_and(|length| length > MAX_BODY_BYTES) {
        return Err(FetchError::TooLarge);
    }

    let mut body = Vec::new();
    let mut chunks = response.chunks();
    while let Some(chunk) = chunks.try_next().await.map_err(network)? {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            return Err(FetchError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }

    Ok(body)
}

/// The client every feed fetch uses: no redirects of its own (each hop is checked here), no proxy
/// from the environment, no transport retries, and only public addresses from DNS.
pub fn feed_client() -> &'static Client {
    static CLIENT: LazyLock<Client> = LazyLock::new(|| {
        Client::new()
            .user_agent(concat!("offprint/", env!("CARGO_PKG_VERSION")))
            .configure_transport(|transport| {
                transport
                    .redirect(reqwest::redirect::Policy::none())
                    .retry(reqwest::retry::never())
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
/// IPv4 mapping or NAT64 that is itself public.
fn is_public_v6(ip: Ipv6Addr) -> bool {
    const BLOCKED: [(u128, u8); 4] = [
        (0x2001_0000 << 96, 23), // IETF protocol assignments, Teredo, benchmarking
        (0x2001_0db8 << 96, 32), // documentation
        (0x2002 << 112, 16),     // 6to4
        (0x3fff << 112, 20),     // documentation
    ];
    const NAT64: u128 = 0x0064_ff9b << 96;

    if let Some(ip) = ip.to_ipv4_mapped() {
        return is_public_v4(ip);
    }

    let bits = u128::from(ip);
    if bits >> 32 == NAT64 >> 32 {
        return is_public_v4(Ipv4Addr::from(bits as u32));
    }

    bits >> 125 == 1
        && !BLOCKED
            .iter()
            .any(|(network, prefix)| bits >> (128 - prefix) == network >> (128 - prefix))
}

fn network(error: client::Error) -> FetchError {
    match error {
        client::Error::Connection(error) if error.is_timeout() => FetchError::TimedOut,
        error => FetchError::Network(error.to_string()),
    }
}

impl FetchError {
    /// The kind of failure a reader is told about, which a new variant has to choose here.
    pub fn kind(&self) -> FailureKind {
        match self {
            Self::InvalidUrl => FailureKind::InvalidUrl,
            Self::Blocked(Blocked::Scheme) => FailureKind::NotHttp,
            Self::Blocked(Blocked::PrivateHost) => FailureKind::PrivateHost,
            Self::TooManyRedirects => FailureKind::TooManyRedirects,
            Self::Status(status) => FailureKind::Status(*status),
            Self::TooLarge => FailureKind::TooLarge,
            Self::TimedOut => FailureKind::TimedOut,
            Self::Network(_) => FailureKind::Unreachable,
        }
    }
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl => f.write_str("the feed URL isn't a valid URL"),
            Self::Blocked(Blocked::Scheme) => f.write_str("only http and https URLs are fetched"),
            Self::Blocked(Blocked::PrivateHost) => f.write_str("the host isn't a public address"),
            Self::TooManyRedirects => write!(f, "more than {MAX_REDIRECTS} redirects"),
            Self::Status(status) => write!(f, "the server answered {status}"),
            Self::TooLarge => write!(f, "the response is larger than {} MiB", MAX_BODY_BYTES / 1024 / 1024),
            Self::TimedOut => f.write_str("the server took too long to answer"),
            Self::Network(error) => f.write_str(error),
        }
    }
}
