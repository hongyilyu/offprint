use laravel::axum::extract::OriginalUri;
use laravel::axum::http::Uri;
use laravel::http::header::{ACCEPT, HeaderValue};
use laravel::http::{Next, middleware};
use laravel::prelude::*;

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

/// Ask for JSON on every request under `/reader/api`, so a GET of a path there that no route matches gets its 404
/// as JSON, not as the web's not-found page. The Reader API's routes are in the `api` group, whose errors the
/// framework renders as JSON whatever the client asks for.
///
/// It runs globally because a path that no route matches never reaches the Reader API's route middleware.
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

    next.run(Request::from_http(request)).await
}
