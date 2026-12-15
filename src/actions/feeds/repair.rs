//! Repairing a fetched body that feed-rs would misread, before feed-rs reads it. Like the parse
//! itself, the repair runs only in a parser child, whose limits bound it.

use std::borrow::Cow;

use quick_xml::events::Event;
use quick_xml::reader::Reader;

const BYTE_ORDER_MARK: &[u8] = b"\xEF\xBB\xBF";

/// The body as feed-rs should read it: an XML document with its Atom xhtml constructs escaped as
/// `escaped` says, and anything else as it came. feed-rs reads a document in the encoding it declares,
/// else as UTF-8.
pub fn body(body: &[u8]) -> Cow<'_, [u8]> {
    let unmarked = body.strip_prefix(BYTE_ORDER_MARK).unwrap_or(body);
    match trim_start(unmarked).first() {
        Some(b'<') => escaped(body).map_or(Cow::Borrowed(body), Cow::Owned),
        _ => Cow::Borrowed(body),
    }
}

/// The document with each `&` inside an Atom text construct of `type="xhtml"` escaped once more, or
/// `None` when nothing changes.
///
/// feed-rs rebuilds such a construct's markup from what it decoded, so its `&lt;code&gt;` would
/// become a live `<code>`, and an escaped `&quot;` would end an attribute early. Escaped once more,
/// the rebuilt markup holds the references as written.
///
/// It reads the document with quick-xml as feed-rs does, but with lone `&`s allowed, so it escapes
/// exactly the `&`s of the text and tags feed-rs reads, and none in a comment, CDATA, a processing
/// instruction or the document type. Like feed-rs, it reads on past an error quick-xml recovers
/// from, such as an end tag that closes the wrong element, and copies the rest as it is once one
/// stops the reading.
fn escaped(xml: &[u8]) -> Option<Vec<u8>> {
    let mut reader = Reader::from_reader(xml);
    let config = reader.config_mut();
    config.expand_empty_elements = true;
    config.trim_markup_names_in_closing_tags = true;
    config.allow_dangling_amp = true;

    let mut edits = Edits::of(xml);
    let mut xhtml: Option<Xhtml> = None;
    let mut start = 0;
    loop {
        let event = reader.read_event();
        let end = usize::try_from(reader.buffer_position()).expect("a position within the document");
        match event {
            Ok(Event::Text(_) | Event::GeneralRef(_) | Event::Start(_) | Event::End(_)) if xhtml.is_some() => {
                for ampersand in (start..end).filter(|at| xml[*at] == b'&') {
                    edits.replace(ampersand, b"&amp;");
                }
            }
            Ok(Event::Eof) => break,
            Err(_) if end == start => break,
            Ok(_) | Err(_) => {}
        }
        if let Ok(event) = &event {
            xhtml = Xhtml::after(xhtml, event);
        }
        start = end;
    }

    edits.finish()
}

/// The Atom text construct of `type="xhtml"` a reading is inside: its element's name, and how many
/// elements of that name are open, its own included.
struct Xhtml {
    name: Vec<u8>,
    depth: usize,
}

impl Xhtml {
    const CONSTRUCTS: [&'static [u8]; 5] = [b"title", b"subtitle", b"summary", b"content", b"rights"];

    /// Where a reading is once it has read `event`.
    fn after(xhtml: Option<Self>, event: &Event<'_>) -> Option<Self> {
        match (xhtml, event) {
            (Some(Self { name, depth }), Event::Start(tag)) if tag.name().as_ref() == name => {
                Some(Self { name, depth: depth + 1 })
            }
            (Some(Self { name, depth }), Event::End(tag)) if tag.name().as_ref() == name => {
                (depth > 1).then_some(Self { name, depth: depth - 1 })
            }
            (Some(xhtml), _) => Some(xhtml),
            (None, Event::Start(tag)) => {
                let opens = Self::CONSTRUCTS.contains(&tag.local_name().as_ref())
                    && tag
                        .attributes()
                        .with_checks(false)
                        .flatten()
                        .any(|attribute| attribute.key.as_ref() == b"type" && attribute.value.as_ref() == b"xhtml");
                opens.then(|| Self {
                    name: tag.name().as_ref().to_vec(),
                    depth: 1,
                })
            }
            (None, _) => None,
        }
    }
}

/// A copy of a document, made only once something in it changes.
struct Edits<'a> {
    input: &'a [u8],
    output: Vec<u8>,
    copied: usize,
}

impl<'a> Edits<'a> {
    fn of(input: &'a [u8]) -> Self {
        Self {
            input,
            output: Vec::new(),
            copied: 0,
        }
    }

    /// Write `with` in place of the byte at `at`, which follows every byte replaced so far.
    fn replace(&mut self, at: usize, with: &[u8]) {
        self.output.extend_from_slice(&self.input[self.copied..at]);
        self.output.extend_from_slice(with);
        self.copied = at + 1;
    }

    /// The edited document, or `None` when nothing changed.
    fn finish(mut self) -> Option<Vec<u8>> {
        if self.copied == 0 {
            return None;
        }
        self.output.extend_from_slice(&self.input[self.copied..]);

        Some(self.output)
    }
}

fn trim_start(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());

    &bytes[start..]
}
