//! Turning a publisher's RSS, Atom or JSON Feed document into entries safe to store and serve.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;

use ammonia::UrlRelative;
use feed_rs::model::{self, FeedType, Link, MediaObject, Person, Text};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use super::repair;
use crate::models::Enclosure;

/// The longest publisher id kept as is. Longer ones are hashed so they fit the unique btree index on
/// `(feed_id, source_item_key)`, which refuses keys of more than about 2.7 KB.
const MAX_KEY_BYTES: usize = 512;

/// The most cleaned HTML an entry keeps: about twice the longest real entry on record, 562 KB on
/// danluu.com. A body that cleans to more is replaced by a note that links to the entry.
const MAX_CONTENT_BYTES: usize = 1024 * 1024;

/// The most files an entry keeps. A real episode carries one, often listed twice, as an `<enclosure>`
/// and as Media RSS content, and clients play the first.
const MAX_ENCLOSURES: usize = 8;

/// The most entries one refresh keeps, the first a document lists: over four times the most a real
/// feed on record lists, BBC In Our Time's 1,129. A feed that mints new ids on every fetch then adds
/// at most this many rows a refresh.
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
/// redirects, keying each entry by its publisher's id, its link, or a hash of what it says, and
/// sanitizing its HTML. A body can make this take any amount of memory and time, so the poller runs it
/// only in a parser child (`child::parse`), which the operating system bounds.
pub fn parse(body: &[u8], feed_url: &Url, fetched_from: &Url, now: Timestamp) -> Result<ParsedFeed, String> {
    let body = &repair::body(body)[..];
    // feed-rs resolves every XML link against the base it's given, and keeps no raw href. Keys come
    // from a read against the stored URL, which a redirect never changes, so they stay put; what's
    // shown comes from a read against the URL that answered, which relative links are relative to.
    let keyed = read(body, feed_url)?;
    let rss = is_rss(&keyed.feed_type);
    let keys = keys(&keyed.entries, feed_url, rss);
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

    Ok(ParsedFeed {
        title: feed
            .title
            .map(|title| plain_text(&title, rss))
            .filter(|title| !title.is_empty()),
        site_url: site_url.map(String::from),
        entries,
    })
}

/// Read a document with feed-rs, resolving its links against `base`, and keep its first
/// `MAX_ENTRIES` entries.
fn read(body: &[u8], base: &Url) -> Result<model::Feed, String> {
    // feed-rs fills a missing id with a random UUID by default, which would store a replayed entry twice...
    let mut feed = feed_rs::parser::Builder::new()
        .id_generator(|_, _, _| String::new())
        .base_uri(Some(base.as_str()))
        .build()
        .parse(body)
        .map_err(|error| format!("the response isn't a feed: {error}"))?;
    feed.entries.truncate(MAX_ENTRIES);

    Ok(feed)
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

    let page = page_link(&entry.links, fetched_from).or_else(|| permalink(&entry.id).filter(|_| *rss));
    let enclosures = enclosures(&entry, fetched_from, feed_type);
    // An episode with no page of its own opens its file, as other readers do...
    let url = page.clone().or_else(|| {
        enclosures
            .first()
            .and_then(|enclosure| Url::parse(&enclosure.href).ok())
    });
    let content_base = page.unwrap_or_else(|| site.clone());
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
        author: author(&entry, feed_type, authors),
        url: url.map(String::from),
        title: entry.title.map(|title| plain_text(&title, *rss)).unwrap_or_default(),
        content_html,
        published_at,
        enclosures,
    }
}

/// The files an entry carries, each web address once, at most `MAX_ENCLOSURES`: RSS `<enclosure>`
/// and Media RSS content, Atom `rel="enclosure"` links, and JSON Feed attachments, which feed-rs lists
/// as links with a media type.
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
            None => matches!(feed_type, FeedType::JSON) && link.media_type.is_some(),
        })
        .map(|link| (link.href.as_str(), link.media_type.clone(), link.length));

    let mut seen = HashSet::new();
    media
        .chain(links)
        .filter_map(|(href, media_type, length)| {
            let href = String::from(web_url(href, base)?);
            seen.insert(href.clone()).then(|| Enclosure {
                href,
                media_type: without_nul(media_type.as_deref().unwrap_or_default().trim()),
                length: length.unwrap_or_default(),
            })
        })
        .take(MAX_ENCLOSURES)
        .collect()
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

/// Each entry's key: the publisher's id, or else the entry's link against the stored URL, or else a
/// hash of what the publisher sent. Never random, and never from the clock or the URL that answered,
/// so the same entry gets the same key every time it's fetched. Entries without an id that share a
/// link, as a status page's do, are keyed by their hash, so a new one never takes an older one's key.
fn keys(entries: &[model::Entry], feed_url: &Url, rss: bool) -> Vec<String> {
    let ids: Vec<String> = entries.iter().map(|entry| without_nul(entry.id.trim())).collect();
    let links: Vec<Option<Url>> = entries
        .iter()
        .zip(&ids)
        .map(|(entry, id)| page_link(&entry.links, feed_url).filter(|_| id.is_empty()))
        .collect();
    let mut sharing: HashMap<&Url, usize> = HashMap::new();
    for link in links.iter().flatten() {
        *sharing.entry(link).or_default() += 1;
    }

    entries
        .iter()
        .zip(ids)
        .zip(&links)
        .map(|((entry, id), link)| match link {
            _ if !id.is_empty() => capped(id),
            Some(link) if sharing[link] == 1 => capped(link.to_string()),
            _ => hash(entry, rss),
        })
        .collect()
}

/// A hash of what the publisher sent: the raw title, date and body, before any cleaning.
fn hash(entry: &model::Entry, rss: bool) -> String {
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

/// An entry's byline: its own author's, else its own media credit's, such as an item's
/// `<itunes:author>`, else the feed's. Atom says an entry without an author has the feed's (RFC 4287
/// §4.2.1), and podcast apps read an RSS channel's `<itunes:author>` the same way.
fn author(entry: &model::Entry, feed_type: &FeedType, feed_authors: &[Person]) -> Option<String> {
    let named = |people: &[Person]| people.iter().find_map(|person| byline(person, feed_type));
    let credited = || {
        entry
            .media
            .iter()
            .flat_map(|media| &media.credits)
            .find_map(|credit| Some(without_nul(credit.entity.trim())).filter(|name| !name.is_empty()))
    };

    named(&entry.authors).or_else(credited).or_else(|| named(feed_authors))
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
fn page_link(links: &[Link], base: &Url) -> Option<Url> {
    links
        .iter()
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

fn web_url(href: &str, base: &Url) -> Option<Url> {
    base.join(href.trim())
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
}

/// Article markup with what a browser could run or load unasked removed: scripts, styles, event
/// handlers, frames and `javascript:` URLs. Relative links and images become absolute. The cleaned
/// markup holds no NUL, which PostgreSQL refuses, since html5ever drops or replaces every one.
fn sanitize(html: &str, base: &Url) -> String {
    ammonia::Builder::default()
        .link_rel(Some("noopener noreferrer nofollow"))
        .url_relative(UrlRelative::RewriteWithBase(base.clone()))
        .clean(&framed_links(html, base))
        .to_string()
}

/// Markup with each `<iframe>` whose `src` is a web address replaced by a link to that address. The
/// cleaner drops frames, so an embedded video would otherwise vanish without a trace. What a frame
/// holds goes with it, as a browser showing the frame would never show it. The cleaner still reads
/// the result, so this only has to find frames, not judge what's around them.
fn framed_links<'a>(html: &'a str, base: &Url) -> Cow<'a, str> {
    const OPEN: &str = "<iframe";
    const CLOSE: &str = "</iframe";

    let (mut linked, mut copied, mut from) = (String::new(), 0, 0);
    while let Some(at) = find_ignoring_case(html, OPEN, from) {
        let after_name = at + OPEN.len();
        from = after_name;
        if !html[after_name..].starts_with(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>') {
            continue;
        }
        let (src, tag_length) = frame_source(&html[after_name..]);
        let end = find_ignoring_case(html, CLOSE, after_name + tag_length).map_or(html.len(), |close| {
            html[close..].find('>').map_or(html.len(), |gt| close + gt + 1)
        });

        linked.push_str(&html[copied..at]);
        if let Some(url) = src.and_then(|src| web_url(&decoded(src), base)) {
            let href = ammonia::clean_text(url.as_str());
            linked.push_str(&format!(r#"<a href="{href}">{href}</a>"#));
        }
        (copied, from) = (end, end);
    }
    if copied == 0 {
        return Cow::Borrowed(html);
    }
    linked.push_str(&html[copied..]);

    Cow::Owned(linked)
}

/// Where ASCII `needle` next starts in `haystack`, at `from` or later, in any case.
fn find_ignoring_case(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    haystack.as_bytes()[from..]
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
        .map(|at| from + at)
}

/// The raw `src` of a start tag whose name was just read, and the length of the rest of the tag.
fn frame_source(tag: &str) -> (Option<&str>, usize) {
    let bytes = tag.as_bytes();
    let skip = |at: &mut usize, skipped: fn(u8) -> bool| {
        while bytes.get(*at).is_some_and(|byte| skipped(*byte)) {
            *at += 1;
        }
    };
    let (mut at, mut src) = (0, None);
    loop {
        skip(&mut at, |byte| byte.is_ascii_whitespace() || byte == b'/');
        match bytes.get(at) {
            None => return (src, at),
            Some(b'>') => return (src, at + 1),
            Some(_) => {}
        }
        let name_start = at;
        skip(&mut at, |byte| {
            !byte.is_ascii_whitespace() && !matches!(byte, b'=' | b'>' | b'/')
        });
        let name = &tag[name_start..at];
        skip(&mut at, |byte| byte.is_ascii_whitespace());
        if bytes.get(at) != Some(&b'=') {
            continue;
        }
        at += 1;
        skip(&mut at, |byte| byte.is_ascii_whitespace());
        let value = match bytes.get(at) {
            Some(&quote @ (b'"' | b'\'')) => {
                let start = at + 1;
                let end = tag[start..]
                    .find(char::from(quote))
                    .map_or(tag.len(), |end| start + end);
                at = (end + 1).min(tag.len());
                &tag[start..end]
            }
            _ => {
                let start = at;
                skip(&mut at, |byte| !byte.is_ascii_whitespace() && byte != b'>');
                &tag[start..at]
            }
        };
        if src.is_none() && name.eq_ignore_ascii_case("src") {
            src = Some(value);
        }
    }
}

/// What an entry too long to keep shows instead: a note, and a link to the entry when it has one.
fn too_long(url: Option<&Url>, base: &Url) -> String {
    let link = url.map_or(String::new(), |url| {
        format!(
            r#" <a href="{}">Read it on its site.</a>"#,
            ammonia::clean_text(url.as_str())
        )
    });

    sanitize(&format!("<p>This article is too long to show here.{link}</p>"), base)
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

/// The text of HTML: its tags dropped and its character references decoded once.
fn decoded(html: &str) -> String {
    // With no tags allowed, the cleaner's output is text whose only escapes are these four...
    ammonia::Builder::empty()
        .clean(html)
        .to_string()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", "\u{a0}")
        .replace("&amp;", "&")
}

/// Whether text holds a character reference (`&amp;`, `&#8217;`, `&#x2019;`) or an end tag (`</b>`).
fn reads_as_html(text: &str) -> bool {
    let end_tag = text
        .match_indices("</")
        .any(|(at, _)| text[at + 2..].starts_with(|c: char| c.is_ascii_alphabetic()));

    end_tag || text.match_indices('&').any(|(at, _)| is_reference(&text[at + 1..]))
}

/// Whether text after an `&` is the rest of a reference: a name, `#` and digits, or `#x` and hex
/// digits, ended by `;`.
fn is_reference(rest: &str) -> bool {
    let (body, valid): (&str, fn(&char) -> bool) = match rest.strip_prefix('#') {
        Some(number) => match number.strip_prefix(['x', 'X']) {
            Some(hex) => (hex, char::is_ascii_hexdigit),
            None => (number, char::is_ascii_digit),
        },
        None if rest.starts_with(|c: char| c.is_ascii_alphabetic()) => (rest, char::is_ascii_alphanumeric),
        None => return false,
    };
    let length = body.chars().take_while(valid).count();

    length > 0 && body[length..].starts_with(';')
}

/// Whether a media type, such as `text/html` or `application/xhtml+xml`, is markup rather than text.
/// It reads the type through `Display` because feed-rs doesn't export the media type it stores.
fn is_html(media_type: &impl fmt::Display) -> bool {
    media_type.to_string().contains("html")
}

fn without_nul(text: &str) -> String {
    text.replace('\0', "")
}
