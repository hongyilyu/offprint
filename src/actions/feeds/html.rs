//! Feed HTML as it's stored and served: cleaned of what a browser could run or load unasked, and
//! read as text where a title needs it.

use ammonia::UrlRelative;
use url::Url;

use super::parse::web_url;

/// Article markup with what a browser could run or load unasked removed: scripts, styles, event
/// handlers, frames, `javascript:` URLs and images a pixel or less across. Relative links and images
/// become absolute. The cleaned markup holds no NUL, which PostgreSQL refuses, since html5ever drops or
/// replaces every one.
pub(super) fn sanitize(html: &str, base: &Url) -> String {
    let mut framed = cleaner(base);
    framed
        .add_tags(["iframe"])
        .add_tag_attributes("iframe", ["src", "width", "height"]);

    let cleaned = framed.clean(html).to_string();
    let cleaned = match unwrapped(&cleaned, base) {
        Some(unwrapped) => cleaner(base).clean(&unwrapped).to_string(),
        None => cleaned,
    };

    without_pixels(&cleaned)
}

/// The cleaner, which drops a `<noscript>` with what it holds, a lazily loaded image's fallback that
/// it would otherwise show as escaped markup.
fn cleaner(base: &Url) -> ammonia::Builder<'static> {
    let mut cleaner = ammonia::Builder::default();
    cleaner
        .link_rel(Some("noopener noreferrer nofollow"))
        .url_relative(UrlRelative::RewriteWithBase(base.clone()))
        .add_clean_content_tags(["noscript"]);

    cleaner
}

/// Cleaned markup with each frame the cleaner kept replaced by a link to its `src`, when that's a web
/// address and the frame is more than a pixel across, and the raw text it held, or `None` when it kept
/// none. The cleaner drops a frame, so an embedded video would vanish without a trace, and a frame
/// written as if it closed itself holds the rest of the article. What this returns holds raw text, so
/// it must be cleaned again.
///
/// The cleaner writes a `<` in text and in attribute values as `&lt;` and a `"` in a value as `&quot;`,
/// so in what it writes a `<` starts a tag, and the raw text of a frame, which it doesn't escape, ends
/// at the frame's first end tag.
fn unwrapped(cleaned: &str, base: &Url) -> Option<String> {
    const OPEN: &str = "<iframe";
    const CLOSE: &str = "</iframe>";
    let mut unwrapped = String::new();
    let (mut copied, mut from) = (0, 0);
    while let Some(found) = cleaned[from..].find(OPEN) {
        let at = from + found;
        let rest = &cleaned[at..];
        if !rest[OPEN.len()..].starts_with([' ', '>']) {
            from = at + 1;
            continue;
        }
        let held = at + rest.find('>').map_or(rest.len(), |gt| gt + 1);
        let end = cleaned[held..].find(CLOSE).map_or(cleaned.len(), |end| held + end);

        unwrapped.push_str(&cleaned[copied..at]);
        if let Some(url) = frame_link(&cleaned[at..held], base) {
            let href = ammonia::clean_text(url.as_str());
            unwrapped.push_str(&format!(r#"<a href="{href}">{href}</a>"#));
        }
        unwrapped.push_str(&cleaned[held..end]);
        copied = (end + CLOSE.len()).min(cleaned.len());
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
