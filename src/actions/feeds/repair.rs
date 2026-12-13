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
/// that isn't, and with its `&`s escaped as `escaped` says, outside comments, CDATA, processing
/// instructions and the document type. feed-rs refuses a document over a bad byte or a bare `&`, or
/// drops the text around the `&`, where other readers recover.
fn well_formed(body: &[u8]) -> Cow<'_, [u8]> {
    let text = if declares_utf8(body) {
        match String::from_utf8_lossy(body) {
            Cow::Borrowed(text) => Cow::Borrowed(text.as_bytes()),
            Cow::Owned(text) => Cow::Owned(text.into_bytes()),
        }
    } else {
        Cow::Borrowed(body)
    };

    match escaped(&text) {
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

/// The document with each `&` that starts no reference written `&amp;`, and each `&` inside an Atom
/// text construct of `type="xhtml"` escaped once more, or `None` when nothing changes.
///
/// feed-rs rebuilds such a construct's markup from what it decoded, so its `&lt;code&gt;` would
/// become a live `<code>` and an escaped `&quot;` would end an attribute early. Escaped once more,
/// the rebuilt markup holds the references as written.
fn escaped(xml: &[u8]) -> Option<Vec<u8>> {
    let mut edits = Edits::of(xml);
    let mut xhtml: Option<Xhtml> = None;
    let mut at = 0;
    while let Some(found) = xml[at..].iter().position(|byte| matches!(byte, b'<' | b'&')) {
        let start = at + found;
        at = if xml[start] == b'&' {
            escape(&mut edits, xml, start, xhtml.is_some());
            start + 1
        } else if let Some(length) = unparsed(&xml[start..]) {
            start + length
        } else if let Some(tag) = Tag::read(&xml[start..]) {
            let end = start + tag.length;
            for ampersand in (start..end).filter(|at| xml[*at] == b'&') {
                escape(&mut edits, xml, ampersand, xhtml.is_some());
            }
            xhtml = Xhtml::after(xhtml, &tag);
            end
        } else {
            start + 1
        };
    }

    edits.finish()
}

fn escape(edits: &mut Edits, xml: &[u8], at: usize, in_xhtml: bool) {
    let with: &[u8] = match (is_reference(&xml[at + 1..]), in_xhtml) {
        (true, false) => return,
        (true, true) | (false, false) => b"&amp;",
        (false, true) => b"&amp;amp;",
    };

    edits.replace(at, with);
}

/// The Atom text construct of `type="xhtml"` a scan is inside: its element's name, and how many
/// elements of that name are open, its own included.
#[derive(Clone, Copy)]
struct Xhtml<'a> {
    name: &'a [u8],
    depth: usize,
}

impl<'a> Xhtml<'a> {
    const CONSTRUCTS: [&'static [u8]; 5] = [b"title", b"subtitle", b"summary", b"content", b"rights"];

    /// Where a scan is once it has read `tag`.
    fn after(xhtml: Option<Self>, tag: &Tag<'a>) -> Option<Self> {
        match xhtml {
            Some(Self { name, depth }) if tag.name == name => match (tag.closing, tag.self_closing) {
                (true, _) => (depth > 1).then_some(Self { name, depth: depth - 1 }),
                (false, true) => xhtml,
                (false, false) => Some(Self { name, depth: depth + 1 }),
            },
            Some(_) => xhtml,
            None => {
                let local = tag.name.rsplit(|byte| *byte == b':').next().unwrap_or(tag.name);
                let opens = !tag.closing
                    && !tag.self_closing
                    && Self::CONSTRUCTS.contains(&local)
                    && tag.attribute(b"type") == Some(b"xhtml");
                opens.then_some(Self {
                    name: tag.name,
                    depth: 1,
                })
            }
        }
    }
}

/// A start or end tag: its name, and what follows the name up to its `>`.
struct Tag<'a> {
    length: usize,
    name: &'a [u8],
    closing: bool,
    self_closing: bool,
    attributes: &'a [u8],
}

impl<'a> Tag<'a> {
    /// The tag `xml` starts with, at its `<`, or `None` when no name follows the `<`.
    fn read(xml: &'a [u8]) -> Option<Self> {
        let closing = xml.get(1) == Some(&b'/');
        let name_start = 1 + usize::from(closing);
        let first = *xml.get(name_start)?;
        if !(first.is_ascii_alphabetic() || matches!(first, b'_' | b':') || !first.is_ascii()) {
            return None;
        }
        let name_length = xml[name_start..]
            .iter()
            .position(|byte| byte.is_ascii_whitespace() || matches!(byte, b'/' | b'>'))
            .unwrap_or(xml.len() - name_start);
        let rest = name_start + name_length;
        // A quoted value may hold a `>`...
        let mut quote = None;
        let end = xml[rest..].iter().position(|&byte| match quote {
            Some(open) => {
                if byte == open {
                    quote = None;
                }
                false
            }
            None if matches!(byte, b'"' | b'\'') => {
                quote = Some(byte);
                false
            }
            None => byte == b'>',
        });
        let (attributes, length) = match end {
            Some(end) => (&xml[rest..rest + end], rest + end + 1),
            None => (&xml[rest..], xml.len()),
        };

        Some(Self {
            length,
            name: &xml[name_start..rest],
            closing,
            self_closing: attributes.last() == Some(&b'/'),
            attributes,
        })
    }

    /// The raw value of the attribute named `wanted`.
    fn attribute(&self, wanted: &[u8]) -> Option<&'a [u8]> {
        let mut rest = self.attributes;
        loop {
            rest = trim_start(rest);
            let name_length = rest
                .iter()
                .position(|byte| byte.is_ascii_whitespace() || matches!(byte, b'=' | b'/'))
                .unwrap_or(rest.len());
            let name = &rest[..name_length];
            let value = trim_start(trim_start(&rest[name_length..]).strip_prefix(b"=")?);
            let (&quote, value) = value.split_first().filter(|(quote, _)| matches!(quote, b'"' | b'\''))?;
            let end = value.iter().position(|byte| *byte == quote)?;
            if name == wanted {
                return Some(&value[..end]);
            }
            rest = &value[end + 1..];
        }
    }
}

/// The length of a section starting at `<` whose text an `&` can't break: a comment, CDATA, a
/// processing instruction or a document type, whose internal subset declares entities. `None` for
/// anything else.
fn unparsed(xml: &[u8]) -> Option<usize> {
    let sections: [(&[u8], &[u8]); 3] = [(b"<!--", b"-->"), (b"<![CDATA[", b"]]>"), (b"<?", b"?>")];
    if let Some((open, close)) = sections.into_iter().find(|(open, _)| xml.starts_with(open)) {
        return Some(find(&xml[open.len()..], close).map_or(xml.len(), |end| open.len() + end + close.len()));
    }
    if !xml.starts_with(b"<!") {
        return None;
    }
    // A section that never closes runs to the end, so the next `<!` isn't read through again...
    let Some(end) = xml.iter().position(|byte| *byte == b'>') else {
        return Some(xml.len());
    };
    if !xml[..end].contains(&b'[') {
        return Some(end + 1);
    }

    Some(find(xml, b"]>").map_or(xml.len(), |end| end + 2))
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
