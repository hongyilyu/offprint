//! Repairing a fetched body that feed-rs would refuse but other feed readers read, before feed-rs
//! reads it. Like the parse itself, the repair runs only in a parser child, whose limits bound it.
//! Only `is_reference` also runs in the server, for an OPML import.

use std::borrow::Cow;
use std::ops::Range;

use encoding_rs::{Encoding, ISO_2022_JP, UTF_8, UTF_16LE};
use quick_xml::events::Event;
use quick_xml::reader::Reader;
use serde_json::Value;

const BYTE_ORDER_MARK: &[u8] = b"\xEF\xBB\xBF";

/// The body as feed-rs should read it: a JSON Feed without a byte order mark, which serde_json
/// refuses, and with its numeric item ids as text, and an XML document as `well_formed` reads and
/// repairs it.
pub fn body<'a>(body: &'a [u8], charset: Option<&str>) -> Cow<'a, [u8]> {
    let unmarked = body.strip_prefix(BYTE_ORDER_MARK).unwrap_or(body);
    match trim_start(unmarked).first() {
        Some(b'{') => json_ids_as_text(unmarked).map_or(Cow::Borrowed(unmarked), Cow::Owned),
        Some(b'<') => well_formed(body, charset),
        _ => Cow::Borrowed(body),
    }
}

/// An XML document as UTF-8, with its `&`s escaped as `escaped` says, outside comments, CDATA,
/// processing instructions and the document type. feed-rs refuses a document over a bad byte or a
/// bare `&`, or drops the text around the `&`, where other readers recover.
///
/// The bytes are read as feed readers do, in the first of these that applies: the encoding the
/// document declares, which quick-xml lets override a byte order mark; a UTF-8 byte order mark; UTF-8
/// when the bytes are valid UTF-8, unless `needs_its_charset` says they are UTF-16 or ISO-2022-JP
/// text; the `charset` the response named; and else UTF-8 with U+FFFD for each byte that isn't. It
/// repairs only what feed-rs would misread or refuse, so a document that declares an encoding other
/// than UTF-8 is left for feed-rs to read.
fn well_formed<'a>(body: &'a [u8], charset: Option<&str>) -> Cow<'a, [u8]> {
    let named = charset
        .and_then(|label| Encoding::for_label(label.as_bytes()))
        .filter(|encoding| *encoding != UTF_8 && !body.starts_with(BYTE_ORDER_MARK));
    let text = match (declared_encoding(body), named) {
        (Some(declared), _) if declared != UTF_8 => Cow::Borrowed(body),
        (None, Some(encoding)) if std::str::from_utf8(body).is_err() || needs_its_charset(body, encoding) => {
            Cow::Owned(encoding.decode_without_bom_handling(body).0.into_owned().into_bytes())
        }
        _ => match String::from_utf8_lossy(body) {
            Cow::Borrowed(text) => Cow::Borrowed(text.as_bytes()),
            Cow::Owned(text) => Cow::Owned(text.into_bytes()),
        },
    };

    match escaped(&text) {
        Some(escaped) => Cow::Owned(escaped),
        None => text,
    }
}

/// Whether bytes that are valid UTF-8 are text in `encoding` all the same, as the bytes show for the two
/// encodings that aren't ASCII-compatible and decode to text. `body` sends here only a document whose first
/// byte past ASCII whitespace is `<`. So UTF-16 arrives only little-endian, without a byte order mark, with
/// `<` and a NUL past that whitespace. The same document in big-endian starts with a NUL and never arrives.
/// ISO-2022-JP is seven-bit and enters its kanji with an ESC, so a seven-bit body with an ESC is read in
/// it, even where its decoder flags a sequence. A body with one byte over 0x7F, such as a UTF-8 `©`, stays
/// UTF-8.
fn needs_its_charset(body: &[u8], encoding: &'static Encoding) -> bool {
    if encoding == UTF_16LE {
        trim_start(body).starts_with(b"<\0")
    } else if encoding == ISO_2022_JP {
        body.is_ascii() && body.contains(&0x1b)
    } else {
        false
    }
}

/// The encoding an XML document declares, as quick-xml, which feed-rs reads with, finds it: the
/// first declaration anywhere in the document that names an encoding it knows.
fn declared_encoding(body: &[u8]) -> Option<&'static Encoding> {
    let mut reader = Reader::from_reader(body);
    loop {
        match reader.read_event() {
            Ok(Event::Decl(declaration)) => {
                let label = declaration.encoding().and_then(Result::ok);
                if let Some(encoding) = label.and_then(|label| Encoding::for_label(&label)) {
                    return Some(encoding);
                }
            }
            Ok(Event::Eof) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

/// The document with each `&` that starts no reference written `&amp;`, and inside an Atom text
/// construct of `type="xhtml"` each `&` escaped once more and each CDATA section written as text
/// escaped twice, or `None` when nothing changes.
///
/// feed-rs rebuilds such a construct's markup from what it decoded, and from a CDATA section's text
/// as it stands, so its `&lt;code&gt;` would become a live `<code>`, an escaped `&quot;` would end an
/// attribute early, and CDATA's `<b>` would turn bold. Escaped once more, the rebuilt markup holds
/// the references as written, and the CDATA's text as text.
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
            Ok(Event::Text(_) | Event::GeneralRef(_) | Event::Start(_) | Event::End(_)) => {
                for ampersand in (start..end).filter(|at| xml[*at] == b'&') {
                    escape(&mut edits, xml, ampersand, xhtml.is_some());
                }
            }
            Ok(Event::CData(_)) if xhtml.is_some() => {
                let text = &xml[start + b"<![CDATA[".len()..end - b"]]>".len()];
                edits.replace(start..end, &escaped_twice(text));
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

fn escape(edits: &mut Edits, xml: &[u8], at: usize, in_xhtml: bool) {
    let with: &[u8] = match (is_reference(&xml[at + 1..]), in_xhtml) {
        (true, false) => return,
        (true, true) | (false, false) => b"&amp;",
        (false, true) => b"&amp;amp;",
    };

    edits.replace(at..at + 1, with);
}

fn escaped_twice(text: &[u8]) -> Vec<u8> {
    let mut escaped = Vec::with_capacity(text.len());
    for &byte in text {
        match byte {
            b'&' => escaped.extend_from_slice(b"&amp;amp;"),
            b'<' => escaped.extend_from_slice(b"&amp;lt;"),
            b'>' => escaped.extend_from_slice(b"&amp;gt;"),
            _ => escaped.push(byte),
        }
    }

    escaped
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

/// Whether the text after an `&` is the rest of a reference: a name, `#` and digits, or `#x` and hex
/// digits, ended by `;`. An OPML import reads a bare `&` by the same rule.
pub(crate) fn is_reference(rest: &[u8]) -> bool {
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

/// A JSON Feed whose numeric item ids are strings, as the spec asks a reader to coerce them, or `None`
/// when it has none. feed-rs refuses the whole feed over one.
fn json_ids_as_text(body: &[u8]) -> Option<Vec<u8>> {
    // Reading a document twice costs memory, so only one that may hold a numeric id is read twice...
    if !has_numeric_id(body) {
        return None;
    }
    let mut feed: Value = serde_json::from_slice(body).ok()?;
    let mut changed = false;
    for item in feed.get_mut("items")?.as_array_mut()? {
        if let Some(id) = item.get_mut("id").filter(|id| id.is_number()) {
            *id = Value::String(id.to_string());
            changed = true;
        }
    }

    changed.then(|| serde_json::to_vec(&feed).expect("a JSON value serializes"))
}

/// Whether the document holds `"id"` followed by a colon and a number anywhere.
fn has_numeric_id(body: &[u8]) -> bool {
    body.windows(4)
        .enumerate()
        .filter(|(_, window)| *window == b"\"id\"")
        .any(|(at, _)| {
            let mut rest = body[at + 4..].iter().copied().skip_while(u8::is_ascii_whitespace);
            rest.next() == Some(b':')
                && rest
                    .find(|byte| !byte.is_ascii_whitespace())
                    .is_some_and(|byte| byte == b'-' || byte.is_ascii_digit())
        })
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

    /// Write `with` in place of the bytes in `range`, which follow every byte replaced so far.
    fn replace(&mut self, range: Range<usize>, with: &[u8]) {
        self.output.extend_from_slice(&self.input[self.copied..range.start]);
        self.output.extend_from_slice(with);
        self.copied = range.end;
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
