//! The icons a site page links to with `<link>`, ranked by how well each would fill a 64 px icon.

use ammonia::UrlRelative;
use url::Url;

use crate::actions::feeds::html::{attribute, decoded};
use crate::actions::feeds::parse::web_url;

/// The most icon links one page gives.
const MOST_LINKS: usize = 3;
/// The side, in pixels, of the icon offprint stores.
const TARGET_PX: u32 = 64;

/// The icon links a site page declares, best first and at most three, resolved against `base`, the URL
/// that answered the page. A `<link>` anywhere in the page counts, and `<base href>` is ignored. Links
/// to SVG, `mask-icon` links and links that aren't to http(s) are left out.
///
/// Call this only in an icon child, never in the server. The cleaner builds the page's whole tree
/// before it drops anything, and a hostile page can make that tree cost gigabytes.
pub fn page_icons(html: &str, base: &Url) -> Vec<Url> {
    let mut cleaner = ammonia::Builder::empty();
    cleaner
        .add_tags(["link"])
        .add_tag_attributes("link", ["rel", "href", "sizes", "type", "media"])
        .url_relative(UrlRelative::RewriteWithBase(base.clone()));
    let cleaned = cleaner.clean(html).to_string();

    // In what the cleaner writes, `<link ` only ever starts a link, and a `>` in an attribute value is
    // written `&gt;`, so the first `>` after it ends the tag.
    let mut links: Vec<Link> = cleaned
        .match_indices("<link ")
        .filter_map(|(at, _)| {
            let end = cleaned[at..].find('>').map_or(cleaned.len(), |gt| at + gt + 1);
            Link::read(&cleaned[at..end], base)
        })
        .collect();
    links.sort_by_key(Link::rank);

    let mut icons = Vec::with_capacity(MOST_LINKS);
    for link in links {
        if !icons.contains(&link.url) {
            icons.push(link.url);
        }
        if icons.len() == MOST_LINKS {
            break;
        }
    }

    icons
}

/// One icon link, as the ranking sees it.
struct Link {
    url: Url,
    bucket: Bucket,
    /// The largest shorter side among the sizes the link lists.
    side: Option<u32>,
    media: bool,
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

impl Link {
    /// The icon link a `<link>` start tag, as the cleaner writes it, declares, or `None` when it's not
    /// an icon offprint could use. Values are read as written, since none of the cleaner's escapes is in
    /// a valid rel token, size or type, except the `href`, whose `&` is written `&amp;`.
    fn read(tag: &str, base: &Url) -> Option<Self> {
        let rel = attribute(tag, "rel")?;
        let touch = has_token(rel, &["apple-touch-icon", "apple-touch-icon-precomposed"]);
        if !touch && !has_token(rel, &["icon"]) {
            return None;
        }
        let url = web_url(&decoded(attribute(tag, "href")?), base)?;
        let declared = attribute(tag, "type").map(str::trim).filter(|kind| !kind.is_empty());
        let svg = match declared {
            Some(kind) => kind.eq_ignore_ascii_case("image/svg+xml"),
            None => url
                .path()
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("svg")),
        };
        if svg {
            return None;
        }

        let side = attribute(tag, "sizes").and_then(largest_side);
        let bucket = match side {
            Some(side) if side >= TARGET_PX => Bucket::Large,
            Some(_) => Bucket::Small,
            None if touch => Bucket::Touch,
            None => Bucket::Unsized,
        };

        Some(Self {
            url,
            bucket,
            side,
            media: attribute(tag, "media").is_some(),
        })
    }

    /// Where the link ranks: by bucket, then a link without `media` before one with it, since that one
    /// is meant for some screens only, then the size closest to 64 px. The sort is stable, so document
    /// order breaks ties.
    fn rank(&self) -> (Bucket, bool, u32) {
        let distance = self.side.map_or(0, |side| side.abs_diff(TARGET_PX));

        (self.bucket, self.media, distance)
    }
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
