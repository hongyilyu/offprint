use laravel::auth::Auth;
use laravel::http::header::{ACCEPT, CONTENT_LENGTH, CONTENT_TYPE, HeaderValue};
use laravel::http::{Next, middleware};
use laravel::prelude::*;
use serde::Serialize;

use crate::models::User;

#[derive(Serialize)]
struct Message {
    message: &'static str,
}

/// Answer every request under `/web-api` in JSON, errors included. The framework renders a guest's 401, a
/// CSRF 403, a validation 422 or an unknown path's 404 as JSON only for a client that asks for JSON, so the
/// request asks for it here. The router's 405 still arrives unrendered and would become a page, so it gets
/// a JSON body here, keeping its `Allow` header.
///
/// It runs globally because CSRF protection and the router's 404 and 405 answer before any route middleware.
#[middleware]
pub async fn web_api_json(request: Request, next: Next) -> Response {
    if !(request.resembles("web-api") || request.resembles("web-api/*")) {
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

/// Refuse a signed-in request whose `X-Offprint-Account` names any other account than the one signed in,
/// before its handler runs: a browser tab opened for one account must not act on another that signed in
/// on the same browser since. A request without the header is unaffected. The header's raw bytes are
/// compared, since `Request::header` reads a value that isn't visible ASCII as no header.
#[middleware]
pub async fn pinned_account(auth: Auth<User>, request: Request, next: Next) -> laravel::Result<Response> {
    if let Some(pinned) = request.headers().get("x-offprint-account") {
        let signed_in = auth.id().await?;
        if signed_in.is_none_or(|id| pinned.as_bytes() != id.to_string().as_bytes()) {
            let message = "Another account is signed in.";
            return Ok((StatusCode::CONFLICT, Json(Message { message })).into_response());
        }
    }

    Ok(next.run(request).await)
}
