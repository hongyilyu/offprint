//! Requests to the publishers of user-supplied feeds, for the feeds, their site pages and their icons,
//! which may reach only public addresses.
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
const FEED_ACCEPT: &str = "application/rss+xml, application/atom+xml, application/feed+json, application/json;q=0.9, \
                           application/xml;q=0.9, text/xml;q=0.9, */*;q=0.8";
const MAX_IMAGE_BYTES: usize = 2 * 1024 * 1024;
const MAX_PAGE_BYTES: usize = 512 * 1024;
const IMAGE_ACCEPT: &str =
    "image/webp, image/png, image/jpeg, image/x-icon, image/vnd.microsoft.icon, image/*;q=0.8, */*;q=0.5";
const PAGE_ACCEPT: &str = "text/html, application/xhtml+xml;q=0.9, */*;q=0.8";

/// The validators of a stored response, sent back so an unchanged feed answers `304`.
#[derive(Debug)]
pub struct Validators {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

#[derive(Debug)]
pub enum Fetched {
    /// A `304`, so the validators it was asked with still hold.
    NotModified,
    Feed {
        body: Vec<u8>,
        /// The URL that answered, after redirects, which relative links resolve against.
        fetched_from: Url,
        validators: Validators,
    },
}

/// A site page that answered 2xx.
#[derive(Debug)]
pub struct Page {
    /// The URL that answered, after redirects.
    pub fetched_from: Url,
    /// The page's first 512 KiB.
    pub body: Vec<u8>,
}

/// What a request asks for at every hop.
#[derive(Clone, Copy)]
enum Ask<'a> {
    Feed(&'a Validators),
    /// An icon or a site page, with this `Accept`. Its URL may come from a publisher or from the
    /// subscriber's feed URL, so it's sent without userinfo, and so without a credential.
    Anonymous(&'static str),
}

/// Check what can be known about a URL without resolving it: an `http` or `https` scheme, and a host
/// that is a name, whose addresses `PublicResolver` checks, or a public IP literal.
pub fn check(url: &Url) -> Result<(), FailureKind> {
    let public = matches!(url.scheme(), "http" | "https")
        && match url.host() {
            Some(Host::Domain(_)) => true,
            Some(Host::Ipv4(ip)) => is_public(IpAddr::V4(ip)),
            Some(Host::Ipv6(ip)) => is_public(IpAddr::V6(ip)),
            None => false,
        };

    if public { Ok(()) } else { Err(FailureKind::PrivateHost) }
}

/// Whether an address is public unicast, so a fetch here may connect to it.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

/// Fetch a feed, following redirects, with its body size limited after decompression and its time
/// limited overall.
pub async fn fetch(url: &Url, validators: &Validators) -> Result<Fetched, Failure> {
    within(FETCH_TIMEOUT, async {
        let (response, fetched_from) = follow(url.clone(), Ask::Feed(validators)).await?;
        let status = response.status();
        if status == StatusCode::NOT_MODIFIED {
            return Ok(Fetched::NotModified);
        }
        if !status.is_success() {
            return Err(Failure::of(FailureKind::Status(status.as_u16())));
        }

        let validators = Validators {
            etag: response.header("etag").map(str::to_owned),
            last_modified: response.header("last-modified").map(str::to_owned),
        };
        let body = read_capped(response, MAX_BODY_BYTES).await?;

        Ok(Fetched::Feed {
            body,
            fetched_from,
            validators,
        })
    })
    .await
}

/// Fetch an icon image, following redirects, refused over 2 MiB after decompression, and given up
/// after `time_left` or the guard's own limit, whichever is shorter.
pub async fn get_image(url: &Url, time_left: SignedDuration) -> Result<Vec<u8>, Failure> {
    within(time_left, async {
        let (response, _) = follow(url.clone(), Ask::Anonymous(IMAGE_ACCEPT)).await?;
        let status = response.status();
        if !status.is_success() {
            return Err(Failure::of(FailureKind::Status(status.as_u16())));
        }

        read_capped(response, MAX_IMAGE_BYTES).await
    })
    .await
}

/// Fetch a site page, following redirects, cut at 512 KiB, and given up after `time_left` or the
/// guard's own limit, whichever is shorter.
pub async fn get_page(url: &Url, time_left: SignedDuration) -> Result<Page, Failure> {
    within(time_left, async {
        let (response, fetched_from) = follow(url.clone(), Ask::Anonymous(PAGE_ACCEPT)).await?;
        let status = response.status();
        if !status.is_success() {
            return Err(Failure::of(FailureKind::Status(status.as_u16())));
        }

        let body = read_start(response, MAX_PAGE_BYTES).await?;

        Ok(Page { fetched_from, body })
    })
    .await
}

async fn within<T>(time_left: SignedDuration, fetch: impl Future<Output = Result<T, Failure>>) -> Result<T, Failure> {
    task::timeout(time_left.clamp(SignedDuration::ZERO, FETCH_TIMEOUT), fetch)
        .await
        .unwrap_or_else(|_| Err(Failure::of(FailureKind::TimedOut)))
}

/// Send `ask` to `url`, and on to each redirect's target, up to `MAX_REDIRECTS`, checking every hop
/// before it's sent. Returns the first answer that isn't a redirect it follows, with the URL that
/// gave it.
async fn follow(mut url: Url, ask: Ask<'_>) -> Result<(client::StreamedResponse, Url), Failure> {
    let mut redirects = 0;
    loop {
        if let Ask::Anonymous(_) = ask {
            // Each fails only for a URL whose scheme isn't http or https, which `check` refuses.
            let _ = url.set_username("");
            let _ = url.set_password(None);
            url.set_fragment(None);
        }
        check(&url).map_err(Failure::of)?;

        // A feed, page or icon URL can hold a token in its path, which the client's log lines and errors
        // would otherwise keep.
        let request = feed_client().get(url.as_str()).redact_url();
        let request = match ask {
            Ask::Feed(validators) => {
                let mut request = request.accept(FEED_ACCEPT);
                if let Some(etag) = &validators.etag {
                    request = request.header("if-none-match", etag);
                }
                if let Some(last_modified) = &validators.last_modified {
                    request = request.header("if-modified-since", last_modified);
                }
                request
            }
            Ask::Anonymous(accept) => request.accept(accept),
        };
        let response = request.stream().await.map_err(network)?;

        let status = response.status();
        if status.is_redirection()
            && status != StatusCode::NOT_MODIFIED
            && redirects < MAX_REDIRECTS
            && let Some(next) = response
                .headers()
                .get("location")
                .and_then(|location| redirect_target(&url, location.as_bytes()))
        {
            url = next;
            redirects += 1;
            continue;
        }

        return Ok((response, url));
    }
}

/// Where a `Location` sends a request for `url`. Some publishers send a path's non-ASCII characters
/// as UTF-8 rather than percent-encoded, so it's read as UTF-8, and the joined URL encodes them.
pub fn redirect_target(url: &Url, location: &[u8]) -> Option<Url> {
    url.join(std::str::from_utf8(location).ok()?).ok()
}

async fn read_capped(response: client::StreamedResponse, max: usize) -> Result<Vec<u8>, Failure> {
    let body = read_start(response, max + 1).await?;
    if body.len() > max {
        return Err(Failure {
            kind: FailureKind::TooLarge,
            reason: format!("the response is larger than {} MiB", max >> 20),
        });
    }

    Ok(body)
}

async fn read_start(response: client::StreamedResponse, max: usize) -> Result<Vec<u8>, Failure> {
    let mut body = Vec::new();
    let mut chunks = response.chunks();
    while body.len() < max
        && let Some(chunk) = chunks.try_next().await.map_err(network)?
    {
        body.extend_from_slice(&chunk[..chunk.len().min(max - body.len())]);
    }

    Ok(body)
}

/// The client every fetch here uses: no redirects of its own (each hop is checked here), no proxy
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

/// Global unicast (2000::/3) outside its special-purpose blocks.
fn is_public_v6(ip: Ipv6Addr) -> bool {
    const BLOCKED: [(u128, u8); 4] = [
        (0x2001_0000 << 96, 23), // IETF protocol assignments, Teredo, benchmarking
        (0x2001_0db8 << 96, 32), // documentation
        (0x2002 << 112, 16),     // 6to4
        (0x3fff << 112, 20),     // documentation
    ];

    let bits = u128::from(ip);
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
