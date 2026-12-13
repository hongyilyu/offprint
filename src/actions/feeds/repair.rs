//! Repairing a fetched body that feed-rs would refuse but other feed readers read, before feed-rs
//! reads it. Like the parse itself, this runs only in a parser child, whose limits bound it.

use std::borrow::Cow;

use serde_json::Value;

/// The body as feed-rs should read it: a JSON Feed with its numeric item ids as text, and an XML
/// document as well-formed as `well_formed` makes it.
pub fn body(body: &[u8]) -> Cow<'_, [u8]> {
    match first_byte(body) {
        Some(b'{') => json_ids_as_text(body).map_or(Cow::Borrowed(body), Cow::Owned),
        Some(b'<') => well_formed(body),
        _ => Cow::Borrowed(body),
    }
}

/// The first byte after a UTF-8 byte order mark and any whitespace.
fn first_byte(body: &[u8]) -> Option<u8> {
    trim_start(body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body))
        .first()
        .copied()
}

/// An XML document that declares UTF-8 or no encoding as valid UTF-8, with U+FFFD for each byte
/// that isn't, and with each `&` that starts no reference escaped outside comments, CDATA,
/// processing instructions and the document type. feed-rs refuses a document over either one, or
/// drops the text around a bare `&`, where other readers recover.
fn well_formed(body: &[u8]) -> Cow<'_, [u8]> {
    let text = if declares_utf8(body) {
        match String::from_utf8_lossy(body) {
            Cow::Borrowed(text) => Cow::Borrowed(text.as_bytes()),
            Cow::Owned(text) => Cow::Owned(text.into_bytes()),
        }
    } else {
        Cow::Borrowed(body)
    };

    match escaped_ampersands(&text) {
        Some(escaped) => Cow::Owned(escaped),
        None => text,
    }
}

/// Whether an XML document declares UTF-8 or no encoding at all, which XML reads as UTF-8.
fn declares_utf8(body: &[u8]) -> bool {
    let body = trim_start(body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body));
    let Some(declaration) = body.strip_prefix(b"<?xml") else {
        return true;
    };
    let declaration = &declaration[..find(declaration, b"?>").unwrap_or(declaration.len())];
    let Some(at) = find(declaration, b"encoding") else {
        return true;
    };
    let Some(value) = trim_start(&declaration[at + b"encoding".len()..]).strip_prefix(b"=") else {
        return true;
    };
    let Some((&quote, value)) = trim_start(value).split_first() else {
        return true;
    };
    let name = &value[..value.iter().position(|byte| *byte == quote).unwrap_or(value.len())];

    name.eq_ignore_ascii_case(b"utf-8") || name.eq_ignore_ascii_case(b"utf8")
}

/// The document with each `&` that starts no reference written `&amp;`, or `None` when it has none.
fn escaped_ampersands(xml: &[u8]) -> Option<Vec<u8>> {
    let mut edits = Edits::of(xml);
    let mut at = 0;
    while let Some(found) = xml[at..].iter().position(|byte| matches!(byte, b'<' | b'&')) {
        let start = at + found;
        at = match xml[start] {
            b'&' => {
                if !is_reference(&xml[start + 1..]) {
                    edits.replace(start, b"&amp;");
                }
                start + 1
            }
            _ => start + unparsed(&xml[start..]).unwrap_or(1),
        };
    }

    edits.finish()
}

/// The length of a section starting at `<` whose text an `&` can't break: a comment, CDATA, a
/// processing instruction or a document type, whose internal subset declares entities. `None` for
/// anything else.
fn unparsed(xml: &[u8]) -> Option<usize> {
    let sections: [(&[u8], &[u8]); 3] = [(b"<!--", b"-->"), (b"<![CDATA[", b"]]>"), (b"<?", b"?>")];
    let (open, close) = sections
        .into_iter()
        .find(|(open, _)| xml.starts_with(open))
        .or_else(|| {
            let declaration = &xml[..xml.iter().position(|byte| *byte == b'>')?];
            let subset = declaration.contains(&b'[');
            xml.starts_with(b"<!")
                .then_some((&b"<!"[..], if subset { &b"]>"[..] } else { &b">"[..] }))
        })?;

    Some(find(&xml[open.len()..], close).map_or(xml.len(), |end| open.len() + end + close.len()))
}

/// Whether the text after an `&` is the rest of a reference: a name, `#` and digits, or `#x` and hex
/// digits, ended by `;`.
pub(super) fn is_reference(rest: &[u8]) -> bool {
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
    // Reading the whole document twice costs memory, so only one that may hold a numeric id is...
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

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

fn trim_start(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());

    &bytes[start..]
}
