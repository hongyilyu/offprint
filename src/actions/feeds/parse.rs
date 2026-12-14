//! Turning a publisher's RSS, Atom or JSON Feed document into entries safe to store and serve.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;

use feed_rs::model::{self, FeedType, Link, MediaObject, Person, Text};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use super::html::{decoded, sanitize, too_long};
use super::repair;
use crate::models::{Enclosure, Feed};

/// The longest publisher id kept as is. Longer ones are hashed so they fit the unique btree index on
/// `(feed_id, source_item_key)`, which refuses keys of more than about 2.7 KB.
const MAX_KEY_BYTES: usize = 512;

/// The most cleaned HTML an entry keeps: about twice the longest real entry on record, 562 KB on
/// danluu.com. A body that cleans to more is replaced by a note that links to the entry.
const MAX_CONTENT_BYTES: usize = 1024 * 1024;

/// The most files an entry keeps. A real episode carries one, often listed twice, as an `<enclosure>`
/// and as Media RSS content, and clients play the first.
const MAX_ENCLOSURES: usize = 8;

/// The longest media type kept: RFC 6838 caps a type and its subtype at 127 characters each.
const MAX_MEDIA_TYPE_CHARS: usize = 255;

/// The most entries one refresh keeps, the newest: over four times the most a real feed on record
/// lists, BBC In Our Time's 1,129. A feed that mints new ids on every fetch then adds at most this many
/// rows a refresh.
const MAX_ENTRIES: usize = 5_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedFeed {
    pub title: Option<String>,
    pub site_url: Option<String>,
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

/// Parse a feed stored as `feed_url` and fetched from `fetched_from`, the URL that answered after
/// redirects, with the `charset` its response named, keying each entry by its publisher's id, its
/// link, or a hash of what it says, and sanitizing its HTML. A body can make this take any amount of
/// memory and time, so the poller runs it only in a parser child (`child::parse`), which the operating
/// system bounds.
pub fn parse(
    body: &[u8],
    charset: Option<&str>,
    feed_url: &Url,
    fetched_from: &Url,
    now: Timestamp,
) -> Result<ParsedFeed, NotAFeed> {
    let body = &repair::body(body, charset)[..];
    // feed-rs resolves every XML link against the base it's given, and keeps no raw href. Keys come
    // from a read against the stored URL, which a redirect never changes, so they stay put; what's
    // shown comes from a read against the URL that answered, which relative links are relative to.
    let keyed = read(body, feed_url)?;
    let rss = is_rss(&keyed.feed_type);
    let keys: Vec<String> = keyed.entries.iter().map(|entry| key(entry, feed_url, rss)).collect();
    let feed = if fetched_from == feed_url {
        keyed
    } else {
        read(body, fetched_from)?
    };
    // feed-rs uses the base only to resolve links, never to decide what's an entry...
    assert_eq!(
        feed.entries.len(),
        keys.len(),
        "both reads of one body hold the same entries"
    );

    let site_url = match feed.feed_type {
        FeedType::JSON => json_home_page(body, fetched_from),
        _ => page_link(&feed.links, fetched_from),
    };
    let site = site_url.clone().unwrap_or_else(|| fetched_from.clone());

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
    let mut entries: Vec<ParsedEntry> = keys
        .into_iter()
        .zip(feed.entries)
        .filter(|(key, _)| seen.insert(key.clone()))
        .map(|(key, entry)| self::entry(key, entry, &source))
        .collect();
    // Feeds list newest first, so undated entries keep that order reversed...
    entries.reverse();
    entries.sort_by_key(|entry| entry.published_at);
    entries.drain(..entries.len().saturating_sub(MAX_ENTRIES));

    Ok(ParsedFeed {
        title: feed
            .title
            .map(|title| plain_text(&title, rss))
            .filter(|title| !title.is_empty()),
        site_url: site_url.map(String::from),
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
    let guid = rss.then(|| permalink(&entry.id)).flatten();
    let enclosures = enclosures(&entry, fetched_from, feed_type);
    // An episode with no page of its own opens its file, as other readers do, before its guid, which
    // may not be a page: feed-rs drops `isPermaLink="false"`... A photo or a document is no page
    // either, so it comes after the guid.
    let file = enclosures
        .first()
        .and_then(|enclosure| Url::parse(&enclosure.href).ok());
    let episode = enclosures.first().is_some_and(plays);
    let url = page
        .clone()
        .or_else(|| file.clone().filter(|_| episode))
        .or_else(|| guid.clone())
        .or(file);
    let content_base = page.or(guid).unwrap_or_else(|| site.clone());
    let content_html = body(&entry, *rss)
        .map(|(body, is_html)| {
            if is_html {
                sanitize(&body, &content_base)
            } else {
                sanitize(&paragraphs(&body), &content_base)
            }
        })
        .map(|html| match html.len() {
            ..=MAX_CONTENT_BYTES => html,
            _ => too_long(url.as_ref(), &content_base),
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
        author: author(&entry, &enclosures, feed_type, authors),
        url: url.map(String::from),
        title: entry.title.map(|title| plain_text(&title, *rss)).unwrap_or_default(),
        content_html,
        published_at,
        enclosures,
    }
}

/// The files an entry carries, each web address once, at most `MAX_ENCLOSURES`, audio and video
/// first: RSS `<enclosure>` and Media RSS content, Atom `rel="enclosure"` links, and JSON Feed
/// attachments, which feed-rs lists as links with a media type. A file at the feed's own address, as
/// an empty `url` resolves to, or at one too long to be a feed's isn't one.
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
    let mut enclosures: Vec<Enclosure> = media
        .chain(links)
        .filter_map(|(href, media_type, length)| {
            let url = web_url(href, base).filter(|url| url != base && url.as_str().len() <= Feed::MAX_URL_BYTES)?;
            let media_type: String = without_nul(media_type.as_deref().unwrap_or_default().trim())
                .chars()
                .take(MAX_MEDIA_TYPE_CHARS)
                .collect();
            seen.insert(url.clone()).then(|| Enclosure {
                media_type: if media_type.is_empty() && is_image(&url) {
                    "image".to_owned()
                } else {
                    media_type
                },
                href: url.into(),
                length: length.unwrap_or_default(),
            })
        })
        .collect();
    enclosures.sort_by_cached_key(playback);
    enclosures.truncate(MAX_ENCLOSURES);

    enclosures
}

/// Whether a link is a JSON Feed attachment, which feed-rs lists among an item's links, as it does
/// the item's `url`, telling them apart only by the attachment's media type.
fn is_attachment(link: &Link, feed_type: &FeedType) -> bool {
    matches!(feed_type, FeedType::JSON) && link.media_type.is_some()
}

/// How a file is known to be audio or video, as a podcast episode's is, best first. Newsboat keeps
/// only an item's first file, and its auto-enqueue skips a file whose type is set and, compared
/// case-sensitively, neither starts `audio/` or `video/` nor is exactly `application/ogg`. So a typed
/// file comes before one known only by its address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Playback {
    /// By its media type: audio or video whatever its parameters, or exactly `application/ogg`. The type
    /// is lowercased first, where Newsboat's check is case-sensitive, so a capitalised `AUDIO/MPEG` or
    /// `Application/Ogg` ranks here but isn't queued there.
    ByType,
    /// By its address's extension, when it has no type, a generic one such as the
    /// `application/octet-stream; charset=binary` that `file -i` writes, or `application/ogg` with
    /// parameters. These keep the feed's order among them, though Newsboat queues an untyped file and
    /// skips the others.
    ByExtension,
    Unplayable,
}

fn playback(enclosure: &Enclosure) -> Playback {
    let media_type = enclosure.media_type.trim().to_ascii_lowercase();
    let essence = media_type.split(';').next().unwrap_or_default().trim();
    match essence {
        "application/ogg" if media_type == essence => Playback::ByType,
        "" | "application/octet-stream" | "binary/octet-stream" | "application/ogg" => {
            let extensions = [".mp3", ".m4a", ".aac", ".ogg", ".opus", ".mp4", ".m4v", ".webm", ".mov"];
            if Url::parse(&enclosure.href).is_ok_and(|url| ends_in(&url, &extensions)) {
                Playback::ByExtension
            } else {
                Playback::Unplayable
            }
        }
        _ if essence.starts_with("audio/") || essence.starts_with("video/") => Playback::ByType,
        _ => Playback::Unplayable,
    }
}

fn plays(enclosure: &Enclosure) -> bool {
    playback(enclosure) != Playback::Unplayable
}

/// Whether a file's address ends in an image's extension. feed-rs keeps no Media RSS `medium`, so
/// this is how a file without a type is still known as an image, which Newsboat would otherwise queue
/// as a podcast.
fn is_image(url: &Url) -> bool {
    ends_in(url, &[".jpg", ".jpeg", ".png", ".gif", ".webp", ".avif"])
}

fn ends_in(url: &Url, extensions: &[&str]) -> bool {
    let path = url.path().to_ascii_lowercase();

    extensions.iter().any(|extension| path.ends_with(extension))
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

/// The publisher's id, or else the entry's link against the stored URL, or else a hash of what the
/// publisher sent: the raw title, date and body, before any cleaning. Never random, and never from the
/// clock or the URL that answered, so the same entry gets the same key every time it's fetched.
/// Entries without an id that share a link, as a status page's updates do, are one entry: a key that
/// also read the others would change whenever one of them came or went, storing each update twice.
fn key(entry: &model::Entry, feed_url: &Url, rss: bool) -> String {
    let id = without_nul(entry.id.trim());
    if !id.is_empty() {
        return capped(id);
    }
    if let Some(link) = page_link(&entry.links, feed_url) {
        return capped(link.into());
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

fn capped(key: String) -> String {
    if key.len() <= MAX_KEY_BYTES {
        return key;
    }

    format!("sha256:{}", hex::encode(Sha256::digest(&key)))
}

/// An entry's byline: its own author's, else the feed's. Atom says an entry without an author has
/// the feed's (RFC 4287 §4.2.1), and podcast apps read an RSS channel's `<itunes:author>` the same way.
/// Before an RSS channel's, an episode's own `<itunes:author>`: feed-rs files it as a media credit,
/// as it does a news photo's `<media:credit>`, so a credit counts only for an entry that carries audio
/// or video, and in Atom only after the feed's author.
fn author(
    entry: &model::Entry,
    enclosures: &[Enclosure],
    feed_type: &FeedType,
    feed_authors: &[Person],
) -> Option<String> {
    let named = |people: &[Person]| people.iter().find_map(|person| byline(person, feed_type));
    let episode = enclosures.iter().any(plays);
    let credited = || {
        entry
            .media
            .iter()
            .flat_map(|media| &media.credits)
            .find_map(|credit| Some(without_nul(credit.entity.trim())).filter(|name| !name.is_empty()))
            .filter(|_| episode)
    };
    let inherited = || named(feed_authors);

    match feed_type {
        FeedType::Atom => named(&entry.authors).or_else(inherited).or_else(credited),
        _ => named(&entry.authors).or_else(credited).or_else(inherited),
    }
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

    Some(without_nul(name.trim())).filter(|name| !name.is_empty())
}

/// The first link to a web page rather than to the feed itself, made absolute, if it's http or https.
fn page_link<'a>(links: impl IntoIterator<Item = &'a Link>, base: &Url) -> Option<Url> {
    links
        .into_iter()
        .filter(|link| link.rel.as_deref().is_none_or(|rel| rel == "alternate"))
        .find_map(|link| web_url(&link.href, base))
}

/// An RSS `<guid>` that's an absolute web address. RSS reads a guid as the item's permalink unless
/// it says `isPermaLink="false"`, which feed-rs doesn't keep, so any such guid counts.
fn permalink(id: &str) -> Option<Url> {
    Url::parse(id.trim())
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
}

/// A JSON Feed's home page. feed-rs lists `home_page_url` and the feed's own `feed_url` as links that
/// nothing tells apart, so it's read from the document itself.
fn json_home_page(body: &[u8], base: &Url) -> Option<Url> {
    #[derive(Deserialize)]
    struct Home {
        home_page_url: Option<String>,
    }

    web_url(&serde_json::from_slice::<Home>(body).ok()?.home_page_url?, base)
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

    without_nul(text.split_whitespace().collect::<Vec<_>>().join(" ").as_str())
}

/// Whether text holds a character reference (`&amp;`, `&#8217;`, `&#x2019;`) or an end tag (`</b>`).
fn reads_as_html(text: &str) -> bool {
    let end_tag = text
        .match_indices("</")
        .any(|(at, _)| text[at + 2..].starts_with(|c: char| c.is_ascii_alphabetic()));

    end_tag
        || text
            .match_indices('&')
            .any(|(at, _)| repair::is_reference(&text.as_bytes()[at + 1..]))
}

/// Whether a media type, such as `text/html` or `application/xhtml+xml`, is markup rather than text.
/// It reads the type through `Display` because feed-rs doesn't export the media type it stores.
fn is_html(media_type: &impl fmt::Display) -> bool {
    media_type.to_string().contains("html")
}

fn without_nul(text: &str) -> String {
    text.replace('\0', "")
}
