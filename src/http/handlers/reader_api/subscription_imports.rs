use laravel::prelude::*;

use crate::actions::opml;
use crate::http::reader_api::{bad_request, ok};
use crate::models::User;

/// Subscribe to the feeds of the OPML document posted as the body, as NetNewsWire imports one with no
/// `T`. NetNewsWire needs exactly a 200, and reads nothing of the answer. A body that isn't an OPML
/// document within the import's bounds changes nothing and gets the Reader API's 400.
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let Some(feeds) = request.content().and_then(|body| opml::feeds(body)) else {
        return Ok(bad_request());
    };
    opml::import(user.id, &feeds).await?;

    Ok(ok())
}
