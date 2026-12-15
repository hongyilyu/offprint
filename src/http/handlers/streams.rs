//! The reader's lists of articles: all of them, the starred ones, one feed's and one folder's.

use laravel::head::{self, Head};
use laravel::inertia::{self, Page, ProvidesScrollMetadata, ScrollMetadata, props};
use laravel::prelude::*;
use serde::Serialize;

use crate::actions::folders::FolderName;
use crate::actions::streams::{self, EntrySummary, Scope, Selection, Window};
use crate::actions::subscriptions;
use crate::models::{Folder, User};

const PAGE_SIZE: usize = 50;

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
    /// The last article of the page before, when `<InfiniteScroll>` asks for the next page.
    after: Option<i64>,
}

/// One page of a stream's articles, newest first, keyed by article id so changes between pages neither skip
/// nor repeat one.
#[derive(Serialize)]
struct Articles {
    data: Vec<EntrySummary>,
    #[serde(skip)]
    after: Option<i64>,
    #[serde(skip)]
    next: Option<i64>,
}

impl ProvidesScrollMetadata for Articles {
    fn scroll_metadata(&self) -> ScrollMetadata {
        let cursor = |id: Option<i64>| id.map(|id| id.to_string());

        ScrollMetadata::cursors("after", None, cursor(self.next), cursor(self.after))
    }
}

#[laravel::auth::page(home)]
pub async fn index(Authenticated(user): Authenticated<User>, Query(filters): Query<Filters>) -> Page {
    render(user.id, Stream::All, Selection::of(Scope::All), filters)
}

/// The articles the account starred, here or in a native reader.
pub mod starred {
    use super::*;

    pub async fn index(Authenticated(user): Authenticated<User>, Query(filters): Query<Filters>) -> Page {
        render(user.id, Stream::Starred, Selection::of(Scope::All).starred(), filters)
    }
}

/// One of the account's feeds. Any other is not found.
pub mod feeds {
    use super::*;

    pub async fn show(
        Authenticated(user): Authenticated<User>,
        Params(feed_id): Params<i64>,
        Query(filters): Query<Filters>,
    ) -> laravel::Result<Page> {
        let listing = subscriptions::find(user.id, feed_id).await?.or_abort(404)?;
        head::merge(Head::new().title(&listing.title));

        Ok(render(
            user.id,
            Stream::Feed { feed_id },
            Selection::of(Scope::Feed(feed_id)),
            filters,
        ))
    }
}

/// One of the account's folders, by name. Any other is not found.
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
        let stream = Stream::Folder {
            name: name.as_str().to_owned(),
        };

        Ok(render(user.id, stream, Selection::of(Scope::Folder(name)), filters))
    }
}

/// The page, with `as_of`, the moment its first page of articles was read, apart from the articles so a
/// later page leaves it as it was: marking the stream read stops there, and later arrivals stay unread.
fn render(user_id: i64, stream: Stream, selection: Selection, filters: Filters) -> Page {
    let unread = filters.show.as_deref() == Some("unread");
    let selection = Selection { unread, ..selection };
    let after = filters.after;

    inertia::render(
        "stream",
        props! {
            stream,
            show => if unread { "unread" } else { "all" },
            as_of => laravel::now().timestamp(),
            articles => inertia::scroll_with(async move || {
                let window = Window { since: None, after, limit: PAGE_SIZE };
                let page = streams::summaries(user_id, &selection, &window).await?;

                Ok::<_, laravel::Error>(Articles { data: page.items, after, next: page.continuation })
            }),
        },
    )
}
