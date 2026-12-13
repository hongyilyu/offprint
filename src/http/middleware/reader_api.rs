use laravel::axum::extract::OriginalUri;
use laravel::axum::http::Uri;
use laravel::http::{Next, header, middleware};
use laravel::prelude::*;

use crate::actions::app_passwords;
use crate::http::guards::google_login_token;
use crate::http::reader_api::{Form, accepts_action_token, bad_request, text};

/// Give every response to `/accounts/ClientLogin` and under `/reader/api/` the Reader API's shapes: the
/// Google Reader 401, a UTF-8 charset on JSON, and a policy that keeps browsers from rendering it. The
/// framework's `SecurityHeaders` already sends `nosniff`.
///
/// It runs globally because the router answers a wrong method (405) itself, before any route's
/// middleware or guard, so this is the only place that sees that response.
#[middleware]
pub async fn reader_api_responses(request: Request, next: Next) -> laravel::Result<Response> {
    let Some(area) = Area::of(&request) else {
        return Ok(next.run(request).await);
    };
    let auth_token = google_login_token(&request).map(str::to_owned);

    let response = next.run(request).await;
    let mut response = match response.status() {
        StatusCode::UNAUTHORIZED => unauthorized(),
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => match area {
            Area::SignIn => bad_request(),
            Area::Reader => match auth_token {
                Some(token) if app_passwords::user_for_token(&token).await?.is_some() => bad_request(),
                _ => unauthorized(),
            },
        },
        status if status.is_client_error() || status.is_server_error() => plain_error(&response),
        _ => response,
    };

    if response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|value| value == "application/json")
    {
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("application/json; charset=UTF-8"),
        );
    }

    Ok(response.with_headers([(
        "content-security-policy",
        "default-src 'none'; frame-ancestors 'none'; sandbox",
    )]))
}

/// The part of the Reader API a path is in: sign-in, which needs no token, or the authenticated API.
enum Area {
    SignIn,
    Reader,
}

impl Area {
    /// Matched with `resembles`, which ignores trailing slashes as routing does: `request.path()` is the path
    /// as the client sent it, so `/accounts/ClientLogin/` reaches ClientLogin with its slash still there.
    fn of(request: &Request) -> Option<Self> {
        if request.resembles("accounts/ClientLogin") {
            Some(Self::SignIn)
        } else if request.resembles("reader/api") || request.resembles("reader/api/*") {
            Some(Self::Reader)
        } else {
            None
        }
    }
}

/// An error as FreshRSS answers one, `<reason>!` in plain text, in place of the framework's error page,
/// keeping headers such as a rate limit's `Retry-After`.
fn plain_error(response: &Response) -> Response {
    let status = response.status();
    let mut plain = text(status, format!("{}!", status.canonical_reason().unwrap_or("Error")));
    for (name, value) in response.headers() {
        if name != header::CONTENT_TYPE && name != header::CONTENT_LENGTH {
            plain.headers_mut().append(name, value.clone());
        }
    }

    plain
}

fn unauthorized() -> Response {
    text(StatusCode::UNAUTHORIZED, "Unauthorized!")
        .with_headers([("google-bad-token", "true"), ("x-reader-google-bad-token", "true")])
}

/// Turn a write away with the Google Reader 401 when it sends a `T` other than the one `/token` issued.
#[middleware]
pub async fn require_action_token(mut request: Request, next: Next) -> laravel::Result<Response> {
    request.load_input().await?;
    let form = Form::of(&request);
    let auth_token = google_login_token(&request).or_abort(401)?;

    if !accepts_action_token(form.first("T"), auth_token) {
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    }

    Ok(next.run(request).await)
}

/// Route `//reader/api/0/..` like `/reader/api/0/..`, since Newsboat joins a base URL ending in `/` with `/`...
///
/// It rewrites the `OriginalUri` too, because the router inserts that before global middleware runs and
/// `Request::path` reads it, so later layers would otherwise still see the `//` path.
#[middleware]
pub async fn collapse_leading_slashes(request: Request, next: Next) -> Response {
    if !request.path().starts_with("//") {
        return next.run(request).await;
    }

    let mut request = request.into_http();
    let path_and_query = request
        .uri()
        .path_and_query()
        .expect("a path starting with // is present");
    let uri: Uri = format!("/{}", path_and_query.as_str().trim_start_matches('/'))
        .parse()
        .expect("dropping leading slashes keeps a valid path and query valid");
    request.extensions_mut().insert(OriginalUri(uri.clone()));
    *request.uri_mut() = uri;

    next.run(Request::from_http(request)).await
}
