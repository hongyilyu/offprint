//! The Google Reader protocol pieces that the Reader API's routes, middleware and handlers share.

use hmac::{Hmac, KeyInit, Mac};
use laravel::http::header;
use laravel::prelude::*;
use sha2::Sha256;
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

    pub fn first<'a>(&'a self, key: &'a str) -> Option<&'a str> {
        self.all(key).next()
    }

    pub fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.0
            .iter()
            .filter(move |(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }
}

fn pairs(form: &[u8]) -> impl Iterator<Item = (String, String)> + '_ {
    url::form_urlencoded::parse(form).map(|(key, value)| (key.into_owned(), value.into_owned()))
}

/// The write token `T` for an auth token: stable for the token's life, and never stored.
pub fn action_token(auth_token: &str) -> laravel::Result<String> {
    let config = laravel::config();
    let key = config
        .app
        .key
        .as_deref()
        .ok_or_else(|| laravel::Error::msg("APP_KEY isn't set"))?;
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC takes keys of any length");
    mac.update(auth_token.as_bytes());

    let digest = hex::encode(mac.finalize().into_bytes());

    Ok(format!("{}{}", &digest[..40], "Z".repeat(17)))
}

/// Whether `sent` is the write token for the auth token.
pub fn is_action_token(sent: Option<&str>, auth_token: &str) -> laravel::Result<bool> {
    let Some(sent) = sent else {
        return Ok(false);
    };
    let expected = action_token(auth_token)?;

    Ok(bool::from(sent.trim().as_bytes().ct_eq(expected.as_bytes())))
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
