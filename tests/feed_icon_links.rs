use app::actions::feeds::icons::links::page_icons;
use url::Url;

const PAGE: &str = "https://blog.example.org/about/";

/// The icon links `page_icons` gives for a page served at `PAGE`.
fn icons(html: &str) -> Vec<String> {
    icons_on(PAGE, html)
}

/// The icon links `page_icons` gives for a page served at `page`.
fn icons_on(page: &str, html: &str) -> Vec<String> {
    page_icons(html, &Url::parse(page).unwrap())
        .into_iter()
        .map(String::from)
        .collect()
}

/// A WordPress home page as `wp_head()` writes it, with the site icon its Customizer sets.
const WORDPRESS: &str = r#"<!DOCTYPE html>
<html lang="en-US">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<link rel="profile" href="https://gmpg.org/xfn/11">
<title>Example Blog &#8211; Notes from the garden</title>
<meta name='robots' content='max-image-preview:large' />
<link rel='dns-prefetch' href='//fonts.googleapis.com' />
<link rel="alternate" type="application/rss+xml" title="Example Blog &raquo; Feed" href="https://blog.example.org/feed/" />
<link rel="alternate" type="application/rss+xml" title="Example Blog &raquo; Comments Feed" href="https://blog.example.org/comments/feed/" />
<script>
window._wpemojiSettings = {"baseUrl":"https:\/\/s.w.org\/images\/core\/emoji\/15.0.3\/72x72\/","ext":".png","svgUrl":"https:\/\/s.w.org\/images\/core\/emoji\/15.0.3\/svg\/","svgExt":".svg"};
document.write('<link rel="icon" href="/from-script.png">');
</script>
<style id='wp-emoji-styles-inline-css'>
img.wp-smiley, img.emoji { display: inline !important; border: none !important; }
</style>
<link rel='stylesheet' id='wp-block-library-css' href='https://blog.example.org/wp-includes/css/dist/block-library/style.min.css?ver=6.7.1' media='all' />
<link rel='stylesheet' id='twentytwentyfour-fonts-css' href='https://fonts.googleapis.com/css?family=Inter&#038;display=swap' media='all' />
<link rel="https://api.w.org/" href="https://blog.example.org/wp-json/" />
<link rel="EditURI" type="application/rsd+xml" title="RSD" href="https://blog.example.org/xmlrpc.php?rsd" />
<meta name="generator" content="WordPress 6.7.1" />
<link rel="canonical" href="https://blog.example.org/" />
<link rel='shortlink' href='https://blog.example.org/' />
<link rel="preload" as="image" href="https://blog.example.org/wp-content/uploads/2024/03/header.png" />
<link rel="icon" href="https://blog.example.org/wp-content/uploads/2024/03/cropped-site-icon-32x32.png" sizes="32x32" />
<link rel="icon" href="https://blog.example.org/wp-content/uploads/2024/03/cropped-site-icon-192x192.png" sizes="192x192" />
<link rel="apple-touch-icon" href="https://blog.example.org/wp-content/uploads/2024/03/cropped-site-icon-180x180.png" />
<meta name="msapplication-TileImage" content="https://blog.example.org/wp-content/uploads/2024/03/cropped-site-icon-270x270.png" />
</head>
<body class="home blog wp-embed-responsive">
<div class="wp-site-blocks">
<header class="wp-block-template-part"><h1 class="wp-block-site-title"><a href="https://blog.example.org/" rel="home">Example Blog</a></h1></header>
<main><article><h2><a href="https://blog.example.org/2024/03/tomatoes/">Tomatoes &amp; their friends</a></h2><p>Planted the first row today.</p></article></main>
</div>
</body>
</html>"#;

#[test]
fn a_wordpress_head_gives_its_192_px_icon_then_its_apple_touch_icon_then_its_32_px_icon() {
    let uploads = "https://blog.example.org/wp-content/uploads/2024/03";

    assert_eq!(
        icons(WORDPRESS),
        [
            format!("{uploads}/cropped-site-icon-192x192.png"),
            format!("{uploads}/cropped-site-icon-180x180.png"),
            format!("{uploads}/cropped-site-icon-32x32.png"),
        ]
    );
}

#[test]
fn sized_links_rank_closest_to_64_px_first_and_64_px_or_more_before_anything_unsized() {
    let html = r#"
        <link rel="icon" href="/16.png" sizes="16x16">
        <link rel="icon" href="/unsized.png">
        <link rel="icon" href="/512.png" sizes="512x512">
        <link rel="icon" href="/32.png" sizes="32x32">
        <link rel="icon" href="/128.png" sizes="128x128">"#;

    assert_eq!(
        icons(html),
        [
            "https://blog.example.org/128.png",
            "https://blog.example.org/512.png",
            "https://blog.example.org/unsized.png",
        ]
    );
    assert_eq!(
        icons(r#"<link rel="icon" href="/16.png" sizes="16x16"><link rel="icon" href="/32.png" sizes="32x32">"#),
        ["https://blog.example.org/32.png", "https://blog.example.org/16.png"]
    );
}

#[test]
fn a_size_counts_by_its_shorter_side_in_either_case_and_any_counts_as_no_size() {
    let html = r#"
        <link rel="icon" href="/any.png" sizes="any">
        <link rel="icon" href="/banner.png" sizes="128x32">
        <link rel="icon" href="/upper.png" sizes="96X96">"#;

    assert_eq!(
        icons(html),
        [
            "https://blog.example.org/upper.png",
            "https://blog.example.org/any.png",
            "https://blog.example.org/banner.png",
        ]
    );
}

#[test]
fn a_link_listing_several_sizes_counts_by_its_largest_and_unreadable_sizes_count_as_none() {
    let html = r#"
        <link rel="icon" href="/garbage.png" sizes="large 0x0 x32 32x">
        <link rel="icon" href="/48.png" sizes="48x48">
        <link rel="icon" href="/favicon.ico" sizes="16x16 32x32 64x64">"#;

    assert_eq!(
        icons(html),
        [
            "https://blog.example.org/favicon.ico",
            "https://blog.example.org/garbage.png",
            "https://blog.example.org/48.png",
        ]
    );
}

#[test]
fn mask_icons_svg_icons_and_links_that_are_not_to_http_are_dropped() {
    let html = r##"
        <link rel="mask-icon" href="/safari-pinned-tab.png" color="#5bbad5">
        <link rel="icon" href="/y18.svg">
        <link rel="icon" href="/Y18.SVG?v=2">
        <link rel="icon" type="image/svg+xml" href="/icon.png">
        <link rel="icon" type="IMAGE/SVG+XML" href="/upper-type">
        <link rel="icon" type=" image/svg+xml " href="/padded-type">
        <link rel="icon" type="" href="/empty-type.svg">
        <link rel="icon" type="  " href="/blank-type.svg">
        <link rel="icon" type="image/svg+xml; charset=utf-8" href="/parameterized-1">
        <link rel="icon" type="image/svg+xml;charset=utf-8" href="/parameterized-2">
        <link rel="icon" type=" Image/SVG+XML ; q=1" href="/parameterized-3">
        <link rel="icon" href="data:image/png;base64,iVBORw0KGgo=">
        <link rel="icon" href="ftp://blog.example.org/icon.png">
        <link rel="icon" href="javascript:alert(1)">
        <link rel="icon">
        <link rel="icon" href="/kept.png">"##;

    assert_eq!(icons(html), ["https://blog.example.org/kept.png"]);
}

#[test]
fn an_icon_link_to_the_page_itself_is_dropped_whatever_the_fragments() {
    let html = r##"
        <link rel="icon" href="">
        <link rel="icon" href="  ">
        <link rel="shortcut icon" href="#">
        <link rel="icon" href="#top">
        <link rel="icon" href="/kept.png">"##;

    for page in [PAGE, "https://blog.example.org/about/#comments"] {
        assert_eq!(icons_on(page, html), ["https://blog.example.org/kept.png"], "on {page}");
    }
    assert_eq!(
        icons(r#"<link rel="icon" href="?icon=1">"#),
        ["https://blog.example.org/about/?icon=1"],
        "another query is another resource"
    );
}

#[test]
fn a_link_declaring_a_raster_type_is_kept_whatever_its_extension() {
    let ghost =
        r#"<link rel="icon" href="https://storage.ghost.io/c/size/w256h256/format/png/favicon.svg" type="image/png">"#;

    assert_eq!(
        icons(ghost),
        ["https://storage.ghost.io/c/size/w256h256/format/png/favicon.svg"]
    );
}

#[test]
fn rel_tokens_match_in_any_case_and_other_rels_are_dropped() {
    let html = r#"
        <link rel="stylesheet" href="/site.css">
        <link rel="preload" as="image" href="/hero.png">
        <link rel="fluid-icon" href="/fluid.png">
        <link rel="iconic" href="/iconic.png">
        <LINK REL="Shortcut Icon" HREF="/favicon.ico">
        <link rel="APPLE-TOUCH-ICON-PRECOMPOSED" href="/touch.png">"#;

    assert_eq!(
        icons(html),
        [
            "https://blog.example.org/touch.png",
            "https://blog.example.org/favicon.ico"
        ]
    );
}

#[test]
fn a_link_with_media_ranks_last_in_its_bucket_and_above_the_next_bucket() {
    let html = r#"
        <link rel="icon" href="/32.png" sizes="32x32">
        <link rel="icon" href="/dark-128.png" sizes="128x128" media="(prefers-color-scheme: dark)">
        <link rel="apple-touch-icon" href="/touch.png">
        <link rel="icon" href="/512.png" sizes="512x512">"#;

    assert_eq!(
        icons(html),
        [
            "https://blog.example.org/512.png",
            "https://blog.example.org/dark-128.png",
            "https://blog.example.org/touch.png",
        ]
    );
}

#[test]
fn a_relative_href_is_resolved_against_the_page_url_whatever_base_href_says() {
    let html = r#"
        <base href="https://cdn.example.net/assets/">
        <link rel="icon" href="icons/relative.png" sizes="192x192">
        <link rel="icon" href="/rooted.png?v=1&amp;size=96" sizes="96x96">
        <link rel="icon" href="//cdn.example.net/scheme-relative.png" sizes="64x64">"#;

    assert_eq!(
        icons(html),
        [
            "https://cdn.example.net/scheme-relative.png",
            "https://blog.example.org/rooted.png?v=1&size=96",
            "https://blog.example.org/about/icons/relative.png",
        ]
    );
}

#[test]
fn a_link_anywhere_in_the_page_counts_but_not_one_in_text_or_inert_markup() {
    let html = r#"<!DOCTYPE html><html><head>
        <title><link rel="icon" href="/in-title.png"></title>
        <script><link rel="icon" href="/in-script.png"></script>
        <noscript><link rel="icon" href="/in-noscript.png"></noscript>
        <template><link rel="icon" href="/in-template.png"></template>
        <!-- <link rel="icon" href="/in-comment.png"> -->
        <style>/* <link rel="icon" href="/in-style.png"> */</style>
        </head><body><textarea><link rel="icon" href="/in-textarea.png"></textarea>
        <p><link rel="icon" href="/in-body.png"></p>
        <p>Written as text: &lt;link rel="icon" href="/escaped.png"&gt;</p>
        </body></html>"#;

    assert_eq!(icons(html), ["https://blog.example.org/in-body.png"]);
}

#[test]
fn markup_in_an_attribute_value_adds_no_icon() {
    let smuggled =
        r#"x > " rel="icon" href="https://evil.example/x.png" <link rel="icon" href="https://evil.example/y.png">"#;
    let html = format!(
        r#"
        <link rel="stylesheet" title='{smuggled}' href="/site.css">
        <link rel="alternate" media='{smuggled}' href="/feed/">
        <link rel="icon" title='{smuggled}' media='{smuggled}' href="/kept.png">"#
    );

    assert_eq!(icons(&html), ["https://blog.example.org/kept.png"]);
}

#[test]
fn a_document_cut_mid_tag_keeps_the_links_before_the_cut() {
    let whole = r#"<link rel="icon" href="/first.png"><link rel="icon" href="/second.png">"#;
    let cut_in_value = &whole[..whole.len() - 8];
    let cut_in_name = r#"<link rel="icon" href="/first.png"><li"#;

    assert_eq!(icons(cut_in_value), ["https://blog.example.org/first.png"]);
    assert_eq!(icons(cut_in_name), ["https://blog.example.org/first.png"]);
}

#[test]
fn binary_garbage_gives_no_links() {
    let mut state: u32 = 0x2545_f491;
    let noise: Vec<u8> = (0..64 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state.to_le_bytes()[0]
        })
        .collect();
    let png = [b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".as_slice(), noise.as_slice()].concat();

    assert!(icons(&String::from_utf8_lossy(&noise)).is_empty());
    assert!(icons(&String::from_utf8_lossy(&png)).is_empty());
}

#[test]
fn a_url_linked_twice_counts_once_at_its_better_rank_and_without_its_fragment() {
    let html = r#"
        <link rel="icon" href="/a.png" sizes="16x16">
        <link rel="icon" href="/b.png#light">
        <link rel="apple-touch-icon" href="/a.png">
        <link rel="shortcut icon" href="/b.png#dark">
        <link rel="icon" href="/c.png">"#;

    assert_eq!(
        icons(html),
        [
            "https://blog.example.org/a.png",
            "https://blog.example.org/b.png",
            "https://blog.example.org/c.png",
        ]
    );
}

#[test]
fn a_page_with_more_than_three_icon_links_gives_the_best_three() {
    let html = r#"
        <link rel="icon" href="/1.png">
        <link rel="icon" href="/2.png">
        <link rel="icon" href="/3.png">
        <link rel="icon" href="/4.png">
        <link rel="icon" href="/5.png" sizes="256x256">"#;

    assert_eq!(
        icons(html),
        [
            "https://blog.example.org/5.png",
            "https://blog.example.org/1.png",
            "https://blog.example.org/2.png",
        ]
    );
}

#[test]
fn a_link_whose_url_is_over_2048_bytes_is_dropped_and_leaves_its_place_to_the_next() {
    let url_of = |bytes: usize| {
        let prefix = "https://blog.example.org/";
        format!("{prefix}{}", "a".repeat(bytes - prefix.len()))
    };
    let html = format!(
        r#"
        <link rel="icon" href="{}" sizes="192x192">
        <link rel="icon" href="{}">
        <link rel="icon" href="/1.png">
        <link rel="icon" href="/2.png">"#,
        url_of(2_049),
        url_of(2_048)
    );

    assert_eq!(
        icons(&html),
        [
            url_of(2_048),
            "https://blog.example.org/1.png".to_owned(),
            "https://blog.example.org/2.png".to_owned(),
        ]
    );
}
