//! OPML, the outline document feed readers export their subscriptions as and import them from.

use std::borrow::Cow;
use std::fmt::Write;

use quick_xml::XmlVersion;
use quick_xml::encoding::Decoder;
use quick_xml::escape::escape;
use quick_xml::events::Event;
use quick_xml::events::attributes::Attribute;
use quick_xml::reader::Reader;

use crate::actions::folders::FolderName;
use crate::actions::subscriptions::{self, FeedUrl};

/// The largest document an import reads, as the Reader API contract asks.
pub const MAX_BYTES: usize = 10 * 1024 * 1024;
/// The most feeds one import may list, since each is subscribed to in a transaction of its own while
/// the importer waits.
pub const MAX_FEEDS: usize = 1_000;

/// A feed an OPML document lists, and the folder it's filed in there.
#[derive(Debug)]
pub struct Listed {
    pub url: FeedUrl,
    pub folder: Option<FolderName>,
}

/// The feeds an OPML document lists, each filed in the folder its top outline names, since a Google
/// Reader folder holds no folders. A feed whose URL the account can't subscribe to is skipped, and a
/// folder name that can't be a folder's leaves its feeds unfiled. Returns `None` for a document that
/// isn't one well-formed OPML document or lists more than `MAX_FEEDS` feeds, so an import refused
/// anywhere changes nothing.
///
/// The reader streams the document and expands only XML's own entities and character references, so
/// a document can't make it read a file or grow a value past the document's size. It reads no text, so
/// a stray `&` in a title's text, which some exports write, doesn't refuse the document.
pub fn feeds(document: &[u8]) -> Option<Vec<Listed>> {
    let mut reader = Reader::from_reader(document);
    reader.config_mut().allow_dangling_amp = true;
    let mut feeds = Vec::new();
    let mut listed = 0;
    let mut read_root = false;
    let mut open = 0_usize;
    let mut opened_outlines = 0_usize;
    let mut folder = None;

    loop {
        let (element, empty) = match reader.read_event().ok()? {
            Event::Start(element) => (element, false),
            Event::Empty(element) => (element, true),
            Event::End(element) => {
                open -= 1;
                if element.local_name().as_ref() == b"outline" {
                    opened_outlines -= 1;
                }
                continue;
            }
            Event::Text(text) if open == 0 && !text.iter().all(u8::is_ascii_whitespace) => return None,
            Event::CData(_) | Event::GeneralRef(_) if open == 0 => return None,
            Event::Eof => break,
            _ => continue,
        };
        let attributes: Vec<Attribute> = element.attributes().with_checks(false).collect::<Result<_, _>>().ok()?;
        let is_root = open == 0;
        if !empty {
            open += 1;
        }
        if is_root {
            if read_root || element.local_name().as_ref() != b"opml" {
                return None;
            }
            read_root = true;
            continue;
        }
        if element.local_name().as_ref() != b"outline" {
            continue;
        }

        let decoder = reader.decoder();
        let xml_url = attribute(&attributes, "xmlUrl", decoder);
        if opened_outlines == 0 {
            folder = match xml_url {
                Some(_) => None,
                None => attribute(&attributes, "text", decoder)
                    .filter(|text| !text.trim().is_empty())
                    .or_else(|| attribute(&attributes, "title", decoder))
                    .and_then(|name| FolderName::parse(&name)),
            };
        }
        if let Some(xml_url) = xml_url {
            listed += 1;
            if listed > MAX_FEEDS {
                return None;
            }
            if let Some(url) = FeedUrl::parse(&xml_url) {
                feeds.push(Listed {
                    url,
                    folder: folder.clone(),
                });
            }
        }
        if !empty {
            opened_outlines += 1;
        }
    }

    (read_root && open == 0).then_some(feeds)
}

/// An element's attribute, matched without regard to case as readers write `xmlUrl` both ways, the
/// first one when a name repeats. A bare `&`, which exports write in a URL's query, reads as written
/// beside the references the value holds. A value that still doesn't decode, such as one naming an
/// entity the document declares, reads as written, as feed-rs reads a feed's attributes; `FeedUrl`
/// and `FolderName` still decide what it may name.
fn attribute(attributes: &[Attribute<'_>], name: &str, decoder: Decoder) -> Option<String> {
    let attribute = attributes.iter().find(|attribute| {
        attribute
            .key
            .local_name()
            .as_ref()
            .eq_ignore_ascii_case(name.as_bytes())
    })?;
    let decoded = |attribute: &Attribute| {
        attribute
            .decoded_and_normalized_value(XmlVersion::Implicit1_0, decoder)
            .ok()
            .map(Cow::into_owned)
    };

    Some(
        decoded(attribute)
            .or_else(|| {
                decoded(&Attribute {
                    key: attribute.key,
                    value: bare_amps_escaped(&attribute.value).into(),
                })
            })
            .unwrap_or_else(|| String::from_utf8_lossy(&attribute.value).into_owned()),
    )
}

/// A value with each `&` that starts no reference written `&amp;`.
fn bare_amps_escaped(value: &[u8]) -> Vec<u8> {
    let mut escaped = Vec::with_capacity(value.len());
    for (at, &byte) in value.iter().enumerate() {
        escaped.push(byte);
        if byte == b'&' && !is_reference(&value[at + 1..]) {
            escaped.extend_from_slice(b"amp;");
        }
    }

    escaped
}

/// Whether the text after an `&` is the rest of a reference: a name, `#` and digits, or `#x` and hex
/// digits, ended by `;`. The feed repair reads a bare `&` by the same rule.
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

/// Subscribe the account to each listed feed, filed in its folder, each in a transaction of its own.
/// The feeds it adds are fetched by the polling tick, not while the importer waits.
pub async fn import(user_id: i64, feeds: &[Listed]) -> laravel::Result<()> {
    for feed in feeds {
        subscriptions::subscribe(user_id, &feed.url, feed.folder.as_ref()).await?;
    }

    Ok(())
}

/// The account's subscriptions as an OPML 2.0 document: its unfiled feeds first, then an outline for
/// each folder around the feeds filed in it.
pub async fn export(user_id: i64) -> laravel::Result<String> {
    let mut document = String::from(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<opml version=\"2.0\">\n",
        "  <head>\n",
        "    <title>offprint subscriptions</title>\n",
        "  </head>\n",
        "  <body>\n",
    ));
    let listings = subscriptions::list(user_id).await?;
    let mut folder: Option<&str> = None;
    for listing in &listings {
        if listing.folder.as_deref() != folder {
            if folder.is_some() {
                document.push_str("    </outline>\n");
            }
            folder = listing.folder.as_deref();
            if let Some(name) = folder {
                let name = escaped(name);
                let _ = writeln!(document, "    <outline text=\"{name}\" title=\"{name}\">");
            }
        }

        let indent = if folder.is_some() { "      " } else { "    " };
        let title = escaped(&listing.title);
        let _ = write!(
            document,
            "{indent}<outline text=\"{title}\" title=\"{title}\" type=\"rss\" xmlUrl=\"{}\"",
            escaped(&listing.url)
        );
        if let Some(site_url) = &listing.site_url {
            let _ = write!(document, " htmlUrl=\"{}\"", escaped(site_url));
        }
        document.push_str("/>\n");
    }
    if folder.is_some() {
        document.push_str("    </outline>\n");
    }
    document.push_str("  </body>\n</opml>\n");

    Ok(document)
}

/// Text as an attribute's value. A feed's title is the publisher's text, which can hold a character
/// XML 1.0 can't carry even as a reference, such as a control character, so those are dropped.
fn escaped(text: &str) -> String {
    let text: String = text
        .chars()
        .filter(|c| matches!(c, '\t' | '\n' | '\r' | ' '..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..))
        .collect();

    escape(text).into_owned()
}
