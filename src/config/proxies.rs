use std::net::IpAddr;
use std::str::FromStr;

use ipnet::IpNet;
use laravel::config::Section;

/// The proxies whose `X-Forwarded-For`, `X-Forwarded-Proto` and `X-Forwarded-Host` the server believes, so
/// `request.ip()` and the sign-in rate limits keyed on it see the client's address rather than the proxy's, and
/// the redirects the server builds keep the scheme and host the client asked for.
#[derive(Clone, Section)]
pub struct Proxies {
    /// Addresses or networks such as `10.0.0.0/8`, or `*` for whichever proxy calls the server, as on
    /// Railway, whose edge is the only public way in. Unset trusts none, since a client that reaches the server
    /// directly could otherwise choose the address its sign-in attempts are counted against.
    #[env("TRUSTED_PROXIES")]
    pub trusted: TrustedProxies,
}

/// A comma-separated list of proxies, each checked as `trust_proxies` checks it, so a mistyped one stops
/// startup with the other configuration problems instead of a panic.
#[derive(Clone, Default)]
pub struct TrustedProxies(pub Vec<String>);

impl FromStr for TrustedProxies {
    type Err = String;

    fn from_str(list: &str) -> Result<Self, String> {
        let proxies: Vec<String> = list
            .split(',')
            .map(str::trim)
            .filter(|proxy| !proxy.is_empty())
            .map(str::to_owned)
            .collect();

        match proxies.iter().find(|proxy| !is_proxy(proxy)) {
            Some(invalid) => Err(format!(
                "`{invalid}` isn't `*`, an IP address or a network such as `10.0.0.0/8`"
            )),
            None => Ok(Self(proxies)),
        }
    }
}

fn is_proxy(proxy: &str) -> bool {
    proxy == "*" || IpNet::from_str(proxy).is_ok() || IpAddr::from_str(proxy).is_ok()
}
