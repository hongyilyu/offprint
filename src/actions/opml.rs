//! OPML, the outline document feed readers export their subscriptions as and import them from.

use std::borrow::Cow;
use std::fmt::Write;

use quick_xml::XmlVersion;
use quick_xml::encoding::Decoder;
use quick_xml::escape::escape;
use quick_xml::events::{BytesStart, Event};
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
/// isn't well-formed OPML or lists more than `MAX_FEEDS` feeds.
///
/// The reader streams the document and expands only XML's own entities and character references, so
/// a document can't make it read a file or grow a value past the document's size. It reads no text, so
/// a stray `&` in a title's text, which some exports write, doesn't refuse the document.
pub fn feeds(document: &[u8]) -> Option<Vec<Listed>> {
    let mut reader = Reader::from_reader(document);
    reader.config_mut().allow_dangling_amp = true;
    let mut feeds = Vec::new();
    let mut listed = 0;
    let mut in_opml = false;
    let mut opened_outlines = 0_usize;
    let mut folder = None;

    loop {
        let (element, empty) = match reader.read_event().ok()? {
            Event::Start(element) => (element, false),
            Event::Empty(element) => (element, true),
            Event::End(element) if element.local_name().as_ref() == b"outline" => {
                opened_outlines -= 1;
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        if !in_opml {
            if element.local_name().as_ref() != b"opml" {
                return None;
            }
            in_opml = true;
            continue;
        }
        if element.local_name().as_ref() != b"outline" {
            continue;
        }

        let decoder = reader.decoder();
        let xml_url = attribute(&element, "xmlUrl", decoder);
        if opened_outlines == 0 {
            folder = match xml_url {
                Some(_) => None,
                None => attribute(&element, "text", decoder)
                    .filter(|text| !text.trim().is_empty())
                    .or_else(|| attribute(&element, "title", decoder))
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

    in_opml.then_some(feeds)
}

/// An element's attribute, matched without regard to case as readers write `xmlUrl` both ways, the
/// first one when a name repeats. A value that doesn't decode, such as one holding an entity the
/// document declares, reads as empty, which no URL or folder name parses from.
fn attribute(element: &BytesStart<'_>, name: &str, decoder: Decoder) -> Option<String> {
    // quick-xml compares each repeat of a name with every name before it, so checking a tag of
    // tens of thousands of repeats would take minutes...
    let attribute = element.attributes().with_checks(false).flatten().find(|attribute| {
        attribute
            .key
            .local_name()
            .as_ref()
            .eq_ignore_ascii_case(name.as_bytes())
    })?;

    Some(
        attribute
            .decoded_and_normalized_value(XmlVersion::Implicit1_0, decoder)
            .map(Cow::into_owned)
            .unwrap_or_default(),
    )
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
