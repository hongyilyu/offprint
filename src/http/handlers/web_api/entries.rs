use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::actions::feeds::parse;
use crate::actions::streams::{self, EntrySummary, EntryView, Order, Window};
use crate::models::User;

const PAGE_SIZE: usize = 50;
const EXCERPT_CHARS: usize = 200;

/// One page of a stream, newest first. `next` is the cursor for the page after it, and `as_of` the moment
/// the page was read, which marking the stream read takes as its cutoff so later arrivals stay unread.
#[derive(Serialize)]
pub struct EntryPage {
    entries: Vec<Entry>,
    next: Option<i64>,
    as_of: Timestamp,
}

/// An entry in a list: its body's opening words as plain text, for a row whose entry has no title, instead of
/// its body.
#[derive(Serialize)]
pub struct Entry {
    id: i64,
    feed_id: i64,
    feed_title: String,
    title: String,
    excerpt: String,
    url: Option<String>,
    author: Option<String>,
    published_at: Option<Timestamp>,
    first_seen_at: Timestamp,
    is_read: bool,
    is_starred: bool,
}

/// An entry with its body, which the server sanitized when it stored it, and its feed's site and folder.
#[derive(Serialize)]
pub struct Article {
    #[serde(flatten)]
    entry: Entry,
    content_html: String,
    site_url: Option<String>,
    folder: Option<String>,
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
        entries: page.items.into_iter().map(Entry::from).collect(),
        next: page.continuation,
        as_of,
    }))
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(entry_id): Params<i64>,
) -> laravel::Result<Json<Article>> {
    Ok(Json(visible(&user, entry_id).await?.into()))
}

/// The entry as the account sees it, or a 404 when the account doesn't subscribe to its feed.
pub(super) async fn visible(user: &User, entry_id: i64) -> laravel::Result<EntryView> {
    streams::entries_by_id(user.id, &[entry_id], Order::NewestFirst)
        .await?
        .pop()
        .or_abort(404)
}

impl From<EntrySummary> for Entry {
    fn from(entry: EntrySummary) -> Self {
        Self {
            excerpt: excerpt(&entry.lead),
            id: entry.id,
            feed_id: entry.feed_id,
            feed_title: entry.feed_title,
            title: entry.title,
            url: entry.url,
            author: entry.author,
            published_at: entry.published_at,
            first_seen_at: entry.first_seen_at,
            is_read: entry.is_read,
            is_starred: entry.is_starred,
        }
    }
}

impl From<EntryView> for Entry {
    fn from(entry: EntryView) -> Self {
        Article::from(entry).entry
    }
}

impl From<EntryView> for Article {
    fn from(entry: EntryView) -> Self {
        let EntryView {
            id,
            feed_id,
            url,
            title,
            author,
            content_html,
            published_at,
            first_seen_at,
            feed_title,
            site_url,
            folder,
            is_read,
            is_starred,
            enclosures: _,
        } = entry;

        Self {
            entry: Entry {
                excerpt: excerpt(&content_html),
                id,
                feed_id,
                feed_title,
                title,
                url,
                author,
                published_at,
                first_seen_at,
                is_read,
                is_starred,
            },
            content_html,
            site_url,
            folder,
        }
    }
}

/// The opening words of a body as plain text.
fn excerpt(html: &str) -> String {
    parse::decoded(&with_breaks_spaced(html))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(EXCERPT_CHARS)
        .collect()
}

/// HTML with a space before every tag that starts or ends a block, so the words of adjacent paragraphs stay
/// apart once the tags are gone, while `<em>sweet</em>.` still reads `sweet.`.
fn with_breaks_spaced(html: &str) -> String {
    const BREAKS: &[&str] = &[
        "p",
        "div",
        "br",
        "hr",
        "li",
        "ul",
        "ol",
        "dl",
        "dt",
        "dd",
        "blockquote",
        "pre",
        "figure",
        "figcaption",
        "table",
        "tr",
        "td",
        "th",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
    ];
    let mut spaced = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        let name: String = rest[start + 1..]
            .trim_start_matches('/')
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .map(|letter| letter.to_ascii_lowercase())
            .collect();
        spaced.push_str(&rest[..start]);
        if BREAKS.contains(&name.as_str()) {
            spaced.push(' ');
        }
        spaced.push('<');
        rest = &rest[start + 1..];
    }
    spaced.push_str(rest);

    spaced
}
