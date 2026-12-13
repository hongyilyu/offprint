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

/// Render an error inside the Reader API area as `plain_error` does. The framework renders an error raised
/// before a route's middleware, such as the `413` for a body over its `LimitBody`, after every global
/// middleware has run, so `reader_api_responses` sees only a placeholder it can't reshape...
pub fn reader_api_errors(response: Response, _error: &laravel::Error, request: &Request) -> Response {
    match Area::of(request) {
        Some(_) => plain_error(response),
        None => response,
    }
}

/// The part of the Reader API a path is in: sign-in, which needs no token, or the authenticated API.
enum Area {
    SignIn,
    Reader,
}

impl Area {
    /// Matched as routing matches, ignoring slashes at either end and treating a run of slashes as one:
    /// `request.path()` is the path as the client sent it, so `/accounts/ClientLogin/` reaches ClientLogin
    /// with its slash still there, and an error rendered outside the global middleware sees the path from
    /// before `collapse_slash_runs`...
    fn of(request: &Request) -> Option<Self> {
        let collapsed;
        let mut path = request.path();
        if path.contains("//") {
            collapsed = self::collapsed(request.uri());
            path = collapsed.path();
        }
        let path = path.trim_matches('/');

        if path == "accounts/ClientLogin" {
            Some(Self::SignIn)
        } else if path == "reader/api" || path.starts_with("reader/api/") {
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
    headers.remove(header::CONTENT_LENGTH);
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

/// Route a path with a run of slashes, such as `//reader/api/0/..` or `/reader/api/0//tag/list`, as if
/// each run were one slash, as the Reader API contract asks: Newsboat joins a base URL ending in `/` with
/// `/`. The query keeps its slashes, since a stream id in `s` may name a folder with `//` in it.
#[middleware]
pub async fn collapse_slash_runs(request: Request, next: Next) -> Response {
    if !request.path().contains("//") {
        return next.run(request).await;
    }

    let mut request = request.into_http();
    *request.uri_mut() = collapsed(request.uri());
    // `Request::path`, and so `resembles`, reads the URI as the client sent it...
    if let Some(OriginalUri(original)) = request.extensions_mut().get_mut::<OriginalUri>() {
        *original = collapsed(original);
    }

    next.run(Request::from_http(request)).await
}

fn collapsed(uri: &Uri) -> Uri {
    let mut path_and_query = String::new();
    for segment in uri.path().split('/').filter(|segment| !segment.is_empty()) {
        path_and_query.push('/');
        path_and_query.push_str(segment);
    }
    if path_and_query.is_empty() || uri.path().ends_with('/') {
        path_and_query.push('/');
    }
    if let Some(query) = uri.query() {
        path_and_query.push('?');
        path_and_query.push_str(query);
    }

    path_and_query
        .parse()
        .expect("collapsing slash runs keeps a valid path and query valid")
}
