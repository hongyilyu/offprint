//! The Google Reader protocol pieces that the Reader API's routes, middleware and handlers share.

use laravel::http::header;
use laravel::prelude::*;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// The most item IDs one request may name. NetNewsWire sends at most 1,000.
pub const MAX_ITEM_IDS: usize = 1_000;

/// The form fields a request may send, leaving room for control fields beside the item IDs.
pub const MAX_FORM_FIELDS: usize = 2 * MAX_ITEM_IDS;

/// The request's form fields in the order sent, body first, with repeated keys kept.
pub struct Form(Vec<(String, String)>);

impl Form {
    pub fn of(request: &Request) -> Self {
        let query = request.uri().query().unwrap_or_default().as_bytes();
        let mut form = Self::body(request);
        form.0.extend(pairs(query));

        form
    }

    /// Only the body's fields, for credentials that must never come from a URL that may be logged.
    pub fn body(request: &Request) -> Self {
        Self(pairs(request.content().map_or(&[][..], |body| body.as_ref())).collect())
    }

    /// The first value of a single-valued field, trimmed, since Newsboat ends its last field with `\n`.
    pub fn first<'a>(&'a self, key: &'a str) -> Option<&'a str> {
        self.all(key).next().map(str::trim)
    }

    pub fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.0
            .iter()
            .filter(move |(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }
}

/// The decoded pairs, without any holding a NUL, which PostgreSQL refuses in text, so such a field
/// reads as absent rather than failing the request with a 500.
fn pairs(form: &[u8]) -> impl Iterator<Item = (String, String)> + '_ {
    url::form_urlencoded::parse(form)
        .filter(|(key, value)| !key.contains('\0') && !value.contains('\0'))
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
}

/// The write token `T` for an auth token, in FreshRSS's 57-character form of 40 hex digits padded with
/// `Z`. It is derived from the auth token alone, so rotating `APP_KEY` never invalidates a cached `T`.
pub fn action_token(auth_token: &str) -> String {
    let digest = hex::encode(Sha256::digest(format!("offprint:action:{auth_token}")));

    format!("{}{}", &digest[..40], "Z".repeat(17))
}

/// Whether a write may go ahead with the `T` it sent. Like FreshRSS, an absent, empty or `x` value is
/// accepted: the auth header already proves the caller, and Newsboat keeps sending `T=` for the rest of
/// its run once a single `/token` call fails.
pub fn accepts_action_token(sent: Option<&str>, auth_token: &str) -> bool {
    match sent.unwrap_or_default() {
        "" | "x" => true,
        sent => bool::from(sent.as_bytes().ct_eq(action_token(auth_token).as_bytes())),
    }
}

pub fn text(status: StatusCode, body: impl Into<String>) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=UTF-8")],
        body.into(),
    )
        .into_response()
}

pub fn ok() -> Response {
    text(StatusCode::OK, "OK")
}

pub fn bad_request() -> Response {
    text(StatusCode::BAD_REQUEST, "Bad Request!")
}
