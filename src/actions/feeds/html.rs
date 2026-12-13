//! Feed HTML as it's stored and served: cleaned of what a browser could run or load unasked, and
//! read as text where a title needs it.

use ammonia::UrlRelative;
use url::Url;

use super::parse::web_url;

/// Article markup with what a browser could run or load unasked removed: scripts, styles, event
/// handlers, frames and `javascript:` URLs. Relative links and images become absolute. The cleaned
/// markup holds no NUL, which PostgreSQL refuses, since html5ever drops or replaces every one.
pub(super) fn sanitize(html: &str, base: &Url) -> String {
    let cleaned = cleaner(base)
        .add_tags(["iframe"])
        .add_tag_attributes("iframe", ["src", "width", "height"])
        .clean(html)
        .to_string();

    match framed_links(&cleaned, base) {
        Some(linked) => cleaner(base).clean(&linked).to_string(),
        None => cleaned,
    }
}

fn cleaner(base: &Url) -> ammonia::Builder<'static> {
    let mut cleaner = ammonia::Builder::default();
    cleaner
        .link_rel(Some("noopener noreferrer nofollow"))
        .url_relative(UrlRelative::RewriteWithBase(base.clone()));

    cleaner
}

/// Cleaned markup with each frame the cleaner kept replaced by a link to its `src`, when that's a web
/// address and the frame is more than a pixel across, followed by what the frame held, or `None` when
/// it kept no frame. The cleaner drops
/// frames, so an embedded video would otherwise vanish without a trace, and a frame written as if it
/// closed itself holds the rest of the article. What this returns still holds a frame's raw text, so
/// it must be cleaned again.
///
/// The cleaner writes a `<` in text and in attribute values as `&lt;` and a `"` in a value as `&quot;`,
/// so in what it writes `<iframe` starts a frame and nothing else, and a frame's raw text, which it
/// doesn't escape, ends at the first `</iframe>`.
fn framed_links(cleaned: &str, base: &Url) -> Option<String> {
    const OPEN: &str = "<iframe";
    const CLOSE: &str = "</iframe>";

    let mut rest = cleaned;
    let mut linked = String::new();
    while let Some(at) = rest.find(OPEN) {
        let held = at + rest[at..].find('>').map_or(rest.len() - at, |gt| gt + 1);
        let close = held + rest[held..].find(CLOSE).unwrap_or(rest.len() - held);
        let tag = &rest[at..held];
        let hidden = ["width", "height"]
            .into_iter()
            .any(|side| attribute(tag, side).is_some_and(|length| matches!(length.trim(), "0" | "1")));
        let src = attribute(tag, "src")
            .filter(|_| !hidden)
            .and_then(|src| web_url(&decoded(src), base));

        linked.push_str(&rest[..at]);
        if let Some(url) = src {
            let href = ammonia::clean_text(url.as_str());
            linked.push_str(&format!(r#"<a href="{href}">{href}</a>"#));
        }
        linked.push_str(&rest[held..close]);
        rest = &rest[(close + CLOSE.len()).min(rest.len())..];
    }
    if rest.len() == cleaned.len() {
        return None;
    }
    linked.push_str(rest);

    Some(linked)
}

/// The value of the attribute `name` in a start tag as the cleaner writes it: ` name="value"`, with
/// any `"` in the value written `&quot;`.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let start = tag.find(&format!(r#" {name}=""#))? + name.len() + 3;

    tag[start..].split_once('"').map(|(value, _)| value)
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
