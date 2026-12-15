use laravel::config::Section;

/// The proxies whose `X-Forwarded-For`, `X-Forwarded-Proto` and `X-Forwarded-Host` the server believes, so
/// `request.ip()` and the sign-in rate limits keyed on it see the client's address rather than the proxy's, and
/// the redirects the server builds keep the scheme and host the client asked for.
#[derive(Clone, Section)]
pub struct Proxies {
    /// Addresses or networks such as `10.0.0.0/8`, or `*` for whichever proxy calls the server, as on
    /// Railway, whose edge is the only public way in. Unset trusts none, since a client that reaches the server
    /// directly could otherwise choose the address its sign-in attempts are counted against.
    #[env("TRUSTED_PROXIES", separator = ",")]
    pub trusted: Vec<String>,
}
