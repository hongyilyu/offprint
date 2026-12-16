//! Turning a publisher's RSS, Atom or JSON Feed document into entries safe to store and serve.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;

use feed_rs::model::{self, FeedType, Link, MediaObject, Person, Text};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::{Position, Url};

use super::html::{decoded, sanitize};
use super::repair;
use crate::models::{Enclosure, Feed, Subscription};

/// The most an entry stores, which is what one row costs to keep and to serve: about twice the longest real
/// entry on record, 562 KB on danluu.com. A longer entry is dropped.
const MAX_ENTRY_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedFeed {
    pub title: Option<String>,
    pub site_url: Option<String>,
    /// The absolute http(s) URL of the icon the feed declares for itself.
    pub icon: Option<String>,
    /// Oldest first, so storing them in order gives newer entries higher ids.
    pub entries: Vec<ParsedEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedEntry {
    pub source_item_key: String,
    pub url: Option<String>,
    pub title: String,
    pub author: Option<String>,
    pub content_html: String,
    pub published_at: Option<Timestamp>,
    pub enclosures: Vec<Enclosure>,
}

impl ParsedEntry {
    /// The bytes of text and files this entry stores.
    pub(super) fn stored_bytes(&self) -> usize {
        self.source_item_key.len()
            + self.url.as_ref().map_or(0, String::len)
            + self.title.len()
            + self.author.as_ref().map_or(0, String::len)
            + self.content_html.len()
            + serde_json::to_vec(&self.enclosures)
                .expect("enclosures serialize")
                .len()
    }
}

/// Parse a feed fetched from `fetched_from`, the URL that answered after redirects, keying each entry
/// by its publisher's id, its link, or a hash of what it says, and sanitizing its HTML. A body can make
/// this take any amount of memory and time, so the poller runs it only in a parser child (`child::parse`),
/// which the operating system bounds.
pub fn parse(body: &[u8], fetched_from: &Url, now: Timestamp) -> Result<ParsedFeed, NotAFeed> {
    let body = &repair::body(body)[..];
    let feed = read(body, fetched_from)?;
    let rss = is_rss(&feed.feed_type);

    let site_url = page_link(&feed.links, fetched_from).filter(|url| url.as_str().len() <= Feed::MAX_URL_BYTES);
    let site = site_url.clone().unwrap_or_else(|| fetched_from.clone());
    let icon = declared_icon(&feed, fetched_from);

    let source = Source {
        fetched_from,
        site,
        now,
        feed_type: feed.feed_type,
        rss,
        authors: feed.authors,
    };

    // One multi-row upsert can't touch the same row twice, so a feed that repeats an id would fail
    // every refresh; the first entry with a key wins.
    let mut seen = HashSet::new();
    let mut entries: Vec<ParsedEntry> = feed
        .entries
        .into_iter()
        .map(|entry| (key(&entry, fetched_from, rss), entry))
        .filter(|(key, _)| seen.insert(key.clone()))
        .map(|(key, entry)| self::entry(key, entry, &source))
        .filter(|entry| entry.stored_bytes() <= MAX_ENTRY_BYTES)
        .collect();
    // Feeds list newest first, so undated entries keep that order reversed...
    entries.reverse();
    entries.sort_by_key(|entry| entry.published_at);

    Ok(ParsedFeed {
        title: feed
            .title
            .map(|title| plain_text(&title, rss))
            .filter(|title| !title.is_empty() && title.chars().count() <= Subscription::MAX_TITLE_CHARS),
        site_url: site_url.map(String::from),
        icon,
        entries,
    })
}

/// Why a body isn't a feed, in feed-rs's words: the parser's one refusal, which crosses the child's pipe
/// as its text.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotAFeed(pub String);

/// Read a document with feed-rs, resolving its links against `base`.
fn read(body: &[u8], base: &Url) -> Result<model::Feed, NotAFeed> {
    // feed-rs fills a missing id with a random UUID by default, which would store a replayed entry twice...
    feed_rs::parser::Builder::new()
        .id_generator(|_, _, _| String::new())
        .base_uri(Some(base.as_str()))
        .build()
        .parse(body)
        .map_err(|error| NotAFeed(format!("the response isn't a feed: {error}")))
}

/// The icon a feed declares: Atom `<icon>` or JSON Feed `favicon`, else a logo whose declared width and
/// height, when it gives both, are near square (JSON Feed `icon`, RSS `<image>`, `itunes:image`). An Atom
/// `<logo>` is never one, since RFC 4287 gives it a 2:1 shape. feed-rs resolves an Atom URL against
/// `xml:base` and leaves the others as written. A blank or fragment-only URL resolves to the feed itself,
/// which is never its icon.
fn declared_icon(feed: &model::Feed, fetched_from: &Url) -> Option<String> {
    let logo = feed
        .logo
        .as_ref()
        .filter(|logo| !matches!(feed.feed_type, FeedType::Atom) && near_square(logo));

    feed.icon
        .iter()
        .chain(logo)
        .filter_map(|image| web_url(&image.uri, fetched_from))
        .find(|url| {
            url[..Position::AfterQuery] != fetched_from[..Position::AfterQuery]
                && url.as_str().len() <= Feed::MAX_URL_BYTES
        })
        .map(String::from)
}

/// Whether an image's declared width and height, when it gives both, are within 1.5:1.
fn near_square(image: &model::Image) -> bool {
    match (image.width, image.height) {
        (Some(width), Some(height)) => 2 * width.max(height) <= 3 * width.min(height),
        _ => true,
    }
}

/// What every entry of one parsed document is read against.
struct Source<'a> {
    fetched_from: &'a Url,
    site: Url,
    now: Timestamp,
    feed_type: FeedType,
    rss: bool,
    /// The feed's own authors, which an entry without any inherits.
    authors: Vec<Person>,
}

/// RSS 0.9x, 1.0 and 2.0, whose `description` is HTML even where feed-rs types it as plain text, as it
/// does for every RSS 1.0 one.
fn is_rss(feed_type: &FeedType) -> bool {
    matches!(feed_type, FeedType::RSS0 | FeedType::RSS1 | FeedType::RSS2)
}

fn entry(source_item_key: String, entry: model::Entry, source: &Source) -> ParsedEntry {
    let Source {
        fetched_from,
        site,
        now,
        feed_type,
        rss,
        authors,
    } = source;

    // An attachment is no page. `key` still reads it, so no stored entry's key moves.
    let page = page_link(
        entry.links.iter().filter(|link| !is_attachment(link, feed_type)),
        fetched_from,
    );
    let enclosures = enclosures(&entry, fetched_from, feed_type);
    // An item with no page of its own, as some podcasts' older episodes, opens its first file.
    let url = page
        .as_ref()
        .map(Url::to_string)
        .or_else(|| enclosures.first().map(|file| file.href.clone()));
    let content_base = page.unwrap_or_else(|| site.clone());
    let content_html = body(&entry, *rss)
        .map(|(body, is_html)| {
            if is_html {
                sanitize(&body, &content_base)
            } else {
                sanitize(&paragraphs(&body), &content_base)
            }
        })
        .unwrap_or_default();
    // A date more than a day ahead is dropped rather than capped, so it can't move with the clock.
    let published_at = entry
        .published
        .or(entry.updated)
        .and_then(|at| Timestamp::from_microsecond(at.timestamp_micros()).ok())
        .filter(|at| (Timestamp::UNIX_EPOCH..=*now + 24.hours()).contains(at));

    ParsedEntry {
        source_item_key,
        author: author(&entry, feed_type, authors),
        url,
        title: entry.title.map(|title| plain_text(&title, *rss)).unwrap_or_default(),
        content_html,
        published_at,
        enclosures,
    }
}

/// The files an entry carries, each web address once: RSS `<enclosure>` and Media RSS content, Atom
/// `rel="enclosure"` links, and JSON Feed attachments, which feed-rs lists as links with a media type.
fn enclosures(entry: &model::Entry, base: &Url, feed_type: &FeedType) -> Vec<Enclosure> {
    let media = entry
        .media
        .iter()
        .flat_map(|media| &media.content)
        .filter_map(|content| {
            let media_type = content.content_type.as_ref().map(ToString::to_string);
            Some((content.url.as_ref()?.as_str(), media_type, content.size))
        });
    let links = entry
        .links
        .iter()
        .filter(|link| match link.rel.as_deref() {
            Some(rel) => rel == "enclosure",
            None => is_attachment(link, feed_type),
        })
        .map(|link| (link.href.as_str(), link.media_type.clone(), link.length));

    let mut seen = HashSet::new();
    media
        .chain(links)
        .filter_map(|(href, media_type, length)| {
            let url = web_url(href, base)?;
            seen.insert(url.clone()).then(|| Enclosure {
                media_type: match media_type.as_deref().unwrap_or_default().trim() {
                    "" if is_image(&url) => "image".to_owned(),
                    media_type => media_type.to_owned(),
                },
                href: url.into(),
                length: length.unwrap_or_default(),
            })
        })
        .collect()
}

/// Whether a link is a JSON Feed attachment, which feed-rs lists among an item's links, as it does
/// the item's `url`, telling them apart only by the attachment's media type.
fn is_attachment(link: &Link, feed_type: &FeedType) -> bool {
    matches!(feed_type, FeedType::JSON) && link.media_type.is_some()
}

/// Whether a file's path ends in one of these extensions. feed-rs keeps no Media RSS `medium`, so this is
/// how a picture without a type is still known as one, and NetNewsWire shows an article's picture only when
/// its type says it is one.
fn is_image(url: &Url) -> bool {
    let path = url.path().to_ascii_lowercase();

    [".jpg", ".jpeg", ".png", ".gif", ".webp", ".avif"]
        .iter()
        .any(|extension| path.ends_with(extension))
}

/// What an entry says: its content, else its summary, else what its first media object holds, and
/// whether that's HTML.
fn body(entry: &model::Entry, rss: bool) -> Option<(Cow<'_, str>, bool)> {
    let content = entry
        .content
        .as_ref()
        .and_then(|content| Some((Cow::Borrowed(content.body.as_deref()?), is_html(&content.content_type))));
    let summary = || {
        entry.summary.as_ref().map(|summary| {
            (
                Cow::Borrowed(summary.content.as_str()),
                rss || is_html(&summary.content_type),
            )
        })
    };

    content
        .or_else(summary)
        .or_else(|| media_body(&entry.media).map(|html| (Cow::Owned(html), true)))
}

/// The publisher's id, or else the entry's link against the URL that answered, or else a hash of what
/// the publisher sent: the raw title, date and body, before any cleaning. Never random and never from
/// the clock, so the same entry keeps its key as long as the answering URL doesn't move (an entry
/// without an id and with a relative link re-keys if the redirect target changes). Entries without an
/// id that share a link, as a status page's updates do, are one entry: a key that also read the others
/// would change whenever one of them came or went, storing each update twice.
fn key(entry: &model::Entry, fetched_from: &Url, rss: bool) -> String {
    let id = entry.id.trim();
    if !id.is_empty() {
        return id.to_owned();
    }
    if let Some(link) = page_link(&entry.links, fetched_from) {
        return link.into();
    }

    let title = entry.title.as_ref().map_or("", |title| title.content.as_str());
    let published = entry
        .published
        .or(entry.updated)
        .map(|at| at.timestamp_micros().to_string())
        .unwrap_or_default();
    let body = body(entry, rss);
    let digest = Sha256::new()
        .chain_update(title)
        .chain_update([0])
        .chain_update(published)
        .chain_update([0])
        .chain_update(body.as_ref().map_or("", |(body, _)| body.as_ref()))
        .finalize();

    format!("sha256:{}", hex::encode(digest))
}

/// An entry's byline: its own author's, else the feed's. Atom says an entry without an author has
/// the feed's (RFC 4287 §4.2.1), and podcast apps read an RSS channel's `<itunes:author>` the same way.
fn author(entry: &model::Entry, feed_type: &FeedType, feed_authors: &[Person]) -> Option<String> {
    entry
        .authors
        .iter()
        .chain(feed_authors)
        .find_map(|person| byline(person, feed_type))
}

/// The name to show for a person. feed-rs files an RSS `<author>` as a person named "author" whose
/// email holds the element's text, such as `alice@example.org (Alice)`, and names an Atom author
/// without a `<name>` "unknown".
fn byline(person: &Person, feed_type: &FeedType) -> Option<String> {
    let name = match (feed_type, person.name.as_str(), person.email.as_deref()) {
        (FeedType::RSS0 | FeedType::RSS2, "author", Some(text)) => {
            let text = text.trim();
            text.split_once('(')
                .and_then(|(_, name)| name.strip_suffix(')'))
                .unwrap_or(text)
        }
        (FeedType::Atom, "unknown", _) => return None,
        (_, name, _) => name,
    };

    Some(name.trim().to_owned()).filter(|name| !name.is_empty())
}

/// The first link without a rel, or with rel `alternate`, made absolute, if it's http or https. A JSON Feed
/// lists its `feed_url` as such a link, after its `home_page_url`.
fn page_link<'a>(links: impl IntoIterator<Item = &'a Link>, base: &Url) -> Option<Url> {
    links
        .into_iter()
        .filter(|link| link.rel.as_deref().is_none_or(|rel| rel == "alternate"))
        .find_map(|link| web_url(&link.href, base))
}

pub(super) fn web_url(href: &str, base: &Url) -> Option<Url> {
    base.join(href.trim())
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
}

/// A body for an entry with neither content nor summary, such as a YouTube video's: its first media
/// object's thumbnail and description, as HTML.
fn media_body(media: &[MediaObject]) -> Option<String> {
    let object = media
        .iter()
        .find(|object| object.description.is_some() || !object.thumbnails.is_empty())?;
    let thumbnail = object.thumbnails.first().map_or(String::new(), |thumbnail| {
        format!(r#"<p><img src="{}"></p>"#, ammonia::clean_text(&thumbnail.image.uri))
    });
    let description = object.description.as_ref().map_or(String::new(), |text| {
        if is_html(&text.content_type) {
            text.content.clone()
        } else {
            paragraphs(&text.content)
        }
    });

    Some(thumbnail + &description)
}

/// Plain text as HTML: a blank line ends a paragraph, and a single line break stays one.
fn paragraphs(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();

    lines
        .split(|line| line.is_empty())
        .filter(|paragraph| !paragraph.is_empty())
        .map(|paragraph| {
            let lines: Vec<String> = paragraph.iter().map(|line| ammonia::clean_text(line)).collect();
            format!("<p>{}</p>", lines.join("<br>"))
        })
        .collect()
}

/// A title as plain text: the tags of an HTML title dropped and its entities decoded once. RSS doesn't
/// say whether a title is HTML, and feed-rs types every one as text, so an RSS title is read as HTML
/// only when it holds a character reference or an end tag, as SimplePie decides. `Vec<T>` and `AT&T`
/// stay as written, at the cost of an RSS title whose only markup is a start tag.
fn plain_text(text: &Text, rss: bool) -> String {
    let html = is_html(&text.content_type) || (rss && reads_as_html(&text.content));
    let text = if html {
        decoded(&text.content)
    } else {
        text.content.clone()
    };

    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether text holds a character reference (`&amp;`, `&#8217;`, `&#x2019;`) or an end tag (`</b>`).
fn reads_as_html(text: &str) -> bool {
    let end_tag = text
        .match_indices("</")
        .any(|(at, _)| text[at + 2..].starts_with(|c: char| c.is_ascii_alphabetic()));

    end_tag
        || text
            .match_indices('&')
            .any(|(at, _)| is_reference(&text.as_bytes()[at + 1..]))
}

/// Whether the text after an `&` is the rest of a reference: a name, `#` and digits, or `#x` and hex
/// digits, ended by `;`.
fn is_reference(rest: &[u8]) -> bool {
    let (body, valid): (&[u8], fn(&u8) -> bool) = match rest.strip_prefix(b"#") {
        Some(number) => match number.strip_prefix(b"x").or_else(|| number.strip_prefix(b"X")) {
            Some(hex) => (hex, u8::is_ascii_hexdigit),
            None => (number, u8::is_ascii_digit),
        },
        None if rest.first().is_some_and(u8::is_ascii_alphabetic) => (rest, u8::is_ascii_alphanumeric),
        None => return false,
    };
    let length = body.iter().take_while(|byte| valid(byte)).count();

    length > 0 && body.get(length) == Some(&b';')
}

/// Whether a media type, such as `text/html` or `application/xhtml+xml`, is markup rather than text.
/// It reads the type through `Display` because feed-rs doesn't export the media type it stores.
fn is_html(media_type: &impl fmt::Display) -> bool {
    media_type.to_string().contains("html")
}
