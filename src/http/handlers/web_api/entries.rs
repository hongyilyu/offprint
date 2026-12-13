use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use super::folder_name;
use crate::actions::streams::{self, EntrySummary, Order, Scope, Selection, Window};
use crate::models::User;

const PAGE_SIZE: usize = 50;

/// One page of a stream, newest first. `next` is the cursor for the page after it, and `as_of` the moment
/// the page was read, which marking the stream read takes as its cutoff so later arrivals stay unread.
#[derive(Serialize)]
pub struct EntryPage {
    entries: Vec<EntrySummary>,
    next: Option<i64>,
    as_of: Timestamp,
}

#[laravel::query]
pub struct EntryFilters {
    feed: Option<i64>,
    folder: Option<String>,
    #[default]
    starred: bool,
    #[default]
    unread: bool,
    after: Option<i64>,
}

/// One feed's entries, one folder's or every subscription's, and only starred ones on the starred page. A
/// feed or folder the account doesn't have selects nothing, and a name no folder can have is refused.
pub async fn index(
    Authenticated(user): Authenticated<User>,
    Query(filters): Query<EntryFilters>,
) -> laravel::Result<Json<EntryPage>> {
    let as_of = laravel::now().timestamp();
    let folder = filters
        .folder
        .as_deref()
        .map(|name| folder_name("folder", name))
        .transpose()?;
    let scope = match (filters.feed, folder) {
        (Some(feed_id), _) => Scope::Feed(feed_id),
        (None, Some(name)) => Scope::Folder(name),
        (None, None) => Scope::All,
    };
    let mut selection = Selection::of(scope);
    if filters.starred {
        selection = selection.starred(true);
    }
    if filters.unread {
        selection = selection.read(false);
    }
    let window = Window {
        order: Order::NewestFirst,
        since: None,
        until: None,
        after: filters.after,
        limit: PAGE_SIZE,
    };

    let page = streams::summaries(user.id, &selection, &window).await?;

    Ok(Json(EntryPage {
        entries: page.items,
        next: page.continuation,
        as_of,
    }))
}
