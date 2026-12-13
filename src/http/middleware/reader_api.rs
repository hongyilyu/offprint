use laravel::http::{Next, header, middleware};
use laravel::prelude::*;

use crate::http::handlers::reader_api::text;

/// Give every Reader API response the Google Reader 401 shape, a UTF-8 charset on JSON, and headers that keep
/// browsers from rendering it.
#[middleware]
pub async fn reader_api_responses(request: Request, next: Next) -> Response {
    let response = next.run(request).await;

    let mut response = if response.status() == StatusCode::UNAUTHORIZED {
        text(StatusCode::UNAUTHORIZED, "Unauthorized!")
            .with_headers([("google-bad-token", "true"), ("x-reader-google-bad-token", "true")])
    } else {
        response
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

    response.with_headers([
        ("x-content-type-options", "nosniff"),
        (
            "content-security-policy",
            "default-src 'none'; frame-ancestors 'none'; sandbox",
        ),
    ])
}

/// Route `//reader/api/0/..` like `/reader/api/0/..`, since Newsboat joins a base URL ending in `/` with `/`...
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
    *request.uri_mut() = format!("/{}", path_and_query.as_str().trim_start_matches('/'))
        .parse()
        .expect("dropping leading slashes keeps a valid path and query valid");

    next.run(Request::from_http(request)).await
}
