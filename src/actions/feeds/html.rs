//! Feed HTML as it's stored and served: cleaned of what a browser could run or load unasked, and
//! read as text where a title needs it.

use std::borrow::Cow;

use ammonia::UrlRelative;
use url::Url;

use super::parse::web_url;

/// Article markup with what a browser could run or load unasked removed: scripts, styles, event
/// handlers, frames and `javascript:` URLs. Relative links and images become absolute. The cleaned
/// markup holds no NUL, which PostgreSQL refuses, since html5ever drops or replaces every one.
pub(super) fn sanitize(html: &str, base: &Url) -> String {
    ammonia::Builder::default()
        .link_rel(Some("noopener noreferrer nofollow"))
        .url_relative(UrlRelative::RewriteWithBase(base.clone()))
        .clean(&framed_links(html, base))
        .to_string()
}

/// Markup with each `<iframe>` whose `src` is a web address replaced by a link to that address. The
/// cleaner drops frames, so an embedded video would otherwise vanish without a trace. What a frame
/// holds goes with it, as a browser showing the frame would never show it. The cleaner still reads
/// the result, so this only has to find frames, not judge what's around them.
fn framed_links<'a>(html: &'a str, base: &Url) -> Cow<'a, str> {
    const OPEN: &str = "<iframe";
    const CLOSE: &str = "</iframe";

    let (mut linked, mut copied, mut from) = (String::new(), 0, 0);
    while let Some(at) = find_ignoring_case(html, OPEN, from) {
        let after_name = at + OPEN.len();
        from = after_name;
        if !html[after_name..].starts_with(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>') {
            continue;
        }
        let (src, tag_length) = frame_source(&html[after_name..]);
        let end = find_ignoring_case(html, CLOSE, after_name + tag_length).map_or(html.len(), |close| {
            html[close..].find('>').map_or(html.len(), |gt| close + gt + 1)
        });

        linked.push_str(&html[copied..at]);
        if let Some(url) = src.and_then(|src| web_url(&decoded(src), base)) {
            let href = ammonia::clean_text(url.as_str());
            linked.push_str(&format!(r#"<a href="{href}">{href}</a>"#));
        }
        (copied, from) = (end, end);
    }
    if copied == 0 {
        return Cow::Borrowed(html);
    }
    linked.push_str(&html[copied..]);

    Cow::Owned(linked)
}

/// Where ASCII `needle` next starts in `haystack`, at `from` or later, in any case.
fn find_ignoring_case(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    haystack.as_bytes()[from..]
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
        .map(|at| from + at)
}

/// The raw `src` of a start tag whose name was just read, and the length of the rest of the tag.
fn frame_source(tag: &str) -> (Option<&str>, usize) {
    let bytes = tag.as_bytes();
    let skip = |at: &mut usize, skipped: fn(u8) -> bool| {
        while bytes.get(*at).is_some_and(|byte| skipped(*byte)) {
            *at += 1;
        }
    };
    let (mut at, mut src) = (0, None);
    loop {
        skip(&mut at, |byte| byte.is_ascii_whitespace() || byte == b'/');
        match bytes.get(at) {
            None => return (src, at),
            Some(b'>') => return (src, at + 1),
            Some(_) => {}
        }
        let name_start = at;
        skip(&mut at, |byte| {
            !byte.is_ascii_whitespace() && !matches!(byte, b'=' | b'>' | b'/')
        });
        let name = &tag[name_start..at];
        skip(&mut at, |byte| byte.is_ascii_whitespace());
        if bytes.get(at) != Some(&b'=') {
            continue;
        }
        at += 1;
        skip(&mut at, |byte| byte.is_ascii_whitespace());
        let value = match bytes.get(at) {
            Some(&quote @ (b'"' | b'\'')) => {
                let start = at + 1;
                let end = tag[start..]
                    .find(char::from(quote))
                    .map_or(tag.len(), |end| start + end);
                at = (end + 1).min(tag.len());
                &tag[start..end]
            }
            _ => {
                let start = at;
                skip(&mut at, |byte| !byte.is_ascii_whitespace() && byte != b'>');
                &tag[start..at]
            }
        };
        if src.is_none() && name.eq_ignore_ascii_case("src") {
            src = Some(value);
        }
    }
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
