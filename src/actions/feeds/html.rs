//! Feed HTML as it's stored and served: cleaned of what a browser could run or load unasked, and
//! read as text where a title needs it.

use ammonia::UrlRelative;
use url::Url;

use super::parse::web_url;

/// The most times a body is unwrapped and cleaned again. Each round reads as markup what a frame or a
/// `<noscript>` held as raw text in the round before, such as a frame a `<noscript>` held; what one
/// still holds after the last round shows as text. Each round parses the whole body again, and
/// html5ever's cost grows with the square of nesting depth, so the bound stays at what real feeds need:
/// a frame in a `<noscript>`, or a frame after a frame written as if it closed itself.
const UNWRAPS: usize = 2;

/// Article markup with what a browser could run or load unasked removed: scripts, styles, event
/// handlers, frames, `javascript:` URLs and images a pixel or less across. Relative links and images
/// become absolute. The cleaned markup holds no NUL, which PostgreSQL refuses, since html5ever drops or
/// replaces every one.
pub(super) fn sanitize(html: &str, base: &Url) -> String {
    let mut framed = cleaner(base);
    framed
        .add_tags(["iframe", "noscript"])
        .add_tag_attributes("iframe", ["src", "width", "height"]);

    let mut cleaned = framed.clean(html).to_string();
    for _ in 0..UNWRAPS {
        match unwrapped(&cleaned, base) {
            Some(unwrapped) => cleaned = framed.clean(&unwrapped).to_string(),
            None => return without_pixels(&cleaned),
        }
    }

    without_pixels(&cleaner(base).clean(&cleaned).to_string())
}

fn cleaner(base: &Url) -> ammonia::Builder<'static> {
    let mut cleaner = ammonia::Builder::default();
    cleaner
        .link_rel(Some("noopener noreferrer nofollow"))
        .url_relative(UrlRelative::RewriteWithBase(base.clone()));

    cleaner
}

/// Cleaned markup with each frame and `<noscript>` the cleaner kept replaced by the raw text it held,
/// a frame's after a link to its `src` when that's a web address and the frame is more than a pixel
/// across, or `None` when it kept neither. The cleaner drops both: an embedded video would vanish
/// without a trace, a frame written as if it closed itself holds the rest of the article, and a lazily
/// loaded image's fallback would show as escaped markup. A frame that held something links from a line
/// of its own, so the link doesn't run into its fallback text; a line break, unlike a paragraph, doesn't
/// split the paragraph the frame sat in. What this returns holds raw
/// text, so it must be cleaned again.
///
/// The cleaner writes a `<` in text and in attribute values as `&lt;` and a `"` in a value as `&quot;`,
/// so in what it writes a `<` starts a tag, and the raw text of a frame or a `<noscript>`, which it
/// doesn't escape, ends at the element's first end tag.
fn unwrapped(cleaned: &str, base: &Url) -> Option<String> {
    let mut unwrapped = String::new();
    let (mut copied, mut from) = (0, 0);
    while let Some(found) = cleaned[from..].find('<') {
        let at = from + found;
        let rest = &cleaned[at..];
        let Some(name) = ["iframe", "noscript"]
            .into_iter()
            .find(|name| rest[1..].starts_with(name) && rest[1 + name.len()..].starts_with([' ', '>']))
        else {
            from = at + 1;
            continue;
        };
        let held = at + rest.find('>').map_or(rest.len(), |gt| gt + 1);
        let close = format!("</{name}>");
        let end = cleaned[held..].find(&close).map_or(cleaned.len(), |end| held + end);
        let text = &cleaned[held..end];

        unwrapped.push_str(&cleaned[copied..at]);
        if let Some(url) = frame_link(&cleaned[at..held], base).filter(|_| name == "iframe") {
            let href = ammonia::clean_text(url.as_str());
            let link = format!(r#"<a href="{href}">{href}</a>"#);
            if text.trim().is_empty() {
                unwrapped.push_str(&link);
            } else {
                unwrapped.push_str(&format!("<br>{link}<br>"));
            }
        }
        unwrapped.push_str(text);
        copied = (end + close.len()).min(cleaned.len());
        from = copied;
    }
    if copied == 0 {
        return None;
    }
    unwrapped.push_str(&cleaned[copied..]);

    Some(unwrapped)
}

/// Where a frame's start tag, as the cleaner writes it, links to: its `src`, when that's a web address
/// and the frame is more than a pixel across.
fn frame_link(tag: &str, base: &Url) -> Option<Url> {
    attribute(tag, "src")
        .filter(|_| !is_pixel(tag))
        .and_then(|src| web_url(&decoded(src), base))
}

/// Cleaned markup without its images a pixel or less across, which show nothing and are there to tell
/// a tracker the article was read. In what the cleaner writes, `<img ` only ever starts an image, and a
/// `>` in an attribute value is written `&gt;`, so the first `>` after it ends the tag.
fn without_pixels(cleaned: &str) -> String {
    let mut kept = String::with_capacity(cleaned.len());
    let mut copied = 0;
    for (at, _) in cleaned.match_indices("<img ") {
        let end = cleaned[at..].find('>').map_or(cleaned.len(), |gt| at + gt + 1);
        if is_pixel(&cleaned[at..end]) {
            kept.push_str(&cleaned[copied..at]);
            copied = end;
        }
    }
    kept.push_str(&cleaned[copied..]);

    kept
}

/// Whether a start tag, as the cleaner writes it, is a pixel or less across.
fn is_pixel(tag: &str) -> bool {
    ["width", "height"]
        .into_iter()
        .any(|side| attribute(tag, side).is_some_and(|length| matches!(length.trim(), "0" | "1")))
}

/// The value of the attribute `name` in a start tag as the cleaner writes it: ` name="value"`, with
/// any `"` in the value written `&quot;`. Split at each `"`, the tag alternates between what stands
/// before a value and the value, so a value that itself ends in ` name=` isn't taken for the name.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let named = format!(" {name}=");
    let mut pieces = tag.split('"');
    while let (Some(before), Some(value)) = (pieces.next(), pieces.next()) {
        if before.ends_with(&named) {
            return Some(value);
        }
    }

    None
}

/// What an entry too long to keep shows instead: a note, and a link to the entry when it has one.
pub(super) fn too_long(url: Option<&Url>, base: &Url) -> String {
    let link = url.map_or(String::new(), |url| {
        format!(
            r#" <a href="{}">Read it on its site.</a>"#,
            ammonia::clean_text(url.as_str())
        )
    });

    sanitize(&format!("<p>This article is too long to show here.{link}</p>"), base)
}

/// The text of HTML: its tags dropped and its character references decoded once.
pub(super) fn decoded(html: &str) -> String {
    // With no tags allowed, the cleaner's output is text whose only escapes are these four...
    ammonia::Builder::empty()
        .clean(html)
        .to_string()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", "\u{a0}")
        .replace("&amp;", "&")
}
