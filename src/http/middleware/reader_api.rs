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
pub async fn reader_api_responses(request: Request, next: Next) -> Response {
    let Some(area) = Area::of(&request) else {
        return next.run(request).await;
    };
    let auth_token = google_login_token(&request).map(str::to_owned);

    let response = next.run(request).await;
    let mut response = match response.status() {
        StatusCode::UNAUTHORIZED => unauthorized(),
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => match area {
            Area::SignIn => bad_request(),
            Area::Reader => missing_route(auth_token.as_deref()).await,
        },
        status if status.is_client_error() || status.is_server_error() => plain_error(response),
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

    response.with_headers([(
        "content-security-policy",
        "default-src 'none'; frame-ancestors 'none'; sandbox",
    )])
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

/// A path under `/reader/api/` that no route serves: 400 for a signed-in client, as FreshRSS answers, and
/// the Google Reader 401 otherwise, since auth is checked first.
async fn missing_route(auth_token: Option<&str>) -> Response {
    let Some(token) = auth_token else {
        return unauthorized();
    };

    match app_passwords::user_for_token(token).await {
        Ok(Some(_)) => bad_request(),
        Ok(None) => unauthorized(),
        Err(error) => {
            laravel::report(error);
            plain_error(StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
    }
}

/// An error as FreshRSS answers one, `<reason>!` in plain text, in place of the framework's error page.
/// Only the body and its headers change, so headers such as a rate limit's `Retry-After` and the
/// framework's record of the error stay.
fn plain_error(mut response: Response) -> Response {
    let body = format!("{}!", response.status().canonical_reason().unwrap_or("Error"));
    let headers = response.headers_mut();
    for name in [
        header::CONTENT_LENGTH,
        header::CONTENT_ENCODING,
        header::CONTENT_RANGE,
        header::TRANSFER_ENCODING,
    ] {
        headers.remove(name);
    }
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/plain; charset=UTF-8"),
    );
    *response.body_mut() = body.into();

    response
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
