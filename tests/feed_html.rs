mod support;

use app::actions::feeds::parse::{ParsedFeed, parse};
use laravel::time::Timestamp;
use support::fixture;
use url::Url;

fn now() -> Timestamp {
    "2026-12-13T12:00:00Z".parse().unwrap()
}

fn parsed(name: &str, url: &str) -> ParsedFeed {
    parsed_body(&fixture(name), url)
}

fn parsed_body(body: &str, url: &str) -> ParsedFeed {
    let url = Url::parse(url).unwrap();

    parse(body.as_bytes(), None, &url, &url, now()).unwrap()
}

/// What the cleaner keeps of an article's body.
fn cleaned(html: &str) -> String {
    let body = serde_json::json!({
        "version": "https://jsonfeed.org/version/1.1",
        "title": "Cleaned",
        "items": [{"id": "1", "url": "https://blog.example.org/post", "content_html": html}],
    });

    parsed_body(&body.to_string(), "https://blog.example.org/feed.json")
        .entries
        .swap_remove(0)
        .content_html
}

#[test]
fn feed_html_loses_scripts_handlers_frames_and_javascript_urls_and_gets_absolute_urls() {
    let feed = parsed("rss2.xml", "https://blog.example.org/feed.xml");
    let html = &feed.entries[1].content_html;

    for removed in [
        "<script",
        "alert(1)",
        "onclick",
        "onerror",
        "steal",
        "javascript:",
        "<iframe",
        "<style",
        "color: red",
    ] {
        assert!(!html.contains(removed), "{removed} is gone from {html}");
    }
    assert!(html.contains("<strong>world</strong>"), "{html}");
    assert!(
        html.contains(r#"<img src="https://blog.example.org/images/a.png">"#),
        "{html}"
    );
    assert!(
        html.contains(r#"<a href="https://blog.example.org/posts/1" rel="noopener noreferrer nofollow">first</a>"#),
        "{html}"
    );
}

#[test]
fn an_embedded_frame_becomes_a_link_to_what_it_showed() {
    let body = |html: &str| {
        format!(
            r#"{{"version":"https://jsonfeed.org/version/1.1","title":"Frames","items":[{{"id":"1","url":"https://frames.example.org/posts/1","content_html":{}}}]}}"#,
            serde_json::to_string(html).unwrap()
        )
    };
    let cleaned = |html: &str| {
        parsed_body(&body(html), "https://frames.example.org/feed.json").entries[0]
            .content_html
            .clone()
    };
    let link = |href: &str| format!(r#"<a href="{href}" rel="noopener noreferrer nofollow">{href}</a>"#);

    assert_eq!(
        cleaned(
            r#"<p><iframe width="560" src="https://www.youtube.com/embed/jH0_d4i72WQ?si=a&amp;start=5" frameborder=0 allowfullscreen></iframe></p>"#
        ),
        format!(
            "<p>{}</p>",
            link("https://www.youtube.com/embed/jH0_d4i72WQ?si=a&amp;start=5")
        )
    );
    assert_eq!(
        cleaned(r#"<div><IFRAME SRC='//player.vimeo.com/video/1'>fallback <b>text</b></IFRAME> after</div>"#),
        format!(
            "<div><br>{}<br>fallback <b>text</b> after</div>",
            link("https://player.vimeo.com/video/1")
        )
    );
    assert_eq!(
        cleaned(
            r#"<iframe src="https://www.youtube.com/embed/x" width="560" height="315">Your browser does not support iframes.</iframe>"#
        ),
        format!(
            "<br>{}<br>Your browser does not support iframes.",
            link("https://www.youtube.com/embed/x")
        ),
        "what a frame holds reads apart from the link that stands for it"
    );
    assert_eq!(
        cleaned(r#"<p>Watch: <iframe src="https://v.example/p">fallback</iframe> (2 min)</p>"#),
        format!("<p>Watch: <br>{}<br>fallback (2 min)</p>", link("https://v.example/p")),
        "the link's own line leaves the paragraph the frame sat in whole"
    );
    assert_eq!(
        cleaned(r#"<iframe title="see src=" src="https://v.example/real"></iframe>"#),
        link("https://v.example/real"),
        "a title that ends in src= doesn't stand for the frame's address"
    );
    assert_eq!(
        cleaned(r#"<p>Before</p><iframe src="https://www.youtube.com/embed/abc" /><p>After one</p><p>After two</p>"#),
        format!(
            "<p>Before</p>{}<p>After one</p><p>After two</p>",
            link("https://www.youtube.com/embed/abc")
        ),
        "a frame written as if it closed itself holds nothing and keeps what follows it"
    );
    assert_eq!(
        cleaned(
            r#"<iframe src="https://frames.example.org/one" /><p>Middle</p><iframe src="https://frames.example.org/two"></iframe><p>End <i>text</i></p>"#
        ),
        format!(
            "{}<p>Middle</p>{}<p>End <i>text</i></p>",
            link("https://frames.example.org/one"),
            link("https://frames.example.org/two")
        ),
        "the frame after one written as if it closed itself is linked as it stands"
    );
    assert_eq!(
        cleaned(
            r#"<iframe class="lazyload" data-src="https://frames.example.org/x"></iframe><noscript><iframe src="https://frames.example.org/x"></iframe></noscript>"#
        ),
        link("https://frames.example.org/x"),
        "a frame that a noscript held is linked like any other"
    );
    assert_eq!(
        cleaned(
            r#"<p>a</p><iframe src="https://track.example.org/p" width="1" height="1"></iframe><iframe src="https://track.example.org/q" height="0" style="display:none"></iframe><p>b</p>"#
        ),
        "<p>a</p><p>b</p>",
        "a frame one pixel or less across shows nothing, so it links nowhere"
    );
    assert_eq!(
        cleaned(r#"<iframe src=/embed/2></iframe><iframe/src="https://frames.example.org/embed/3">"#),
        format!(
            "{}{}",
            link("https://frames.example.org/embed/2"),
            link("https://frames.example.org/embed/3")
        )
    );
    assert_eq!(
        cleaned(
            r#"<p>a<iframe src="javascript:alert(1)"></iframe><iframe srcdoc="<script>alert(1)</script>"></iframe><iframe data-src="https://x.example.org/" src="data:text/html,hi"></iframe>b</p>"#
        ),
        "<p>ab</p>"
    );
}

#[test]
fn frames_written_as_if_they_closed_themselves_each_become_a_link_however_many_follow() {
    let link = |href: &str| format!(r#"<a href="{href}" rel="noopener noreferrer nofollow">{href}</a>"#);
    let (one, two, three) = (
        "https://frames.example.org/one",
        "https://frames.example.org/two",
        "https://frames.example.org/three",
    );

    let wrong: Vec<String> = [
        (
            "three frames",
            format!(
                r#"<p>Part 0</p><iframe src="{one}" /><p>Part 1</p><iframe src="{two}" /><p>Part 2</p><iframe src="{three}" /><p>Part 3</p>"#
            ),
            format!(
                "<p>Part 0</p>{}<p>Part 1</p>{}<p>Part 2</p>{}<p>Part 3</p>",
                link(one),
                link(two),
                link(three)
            ),
        ),
        (
            "a frame, then a frame in a noscript",
            format!(r#"<iframe src="{one}" /><p>Middle</p><noscript><iframe src="{two}"></iframe></noscript><p>End</p>"#),
            format!("{}<p>Middle</p>{}<p>End</p>", link(one), link(two)),
        ),
        (
            "a noscript holding two frames",
            format!(r#"<p>A</p><noscript><iframe src="{one}" /><iframe src="{two}" /></noscript><p>B</p>"#),
            format!("<p>A</p>{}{}<p>B</p>", link(one), link(two)),
        ),
    ]
    .into_iter()
    .filter_map(|(case, html, expected)| {
        let got = cleaned(&html);
        (got != expected).then(|| format!("{case}: {got}"))
    })
    .collect();

    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_frame_written_in_a_comment_a_script_or_an_attribute_takes_no_text_with_it() {
    let body = |html: &str| {
        format!(
            r#"{{"version":"https://jsonfeed.org/version/1.1","title":"Frames","items":[{{"id":"1","url":"https://blog.example.org/post","content_html":{}}}]}}"#,
            serde_json::to_string(html).unwrap()
        )
    };
    let cleaned = |html: &str| {
        parsed_body(&body(html), "https://blog.example.org/feed.json").entries[0]
            .content_html
            .clone()
    };

    for (html, expected) in [
        (
            r#"<p>A</p><!-- <iframe src="https://x.example/v"> --><p>B</p>"#,
            "<p>A</p><p>B</p>",
        ),
        (
            r#"<p>A</p><script>document.write('<iframe src="https://ads.example/">')</script><p>B</p>"#,
            "<p>A</p><p>B</p>",
        ),
        (
            r#"<p>A</p><img alt="use <iframe src='https://x.example/v'> to embed"><p>B</p>"#,
            r#"<p>A</p><img alt="use &lt;iframe src='https://x.example/v'&gt; to embed"><p>B</p>"#,
        ),
        (
            r#"<!-- <iframe src="https://x.example/a"> --><p>Middle text</p><iframe src="https://x.example/b"></iframe><p>C</p>"#,
            r#"<p>Middle text</p><a href="https://x.example/b" rel="noopener noreferrer nofollow">https://x.example/b</a><p>C</p>"#,
        ),
        (
            r#"<div data-embed="<iframe src='https://www.youtube.com/embed/x'></iframe>">Caption</div>"#,
            "<div>Caption</div>",
        ),
        (
            r#"<p>A</p><img alt="<iframe src='https://x.example/v' />"><p>B</p>"#,
            r#"<p>A</p><img alt="&lt;iframe src='https://x.example/v' /&gt;"><p>B</p>"#,
        ),
    ] {
        assert_eq!(cleaned(html), expected, "{html}");
    }
}

#[test]
fn what_a_noscript_holds_is_read_as_markup() {
    let body = r#"<rss version="2.0"><channel><title>Lazy</title><item><guid>1</guid><description><![CDATA[
        <p><img class="lazyload" data-src="a.jpg"><noscript><img src="https://lazy.example.org/a.jpg" alt="A"></noscript></p>
        <noscript><script>alert(1)</script><p onclick="x()">No script</p></noscript>]]></description></item></channel></rss>"#;

    let html = &parsed_body(body, "https://lazy.example.org/feed").entries[0].content_html;

    assert_eq!(
        html.trim(),
        r#"<p><img><img src="https://lazy.example.org/a.jpg" alt="A"></p>
        <p>No script</p>"#
    );
    let deep = cleaned(&format!("{}<p>deep</p>", "<noscript>".repeat(100)));
    assert!(
        !deep.contains('<') && deep.ends_with("&lt;p&gt;deep&lt;/p&gt;"),
        "a noscript nested deeper than the cleaner unwraps shows the rest as text: {deep}"
    );
}

#[test]
fn an_image_a_pixel_or_less_across_is_dropped_wherever_it_is() {
    for (html, expected) in [
        (
            r#"<p>Text</p><noscript><img src="https://www.facebook.com/tr?id=1&ev=PageView&noscript=1" height="1" width="1" style="display:none"></noscript>"#,
            "<p>Text</p>",
        ),
        (
            r#"<p>a</p><img src="http://feeds.feedburner.com/~r/example/~4/x" height="1" width="1" alt=""><img src="https://stats.example.org/b.gif" width="0 ">"#,
            "<p>a</p>",
        ),
        (
            r#"<img src="https://pics.example.org/a.jpg" width="10" height="100" alt="A"><img src="https://pics.example.org/b.jpg">"#,
            r#"<img src="https://pics.example.org/a.jpg" width="10" height="100" alt="A"><img src="https://pics.example.org/b.jpg">"#,
        ),
        (
            r#"<img width="1" alt="><script>alert(1)</script>" src="https://x.example/a.gif">"#,
            "",
        ),
        (r#"<img alt="set width=" src="https://t.example/p.gif" width="1">"#, ""),
    ] {
        assert_eq!(cleaned(html), expected, "{html}");
    }

    let deep = format!(
        r#"<p>Text</p><img src="https://t.example/p.gif" width="1" height="1">{}x"#,
        "<noscript>".repeat(5)
    );
    assert!(!cleaned(&deep).contains("<img"), "{}", cleaned(&deep));
}

#[test]
fn a_body_that_cleans_to_more_than_a_mebibyte_becomes_a_note_and_a_long_one_stays_whole() {
    let huge = format!("<p>{}</p>", "word ".repeat(220_000));
    let tagged = "<p>a <em>b</em></p>".repeat(6_250);
    let body = format!(
        r#"<rss version="2.0"><channel><title>t</title><link>https://long.example.org/</link>
        <item><guid>huge</guid><title>Huge</title><link>https://long.example.org/huge?a=1&amp;b=2</link><description><![CDATA[{huge}]]></description></item>
        <item><guid>unlinked</guid><title>Unlinked</title><description><![CDATA[{huge}]]></description></item>
        <item><guid>tagged</guid><title>Tagged</title><description><![CDATA[{tagged}]]></description></item>
        </channel></rss>"#
    );
    let feed = parsed_body(&body, "https://long.example.org/feed.xml");

    let entry = |key: &str| feed.entries.iter().find(|entry| entry.source_item_key == key).unwrap();
    let huge = entry("huge");
    assert_eq!(
        (huge.title.as_str(), huge.url.as_deref(), huge.content_html.as_str()),
        (
            "Huge",
            Some("https://long.example.org/huge?a=1&b=2"),
            r#"<p>This article is too long to show here. <a href="https://long.example.org/huge?a=1&amp;b=2" rel="noopener noreferrer nofollow">Read it on its site.</a></p>"#
        )
    );
    assert_eq!(
        entry("unlinked").content_html,
        "<p>This article is too long to show here.</p>"
    );
    assert_eq!(
        entry("tagged").content_html,
        tagged,
        "25,000 tags are cleaned as HTML, not kept as escaped source"
    );
}

#[test]
fn nul_characters_in_a_body_never_reach_its_cleaned_html() {
    let body = r#"{"version":"https://jsonfeed.org/version/1.1","title":"Nul","items":[
        {"id":"text","content_html":"<p>a\u0000b</p><pre>c\u0000d</pre>"},
        {"id":"attribute","content_html":"<a href=\"https://nul.example.org/x\u0000y\" title=\"t\u0000u\">link</a>"},
        {"id":"plain","content_text":"e\u0000f"}]}"#;

    let feed = parsed_body(body, "https://nul.example.org/feed.json");

    assert_eq!(feed.entries.len(), 3);
    for entry in &feed.entries {
        assert!(!entry.content_html.contains('\0'), "{:?}", entry.content_html);
        assert!(!entry.content_html.is_empty(), "{}", entry.source_item_key);
    }
}
