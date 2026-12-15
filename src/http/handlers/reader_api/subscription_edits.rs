use laravel::prelude::*;

use super::wire::{self, label};
use crate::actions::subscriptions::{self, Change, Filing, Retitle, SubscriptionTitle};
use crate::http::reader_api::{Form, ok};
use crate::models::User;

/// Unsubscribe from, rename or refile the feed in `s`, as `ac` says. NetNewsWire sends one `s` and at
/// most one `t`; only the first of each is read. A feed the account doesn't subscribe to changes nothing
/// and answers `OK`, which spares NetNewsWire an error when another device removed it first.
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = Form::of(&request);
    let feed_id = form.first("s").and_then(wire::feed_id).or_abort(400)?;

    match form.first("ac") {
        Some("edit") => edit(&user, feed_id, &form).await?,
        Some("unsubscribe") => {
            subscriptions::unsubscribe(user.id, feed_id).await?;
        }
        _ => return Err(laravel::abort(400)),
    }

    Ok(ok())
}

/// Leave the folder in `r`, file in the folder in `a`, and rename to `t`. A `t` no subscription can hold
/// keeps the title, and a label no folder can hold, in `r` or `a`, reads as none.
async fn edit(user: &User, feed_id: i64, form: &Form) -> laravel::Result<()> {
    let (leave, file) = (form.first("r").and_then(label), form.first("a").and_then(label));
    let title = form.first("t").and_then(SubscriptionTitle::parse);
    let change = Change {
        leave: leave.as_ref(),
        file: file.as_ref().map_or(Filing::Keep, Filing::In),
    };
    let retitle = title.as_ref().map_or(Retitle::Keep, Retitle::Own);

    subscriptions::change(user.id, feed_id, retitle, &change).await?;

    Ok(())
}
