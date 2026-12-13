use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::actions::streams::{self, EntrySummary, Order, Window};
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

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Query(filters): Query<EntryFilters>,
) -> laravel::Result<Json<EntryPage>> {
    let as_of = laravel::now().timestamp();
    let selection = super::stream(filters.feed, filters.folder, filters.starred);
    let selection = if filters.unread {
        selection.read(false)
    } else {
        selection
    };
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
