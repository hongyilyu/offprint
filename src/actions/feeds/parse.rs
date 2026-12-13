//! Turning a publisher's RSS, Atom or JSON Feed document into entries safe to store and serve.

use std::collections::HashSet;
use std::fmt;

use ammonia::UrlRelative;
use feed_rs::model::{self, Link, Text};
use laravel::prelude::*;
use laravel::time::Timestamp;
use sha2::{Digest, Sha256};
use url::Url;

/// The longest publisher id kept as is. Longer ones are hashed so they fit the unique btree index on
/// `(feed_id, source_item_key)`, which refuses keys of more than about 2.7 KB.
const MAX_KEY_BYTES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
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

/// Parse a feed fetched from `url`, keying each entry by its publisher's id, its link, or a hash of
/// its content, and sanitizing its HTML.
pub fn parse(body: &[u8], url: &Url, now: Timestamp) -> Result<ParsedFeed, String> {
    // feed-rs fills a missing id with a random UUID by default, which would store a replayed entry twice...
    let feed = feed_rs::parser::Builder::new()
        .base_uri(Some(url.as_str()))
        .id_generator(|_, _, _| String::new())
        .build()
        .parse(body)
        .map_err(|error| format!("the response isn't a feed: {error}"))?;

    let site_url = page_link(&feed.links, url);
    let base = site_url
        .as_deref()
        .and_then(|site| Url::parse(site).ok())
        .unwrap_or_else(|| url.clone());

    let mut seen = HashSet::new();
    let mut entries: Vec<ParsedEntry> = feed
        .entries
        .into_iter()
        .map(|entry| self::entry(entry, &base, now))
        .filter(|entry| seen.insert(entry.source_item_key.clone()))
        .collect();
    // Feeds list newest first, so undated entries keep that order reversed...
    entries.reverse();
    entries.sort_by_key(|entry| entry.published_at);

    Ok(ParsedFeed {
        title: feed
            .title
            .map(|title| plain_text(&title))
            .filter(|title| !title.is_empty()),
        site_url,
        entries,
    })
}

fn entry(entry: model::Entry, base: &Url, now: Timestamp) -> ParsedEntry {
    let url = page_link(&entry.links, base);
    let content_base = url
        .as_deref()
        .and_then(|url| Url::parse(url).ok())
        .unwrap_or_else(|| base.clone());
    let body = entry
        .content
        .and_then(|content| Some((content.body?, is_html(&content.content_type))))
        .or_else(|| {
            entry
                .summary
                .map(|summary| (summary.content, is_html(&summary.content_type)))
        });
    let content_html = match body {
        Some((html, true)) => sanitize(&html, &content_base),
        Some((text, false)) => sanitize(&ammonia::clean_text(&text), &content_base),
        None => String::new(),
    };
    let title = entry.title.map(|title| plain_text(&title)).unwrap_or_default();
    let published_at = entry
        .published
        .or(entry.updated)
        .and_then(|at| Timestamp::from_microsecond(at.timestamp_micros()).ok())
        .filter(|at| *at >= Timestamp::UNIX_EPOCH)
        .map(|at| at.min(now + 24.hours()));

    ParsedEntry {
        source_item_key: key(&entry.id, url.as_deref(), &title, published_at, &content_html),
        author: entry
            .authors
            .into_iter()
            .map(|person| without_nul(person.name.trim()))
            .find(|name| !name.is_empty()),
        url,
        title,
        content_html,
        published_at,
    }
}

/// The publisher's id, or else the entry's link, or else a hash of what the entry says. Never random,
/// so the same entry gets the same key every time it's fetched.
fn key(id: &str, url: Option<&str>, title: &str, published_at: Option<Timestamp>, content: &str) -> String {
    let id = without_nul(id.trim());
    if !id.is_empty() {
        return capped(id);
    }
    if let Some(url) = url {
        return capped(url.to_owned());
    }

    let published = published_at
        .map(|at| at.as_microsecond().to_string())
        .unwrap_or_default();
    let digest = Sha256::new()
        .chain_update(title)
        .chain_update([0])
        .chain_update(published)
        .chain_update([0])
        .chain_update(content)
        .finalize();

    format!("sha256:{}", hex::encode(digest))
}

fn capped(key: String) -> String {
    if key.len() <= MAX_KEY_BYTES {
        return key;
    }

    format!("sha256:{}", hex::encode(Sha256::digest(&key)))
}

/// The first link to a web page rather than to the feed itself, made absolute, if it's http or https.
fn page_link(links: &[Link], base: &Url) -> Option<String> {
    links
        .iter()
        .filter(|link| link.rel.as_deref().is_none_or(|rel| rel == "alternate"))
        .find_map(|link| base.join(link.href.trim()).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .map(|url| without_nul(url.as_str()))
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

/// A title as plain text: the tags of an HTML title dropped and its entities decoded once.
fn plain_text(text: &Text) -> String {
    let text = if is_html(&text.content_type) {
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

/// Whether a media type, such as `text/html` or `application/xhtml+xml`, is markup rather than text.
fn is_html(media_type: &impl fmt::Display) -> bool {
    media_type.to_string().contains("html")
}

fn without_nul(text: &str) -> String {
    text.replace('\0', "")
}
