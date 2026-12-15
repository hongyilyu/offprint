use laravel::axum::extract::OriginalUri;
use laravel::axum::http::Uri;
use laravel::http::header::{ACCEPT, CONTENT_LENGTH, CONTENT_TYPE, HeaderValue};
use laravel::http::{Next, middleware};
use laravel::prelude::*;
use serde::Serialize;

/// Route a path that starts with a run of slashes, such as `//reader/api/0/token`, as if it started with
/// one: Newsboat joins a base URL ending in `/` with paths that start with `/`.
#[middleware]
pub async fn collapse_leading_slashes(request: Request, next: Next) -> Response {
    if !request.path().starts_with("//") {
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
    let path_and_query = uri
        .path_and_query()
        .map_or("/", |path_and_query| path_and_query.as_str());

    format!("/{}", path_and_query.trim_start_matches('/'))
        .parse()
        .expect("dropping leading slashes keeps a valid path and query valid")
}

#[derive(Serialize)]
struct Message {
    message: &'static str,
}

/// Answer every request under `/reader/api` in JSON, errors included. The framework renders a guest's 401, a
/// validation 422 or an unknown path's 404 as JSON only for a client that asks for JSON, so the request asks
/// for it here. The router's 405 still arrives unrendered and would become a page, so it gets a JSON body
/// here, keeping its `Allow` header.
///
/// It runs globally because the router's 404 and 405 answer before any route middleware.
#[middleware]
pub async fn api_json(request: Request, next: Next) -> Response {
    if !["reader/api", "reader/api/*"]
        .iter()
        .any(|pattern| request.resembles(pattern))
    {
        return next.run(request).await;
    }

    let mut request = request.into_http();
    request
        .headers_mut()
        .insert(ACCEPT, HeaderValue::from_static("application/json"));
    let response = next.run(Request::from_http(request)).await;

    let status = response.status();
    let is_error = status.is_client_error() || status.is_server_error();
    if !is_error || response.headers().contains_key(CONTENT_TYPE) {
        return response;
    }

    // A new response: the router's 405 carries a pending error page that would replace an edited body...
    let message = status.canonical_reason().unwrap_or("Error");
    let mut error = (status, Json(Message { message })).into_response();
    for (name, value) in response.headers() {
        if name != CONTENT_LENGTH {
            error.headers_mut().append(name.clone(), value.clone());
        }
    }

    error
}
