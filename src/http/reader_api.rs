//! The Google Reader protocol pieces that the Reader API's routes, middleware and handlers share.

use laravel::prelude::*;

/// The form fields a request may send: NetNewsWire names at most 1,000 item IDs in one, beside its control
/// fields. [`Form`] keeps no more than this, from the body and the query together, whatever the body's
/// type.
pub const MAX_FORM_FIELDS: usize = 2_000;

/// The request's form fields in the order sent, body first, with repeated keys kept.
pub struct Form(Vec<(String, String)>);

impl Form {
    pub fn of(request: &Request) -> Self {
        let query = request.uri().query().unwrap_or_default().as_bytes();

        Self(
            pairs(content(request))
                .chain(pairs(query))
                .take(MAX_FORM_FIELDS)
                .collect(),
        )
    }

    /// Only the body's fields, for credentials that must never come from a URL that may be logged.
    pub fn body(request: &Request) -> Self {
        Self(pairs(content(request)).take(MAX_FORM_FIELDS).collect())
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

fn content(request: &Request) -> &[u8] {
    request.content().map_or(&[], |body| body.as_ref())
}

fn pairs(form: &[u8]) -> impl Iterator<Item = (String, String)> + '_ {
    url::form_urlencoded::parse(form).map(|(key, value)| (key.into_owned(), value.into_owned()))
}

pub fn ok() -> Response {
    "OK".into_response()
}
