//! The reader's lists of articles: all of them, the starred ones, one feed's and one folder's.

use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Serialize;

use crate::actions::folders::FolderName;
use crate::actions::streams::{self, Scope, Selection};
use crate::actions::subscriptions;
use crate::models::{Folder, User};

const PAGE_SIZE: u64 = 50;

/// Which list a page shows.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Stream {
    All,
    Starred,
    Feed { feed_id: i64 },
    Folder { name: String },
}

#[laravel::query]
pub struct Filters {
    show: Option<String>,
}

#[laravel::auth::page(home)]
pub async fn index(Authenticated(user): Authenticated<User>, Query(filters): Query<Filters>) -> Page {
    render(user.id, Selection::of(Scope::All), filters)
}

/// The articles the account starred, here or in a native reader.
pub mod starred {
    use super::*;

    pub async fn index(Authenticated(user): Authenticated<User>, Query(filters): Query<Filters>) -> Page {
        render(user.id, Selection::of(Scope::All).starred(), filters)
    }
}

/// One of the account's feeds.
pub mod feeds {
    use super::*;

    pub async fn show(
        Authenticated(user): Authenticated<User>,
        Params(feed_id): Params<i64>,
        Query(filters): Query<Filters>,
    ) -> laravel::Result<Page> {
        let listing = subscriptions::find(user.id, feed_id).await?.or_abort(404)?;
        head::merge(Head::new().title(&listing.title));

        Ok(render(user.id, Selection::of(Scope::Feed(feed_id)), filters))
    }
}

/// One of the account's folders, by name.
pub mod folders {
    use super::*;

    pub async fn show(
        Authenticated(user): Authenticated<User>,
        Params(name): Params<String>,
        Query(filters): Query<Filters>,
    ) -> laravel::Result<Page> {
        let name = FolderName::parse(&name).or_abort(404)?;
        let owned = Folder::query()
            .filter(Folder::user_id.eq(user.id) & Folder::name.eq(name.as_str()))
            .exists()
            .await?;
        laravel::abort_unless(owned, 404)?;
        head::merge(Head::new().title(name.as_str()));

        Ok(render(user.id, Selection::of(Scope::Folder(name)), filters))
    }
}

/// The page, with `as_of`, the moment its first page of articles was read, apart from the articles so a
/// later page leaves it as it was: marking the stream read stops there, and later arrivals stay unread.
fn render(user_id: i64, selection: Selection, filters: Filters) -> Page {
    let stream = match &selection.scope {
        Scope::All if selection.starred => Stream::Starred,
        Scope::All => Stream::All,
        Scope::Feed(feed_id) => Stream::Feed { feed_id: *feed_id },
        Scope::Folder(name) => Stream::Folder {
            name: name.as_str().to_owned(),
        },
    };
    let unread = filters.show.as_deref() == Some("unread");
    let selection = Selection { unread, ..selection };

    inertia::render(
        "stream",
        props! {
            stream,
            show => if unread { "unread" } else { "all" },
            as_of => laravel::now().timestamp(),
            articles => inertia::scroll_with(async move || streams::summaries(user_id, &selection, PAGE_SIZE).await),
        },
    )
}
