use laravel::http::header;
use laravel::prelude::*;

use crate::actions::opml;
use crate::models::User;

/// The account's subscriptions as OPML, as FreshRSS exports them.
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    let document = opml::export(user.id).await?;

    Ok(([(header::CONTENT_TYPE, "application/xml; charset=UTF-8")], document).into_response())
}
