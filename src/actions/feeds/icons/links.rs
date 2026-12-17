//! The icons a site page links to with `<link>`, ranked by how well each would fill a 64 px icon.

use url::{Position, Url};

use crate::actions::feeds::html::{attribute, decoded};
use crate::actions::feeds::icons::TARGET_PX;
use crate::actions::feeds::parse::web_url;
use crate::models::Feed;

/// The most icon links one page gives.
pub const MOST_LINKS: usize = 3;

/// The icon links a site page declares, best first and at most three, resolved against `base`, the URL
/// that answered the page. A `<link>` anywhere in the page counts, and `<base href>` is ignored. Links
/// to SVG, `mask-icon` links, links that aren't to http(s) and links whose URL is over
/// `Feed::MAX_URL_BYTES` are left out. One of the last kind would make the server refuse the child's
/// whole answer.
///
/// An icon URL is given without its fragment, and one that is then the page's own URL is left out: a
/// browser fetches nothing for an empty `href`, and the page is never its own icon. So `href="#top"`
/// gives nothing, and `/a.png#1` and `/a.png#2` are one icon.
///
/// Call this only in an icon child, never in the server, which asks for it with `child::page_icons`.
/// The cleaner builds the page's whole tree before it drops anything, and a hostile page can make that
/// tree cost gigabytes.
pub fn page_icons(html: &str, base: &Url) -> Vec<Url> {
    let mut cleaner = ammonia::Builder::empty();
    cleaner
        .add_tags(["link"])
        .add_tag_attributes("link", ["rel", "href", "sizes", "type", "media"]);
    let cleaned = cleaner.clean(html).to_string();

    // In what the cleaner writes, `<link ` only ever starts a link, and a `>` in an attribute value is
    // written `&gt;`, so the first `>` after it ends the tag.
    let mut tags: Vec<_> = cleaned
        .match_indices("<link ")
        .filter_map(|(at, _)| {
            let end = cleaned[at..].find('>').map_or(cleaned.len(), |gt| at + gt + 1);
            let tag = &cleaned[at..end];
            Some((rank(tag)?, tag))
        })
        .collect();
    // Stable, so document order breaks ties.
    tags.sort_by_key(|&(rank, _)| rank);

    let mut icons = Vec::with_capacity(MOST_LINKS);
    for url in tags.into_iter().filter_map(|(_, tag)| icon_url(tag, base)) {
        if !icons.contains(&url) {
            icons.push(url);
        }
        if icons.len() == MOST_LINKS {
            break;
        }
    }

    icons
}

/// The ranking's buckets, best first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Bucket {
    /// Sized at 64 px or more.
    Large,
    /// An apple-touch icon without sizes, which Apple's guidance makes 180 px.
    Touch,
    /// Any other icon without sizes.
    Unsized,
    /// Sized under 64 px.
    Small,
}

/// Where a `<link>` start tag, as the cleaner writes it, ranks among the page's icon links, or `None`
/// when it isn't one: by bucket, then a link without `media` before one with it, since that one is
/// meant for some screens only, then the size closest to 64 px. Values aren't decoded, since no escape
/// can make or unmake a rel token or a size.
fn rank(tag: &str) -> Option<(Bucket, bool, u32)> {
    let rel = attribute(tag, "rel")?;
    let touch = has_token(rel, &["apple-touch-icon", "apple-touch-icon-precomposed"]);
    if !touch && !has_token(rel, &["icon"]) {
        return None;
    }

    let side = attribute(tag, "sizes").and_then(largest_side);
    let bucket = match side {
        Some(side) if side >= TARGET_PX => Bucket::Large,
        Some(_) => Bucket::Small,
        None if touch => Bucket::Touch,
        None => Bucket::Unsized,
    };
    let media = attribute(tag, "media").is_some();

    Some((bucket, media, side.map_or(0, |side| side.abs_diff(TARGET_PX))))
}

/// The URL an icon link's start tag points to, or `None` when it's not one offprint could use. A
/// link is to SVG when its `type`, up to any `;` and trimmed, is `image/svg+xml`, or when it has no
/// `type`, or a blank one, and its path ends in `.svg`, both compared in any case. A link with any
/// other `type` is kept whatever its path. The `type`'s escapes are not decoded, since none is in a
/// valid one.
fn icon_url(tag: &str, base: &Url) -> Option<Url> {
    let mut url = web_url(&decoded(attribute(tag, "href")?), base)?;
    url.set_fragment(None);
    if url[..Position::AfterQuery] == base[..Position::AfterQuery] || url.as_str().len() > Feed::MAX_URL_BYTES {
        return None;
    }

    let essence = attribute(tag, "type")
        .map(|kind| kind.split_once(';').map_or(kind, |(essence, _)| essence).trim())
        .filter(|essence| !essence.is_empty());
    let svg = match essence {
        Some(essence) => essence.eq_ignore_ascii_case("image/svg+xml"),
        None => url
            .path()
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("svg")),
    };

    (!svg).then_some(url)
}

/// Whether a `rel` value holds one of `tokens`, which HTML compares without regard to ASCII case.
fn has_token(rel: &str, tokens: &[&str]) -> bool {
    rel.split_ascii_whitespace()
        .any(|token| tokens.iter().any(|wanted| token.eq_ignore_ascii_case(wanted)))
}

/// The largest shorter side among the sizes a `sizes` value lists, such as `16x16 32x32`, or `None`
/// when it lists none it can read, such as `any`. An ICO decodes to its largest image, so the largest
/// size is the one that counts.
fn largest_side(sizes: &str) -> Option<u32> {
    sizes
        .split_ascii_whitespace()
        .filter_map(|size| {
            let (width, height) = size.split_once(['x', 'X'])?;
            let side = width.parse::<u32>().ok()?.min(height.parse().ok()?);
            (side > 0).then_some(side)
        })
        .max()
}
