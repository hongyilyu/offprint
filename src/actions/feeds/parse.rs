//! Turning a publisher's RSS, Atom or JSON Feed document into entries safe to store and serve.

use std::collections::HashSet;
use std::fmt;

use ammonia::UrlRelative;
use feed_rs::model::{self, FeedType, Link, MediaObject, Person, Text};
use laravel::prelude::*;
use laravel::time::Timestamp;
use quick_xml::events::Event;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use url::Url;

/// The longest publisher id kept as is. Longer ones are hashed so they fit the unique btree index on
/// `(feed_id, source_item_key)`, which refuses keys of more than about 2.7 KB.
const MAX_KEY_BYTES: usize = 512;

/// The deepest element nesting parsed. feed-rs recurses once per level, and 1,000 nested
/// `<itunes:category>` overflow a 2 MiB stack and abort the process; real feeds nest about 10 deep.
const MAX_XML_DEPTH: usize = 128;

/// The most tags one piece of feed HTML may hold and still be cleaned as HTML. html5ever's work per
/// tag grows with how many elements are open, so 20,000 tags take up to 0.6 s and 220,000 take a
/// minute; the longest real entries hold about 8,500.
const MAX_HTML_TAGS: usize = 20_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedFeed {
    pub title: Option<String>,
    pub site_url: Option<String>,
    /// Oldest first, so storing them in order gives newer entries higher ids.
    pub entries: Vec<ParsedEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedEntry {
    pub source_item_key: String,
    pub url: Option<String>,
    pub title: String,
    pub author: Option<String>,
    pub content_html: String,
    pub published_at: Option<Timestamp>,
}

/// Parse a feed stored as `feed_url` and fetched from `fetched_from`, the URL that answered after
/// redirects, keying each entry by its publisher's id, its link, or a hash of what it says, and
/// sanitizing its HTML.
pub fn parse(body: &[u8], feed_url: &Url, fetched_from: &Url, now: Timestamp) -> Result<ParsedFeed, String> {
    if is_xml(body) && nests_deeper_than(body, MAX_XML_DEPTH) {
        return Err(format!(
            "the response isn't a feed: its XML nests more than {MAX_XML_DEPTH} elements deep"
        ));
    }
    // feed-rs fills a missing id with a random UUID by default, which would store a replayed entry twice...
    // Its base is the stored URL, which a redirect never changes, so keys built from links stay put.
    let feed = feed_rs::parser::Builder::new()
        .id_generator(|_, _, _| String::new())
        .base_uri(Some(feed_url.as_str()))
        .build()
        .parse(body)
        .map_err(|error| format!("the response isn't a feed: {error}"))?;

    let site_url = match feed.feed_type {
        FeedType::JSON => json_home_page(body, fetched_from),
        _ => page_link(&feed.links, fetched_from),
    };
    let site = site_url.clone().unwrap_or_else(|| fetched_from.clone());

    let source = Source {
        feed_url,
        fetched_from,
        site,
        now,
        feed_type: feed.feed_type,
        authors: feed.authors,
    };

    // One multi-row upsert can't touch the same row twice, so a feed that repeats an id would fail
    // every refresh; the first entry with a key wins.
    let mut seen = HashSet::new();
    let mut entries: Vec<ParsedEntry> = feed
        .entries
        .into_iter()
        .map(|entry| self::entry(entry, &source))
        .filter(|entry| seen.insert(entry.source_item_key.clone()))
        .collect();
    // Feeds list newest first, so undated entries keep that order reversed...
    entries.reverse();
    entries.sort_by_key(|entry| entry.published_at);

    Ok(ParsedFeed {
        title: feed
            .title
            .map(|title| plain_text(&title, source.is_rss()))
            .filter(|title| !title.is_empty()),
        site_url: site_url.map(String::from),
        entries,
    })
}

/// What every entry of one parsed document is read against.
struct Source<'a> {
    feed_url: &'a Url,
    fetched_from: &'a Url,
    site: Url,
    now: Timestamp,
    feed_type: FeedType,
    /// The feed's own authors, which an Atom entry without any inherits (RFC 4287 §4.2.1).
    authors: Vec<Person>,
}

impl Source<'_> {
    /// RSS 0.9x, 1.0 and 2.0, whose `description` is HTML even where feed-rs types it as plain text, as
    /// it does for every RSS 1.0 one.
    fn is_rss(&self) -> bool {
        matches!(self.feed_type, FeedType::RSS0 | FeedType::RSS1 | FeedType::RSS2)
    }
}

fn entry(entry: model::Entry, source: &Source) -> ParsedEntry {
    let rss = source.is_rss();
    let Source {
        feed_url,
        fetched_from,
        site,
        now,
        feed_type,
        authors,
    } = source;
    let body = entry
        .content
        .and_then(|content| Some((content.body?, is_html(&content.content_type))))
        .or_else(|| {
            entry
                .summary
                .map(|summary| (summary.content, rss || is_html(&summary.content_type)))
        })
        .or_else(|| media_body(&entry.media).map(|html| (html, true)));
    let dated = entry.published.or(entry.updated);
    let source_item_key = key(
        &entry.id,
        page_link(&entry.links, feed_url).as_ref().map(Url::as_str),
        entry.title.as_ref().map_or("", |title| title.content.as_str()),
        dated.map(|at| at.timestamp_micros()),
        body.as_ref().map_or("", |(body, _)| body.as_str()),
    );

    let url = page_link(&entry.links, fetched_from);
    let content_base = url.clone().unwrap_or_else(|| site.clone());
    let content_html = match body {
        Some((html, true)) if !too_many_tags(&html) => sanitize(&html, &content_base),
        Some((text, _)) => sanitize(&paragraphs(&text), &content_base),
        None => String::new(),
    };
    // A date more than a day ahead is dropped rather than capped, so it can't move with the clock.
    let published_at = dated
        .and_then(|at| Timestamp::from_microsecond(at.timestamp_micros()).ok())
        .filter(|at| (Timestamp::UNIX_EPOCH..=*now + 24.hours()).contains(at));

    ParsedEntry {
        source_item_key,
        author: match (&entry.authors[..], feed_type) {
            ([], FeedType::Atom) => authors,
            _ => &entry.authors,
        }
        .iter()
        .find_map(|person| byline(person, feed_type)),
        url: url.map(String::from),
        title: entry.title.map(|title| plain_text(&title, rss)).unwrap_or_default(),
        content_html,
        published_at,
    }
}

/// The publisher's id, or else the entry's link, or else a hash of what the publisher sent: the raw
/// title, date and body, before any cleaning. Never random, and never from the clock or the URL that
/// answered, so the same entry gets the same key every time it's fetched.
fn key(id: &str, link: Option<&str>, title: &str, published_micros: Option<i64>, body: &str) -> String {
    let id = without_nul(id.trim());
    if !id.is_empty() {
        return capped(id);
    }
    if let Some(link) = link {
        return capped(link.to_owned());
    }

    let published = published_micros.map(|at| at.to_string()).unwrap_or_default();
    let digest = Sha256::new()
        .chain_update(title)
        .chain_update([0])
        .chain_update(published)
        .chain_update([0])
        .chain_update(body)
        .finalize();

    format!("sha256:{}", hex::encode(digest))
}

/// Whether feed-rs reads the body as XML, which it decides by whether a `<` comes before any `{`. JSON
/// needs no depth check: serde_json stops at 128 levels itself.
fn is_xml(body: &[u8]) -> bool {
    body.iter().find(|byte| matches!(byte, b'<' | b'{')) == Some(&b'<')
}

/// Whether an XML document opens more than `max` elements inside one another, read without recursion.
/// It reads with feed-rs's settings and steps over every error it can, as feed-rs does when an error
/// falls inside text it reads, so it counts every element feed-rs could descend into. An error it
/// can't step over counts as too deep.
fn nests_deeper_than(body: &[u8], max: usize) -> bool {
    let mut reader = quick_xml::Reader::from_reader(body);
    reader.config_mut().expand_empty_elements = true;
    let mut depth = 0_usize;
    loop {
        let position = reader.buffer_position();
        match reader.read_event() {
            Ok(Event::Start(_)) => {
                depth += 1;
                if depth > max {
                    return true;
                }
            }
            Ok(Event::End(_)) => depth -= 1,
            Ok(Event::Eof) => return false,
            Ok(_) => {}
            Err(_) if reader.buffer_position() > position => {}
            Err(_) => return true,
        }
    }
}

fn capped(key: String) -> String {
    if key.len() <= MAX_KEY_BYTES {
        return key;
    }

    format!("sha256:{}", hex::encode(Sha256::digest(&key)))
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
/// handlers, frames and `javascript:` URLs. Relative links and images become absolute.
fn sanitize(html: &str, base: &Url) -> String {
    let clean = ammonia::Builder::default()
        .link_rel(Some("noopener noreferrer nofollow"))
        .url_relative(UrlRelative::RewriteWithBase(base.clone()))
        .clean(html)
        .to_string();

    without_nul(&clean)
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
    let html = (is_html(&text.content_type) || (rss && reads_as_html(&text.content))) && !too_many_tags(&text.content);
    let text = if html {
        // With no tags allowed, the cleaner's output is text whose only escapes are these four...
        ammonia::Builder::empty()
            .clean(&text.content)
            .to_string()
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&nbsp;", "\u{a0}")
            .replace("&amp;", "&")
    } else {
        text.content.clone()
    };

    without_nul(text.split_whitespace().collect::<Vec<_>>().join(" ").as_str())
}

/// Whether HTML holds more start and end tags than it may to be cleaned as HTML.
fn too_many_tags(html: &str) -> bool {
    let tags = html
        .as_bytes()
        .windows(2)
        .filter(|pair| pair[0] == b'<' && (pair[1] == b'/' || pair[1].is_ascii_alphabetic()));

    tags.take(MAX_HTML_TAGS + 1).count() > MAX_HTML_TAGS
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

pub(super) fn without_nul(text: &str) -> String {
    text.replace('\0', "")
}
