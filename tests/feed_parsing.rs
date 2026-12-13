mod support;

use app::actions::feeds::parse::{ParsedFeed, parse};
use app::models::Enclosure;
use laravel::prelude::*;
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

    parse(body.as_bytes(), &url, &url, now()).unwrap()
}

fn at(time: &str) -> Option<Timestamp> {
    Some(time.parse().unwrap())
}

#[test]
fn rss_2_entries_keep_their_guids_and_come_oldest_first() {
    let feed = parsed("rss2.xml", "https://blog.example.org/feed.xml");

    assert_eq!(feed.title.as_deref(), Some("Example & Co"));
    assert_eq!(feed.site_url.as_deref(), Some("https://blog.example.org/"));
    let keys: Vec<&str> = feed
        .entries
        .iter()
        .map(|entry| entry.source_item_key.as_str())
        .collect();
    assert_eq!(keys, ["post-1", "post-2"]);

    let [first, second] = &feed.entries[..] else {
        unreachable!()
    };
    assert_eq!(first.title, "First post");
    assert_eq!(first.url.as_deref(), Some("https://blog.example.org/posts/1"));
    assert_eq!(first.published_at, at("2026-11-09T10:00:00Z"));
    assert_eq!(first.content_html, "<p>The first one.</p>");
    assert_eq!(second.published_at, at("2026-11-10T10:00:00Z"));
    assert_eq!(first.author, None);
    assert_eq!(second.author.as_deref(), Some("Alice"));
}

#[test]
fn an_rss_item_without_an_author_takes_its_itunes_author_and_then_the_channels() {
    let podcast = r#"<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd" xmlns:dc="http://purl.org/dc/elements/1.1/">
        <channel><title>Cast</title><itunes:author>Channel Cast</itunes:author><managingEditor>editor@cast.example.org (Ed)</managingEditor>
        <item><guid>1</guid><itunes:author>Item Host</itunes:author><enclosure url="https://cast.example.org/1.mp3" type="audio/mpeg" length="1"/></item>
        <item><guid>2</guid><dc:creator>Writer</dc:creator><itunes:author>Host</itunes:author></item>
        <item><guid>3</guid></item>
        </channel></rss>"#;
    let edited = r#"<rss version="2.0"><channel><title>News</title><managingEditor>editor@news.example.org (Ed)</managingEditor>
        <webMaster>web@news.example.org</webMaster><item><guid>1</guid></item></channel></rss>"#;
    let rdf = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns="http://purl.org/rss/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/">
        <channel rdf:about="https://rdf.example.org/"><title>RDF</title><link>https://rdf.example.org/</link><dc:creator>朝日新聞社</dc:creator></channel>
        <item rdf:about="https://rdf.example.org/1"><title>One</title><link>https://rdf.example.org/1</link></item></rdf:RDF>"#;
    let bylines = |body: &str, url: &str| -> Vec<(String, Option<String>)> {
        let mut entries = parsed_body(body, url).entries;
        entries.sort_by(|a, b| a.source_item_key.cmp(&b.source_item_key));
        entries
            .into_iter()
            .map(|entry| (entry.source_item_key, entry.author))
            .collect()
    };
    let byline = |key: &str, author: Option<&str>| (key.to_owned(), author.map(str::to_owned));

    assert_eq!(
        bylines(podcast, "https://cast.example.org/rss"),
        [
            byline("1", Some("Item Host")),
            byline("2", Some("Writer")),
            byline("3", Some("Channel Cast"))
        ]
    );
    assert_eq!(bylines(edited, "https://news.example.org/rss"), [byline("1", None)]);
    assert_eq!(
        bylines(rdf, "https://rdf.example.org/index.rdf"),
        [byline("https://rdf.example.org/1", Some("朝日新聞社"))]
    );
}

#[test]
fn bylines_come_from_the_name_a_feed_gives_not_from_its_format() {
    let rss = r#"<rss version="2.0" xmlns:dc="http://purl.org/dc/elements/1.1/"><channel><title>R</title>
        <item><guid>1</guid><author>bob@example.org</author></item>
        <item><guid>2</guid><author> carol@example.org (Carol Ann) </author><dc:creator>Carla</dc:creator></item>
        <item><guid>3</guid><dc:creator>author</dc:creator></item>
        </channel></rss>"#;
    let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>A</title>
        <entry><id>1</id><title>Nameless</title><author><email>dee@example.org</email></author></entry>
        </feed>"#;
    let bylines = |body: &str| -> Vec<Option<String>> {
        let mut entries = parsed_body(body, "https://bylines.example.org/feed").entries;
        entries.sort_by(|a, b| a.source_item_key.cmp(&b.source_item_key));
        entries.into_iter().map(|entry| entry.author).collect()
    };

    assert_eq!(
        bylines(rss),
        [
            Some("bob@example.org".to_owned()),
            Some("Carol Ann".to_owned()),
            Some("author".to_owned())
        ]
    );
    assert_eq!(bylines(atom), [None]);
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
        format!("<div>{} after</div>", link("https://player.vimeo.com/video/1"))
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
fn entries_without_guids_get_the_same_keys_every_time() {
    let url = "https://noguid.example.org/feed.xml";
    let once = parsed("rss2-without-guids.xml", url);
    let again = parsed("rss2-without-guids.xml", url);

    assert_eq!(once, again);
    let keys: Vec<&str> = once
        .entries
        .iter()
        .map(|entry| entry.source_item_key.as_str())
        .collect();
    assert_eq!(keys.len(), 3);
    assert!(keys.contains(&"https://noguid.example.org/articles/linked"), "{keys:?}");
    let hashed: Vec<&&str> = keys.iter().filter(|key| key.starts_with("sha256:")).collect();
    assert_eq!(hashed.len(), 2, "{keys:?}");
    assert_ne!(hashed[0], hashed[1]);
    assert!(hashed.iter().all(|key| key.len() == "sha256:".len() + 64));
}

#[test]
fn entries_without_guids_that_share_a_link_are_keyed_by_what_they_say() {
    let body = |deploys: &[u32]| {
        let items: String = deploys
            .iter()
            .map(|n| {
                format!("<item><title>Deploy {n}</title><link>https://status.example.org/</link><description>Deploy {n} is done.</description></item>")
            })
            .collect();
        format!(
            r#"<rss version="2.0"><channel><title>Status</title><item><title>Own page</title><link>https://status.example.org/incidents/1</link></item>{items}</channel></rss>"#
        )
    };
    let keys = |deploys: &[u32]| -> Vec<(String, String)> {
        parsed_body(&body(deploys), "https://status.example.org/feed.xml")
            .entries
            .into_iter()
            .map(|entry| (entry.title, entry.source_item_key))
            .collect()
    };

    let first = keys(&[3, 2, 1]);
    let later = keys(&[4, 3, 2, 1]);

    assert_eq!(first.len(), 4);
    let own = first.iter().find(|(title, _)| title == "Own page").unwrap();
    assert_eq!(own.1, "https://status.example.org/incidents/1");
    let deploys: Vec<&(String, String)> = first.iter().filter(|(title, _)| title.starts_with("Deploy")).collect();
    assert!(deploys.iter().all(|(_, key)| key.starts_with("sha256:")), "{first:?}");
    assert_ne!(deploys[0].1, deploys[1].1);
    assert_ne!(deploys[1].1, deploys[2].1);
    for entry in &first {
        assert!(later.contains(entry), "{entry:?} keeps its key once Deploy 4 arrives");
    }
    assert_eq!(later.len(), 5);
}

#[test]
fn fallback_keys_ignore_the_clock_the_channel_link_and_redirects() {
    let body = |site: &str| {
        format!(
            r#"<rss version="2.0"><channel><title>Moving</title><link>{site}</link>
            <item><title>Linked</title><link>/articles/linked</link></item>
            <item><title>Unlinked</title><description>&lt;p&gt;See &lt;a href="/related"&gt;this&lt;/a&gt;&lt;/p&gt;</description></item>
            <item><title>Scheduled</title><pubDate>Sat, 01 Jan 2100 00:00:00 GMT</pubDate><description>Later</description></item>
            </channel></rss>"#
        )
    };
    let feed_url = Url::parse("https://feeds.example.org/feed.xml").unwrap();
    let keys = |site: &str, fetched_from: &str, now: Timestamp| {
        let parsed = parse(
            body(site).as_bytes(),
            &feed_url,
            &Url::parse(fetched_from).unwrap(),
            now,
        )
        .unwrap();
        let keys: Vec<(String, String)> = parsed
            .entries
            .iter()
            .map(|entry| (entry.title.clone(), entry.source_item_key.clone()))
            .collect();
        (keys, parsed)
    };

    let (first, parsed) = keys("https://site.example.org/", "https://feeds.example.org/feed.xml", now());
    let (moved, _) = keys("https://www.example.org/", "https://cdn.example.net/feed.xml", now());
    let (later, _) = keys(
        "https://site.example.org/",
        "https://feeds.example.org/feed.xml",
        now() + 30.minutes(),
    );

    assert_eq!(first.len(), 3);
    assert_eq!(moved, first);
    assert_eq!(later, first);
    let scheduled = parsed.entries.iter().find(|entry| entry.title == "Scheduled").unwrap();
    assert_eq!(
        scheduled.published_at, None,
        "a date more than a day ahead is treated as absent"
    );
}

#[test]
fn the_first_web_link_wins_even_after_links_of_other_schemes() {
    let body = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Links</title>
        <link rel="alternate" href="gopher://links.example.org/"/><link rel="alternate" href="https://links.example.org/"/>
        <entry><id>1</id><title>One</title><updated>2026-11-10T18:00:00Z</updated>
        <link rel="alternate" href="mailto:editor@links.example.org"/><link rel="alternate" href="https://links.example.org/one"/>
        </entry></feed>"#;
    let feed = parsed_body(body, "https://links.example.org/feed.atom");

    assert_eq!(feed.site_url.as_deref(), Some("https://links.example.org/"));
    assert_eq!(feed.entries[0].url.as_deref(), Some("https://links.example.org/one"));
}

#[test]
fn an_rss_item_without_a_link_links_to_its_guid_when_that_is_a_web_address() {
    let rss = r#"<rss version="2.0"><channel><title>Guids</title><link>https://guids.example.org/</link>
        <item><title>Permalink</title><guid isPermaLink="true">https://guids.example.org/p/1</guid><description>&lt;img src="pic.png"&gt;</description></item>
        <item><title>Default</title><guid>https://guids.example.org/p/2</guid></item>
        <item><title>Linked</title><guid>https://guids.example.org/p/3</guid><link>https://guids.example.org/posts/3</link></item>
        <item><title>Relative</title><guid>p/4</guid></item>
        <item><title>Opaque</title><guid isPermaLink="false">1d665100-8cc1-11ef</guid></item>
        <item><title>Mail</title><guid>mailto:editor@guids.example.org</guid></item>
        </channel></rss>"#;
    let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Ids</title>
        <entry><id>https://ids.example.org/p/1</id><title>Atom</title><updated>2026-11-10T18:00:00Z</updated></entry></feed>"#;

    let feed = parsed_body(rss, "https://guids.example.org/rss");
    let url = |title: &str| {
        let entry = feed.entries.iter().find(|entry| entry.title == title).unwrap();
        entry.url.as_deref()
    };

    assert_eq!(url("Permalink"), Some("https://guids.example.org/p/1"));
    assert_eq!(url("Default"), Some("https://guids.example.org/p/2"));
    assert_eq!(url("Linked"), Some("https://guids.example.org/posts/3"));
    assert_eq!((url("Relative"), url("Opaque"), url("Mail")), (None, None, None));
    let permalink = feed.entries.iter().find(|entry| entry.title == "Permalink").unwrap();
    assert!(
        permalink
            .content_html
            .contains(r#"src="https://guids.example.org/p/pic.png""#),
        "relative images resolve against the guid's page: {}",
        permalink.content_html
    );
    assert_eq!(
        parsed_body(atom, "https://ids.example.org/feed.atom").entries[0].url,
        None
    );
}

#[test]
fn entries_keep_their_enclosures_once_each_and_an_unlinked_episode_links_to_its_first() {
    let enclosure = |href: &str, media_type: &str, length: u64| Enclosure {
        href: href.to_owned(),
        media_type: media_type.to_owned(),
        length,
    };
    let many: String = (0..10)
        .map(|n| format!(r#"<media:content url="https://cast.example.org/many/{n}.mp3" type="audio/mpeg"/>"#))
        .collect();
    let rss = format!(
        r#"<rss version="2.0" xmlns:media="http://search.yahoo.com/mrss/"><channel><title>Cast</title><link>https://cast.example.org/</link>
        <item><guid isPermaLink="false">ep-1</guid><title>Linked</title><link>https://cast.example.org/1</link>
          <enclosure url="https://cast.example.org/audio/1.mp3" length="61742869" type="audio/mpeg"/>
          <media:content url="https://cast.example.org/audio/1.mp3" type="audio/mpeg"/>
          <media:content url="ftp://cast.example.org/audio/1.ogg" type="audio/ogg"/></item>
        <item><guid isPermaLink="false">ep-2</guid><title>Unlinked</title><enclosure url="/audio/2.mp3" length="oops"/></item>
        <item><guid isPermaLink="false">ep-3</guid><title>Many</title>{many}</item>
        <item><guid isPermaLink="false">ep-4</guid><title>None</title><description>Words</description></item>
        </channel></rss>"#
    );
    let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>A</title>
        <entry><id>a-1</id><title>Atom</title><updated>2026-11-10T18:00:00Z</updated>
        <link rel="alternate" href="https://atom.example.org/1"/><link rel="enclosure" type="video/mp4" length="99" href="/v/1.mp4"/></entry></feed>"#;
    let json = r#"{"version":"https://jsonfeed.org/version/1.1","title":"J","items":[
        {"id":"j-1","url":"https://json.example.org/1","attachments":[{"url":"https://json.example.org/1.m4a","mime_type":"audio/x-m4a","size_in_bytes":12}]},
        {"id":"j-2","attachments":[{"url":"https://json.example.org/2.m4a","mime_type":"audio/x-m4a"}]}]}"#;

    let feed = parsed_body(&rss, "https://cast.example.org/rss");
    let entry = |title: &str| feed.entries.iter().find(|entry| entry.title == title).unwrap();

    assert_eq!(
        entry("Linked").enclosures,
        [enclosure(
            "https://cast.example.org/audio/1.mp3",
            "audio/mpeg",
            61_742_869
        )]
    );
    assert_eq!(entry("Linked").url.as_deref(), Some("https://cast.example.org/1"));
    assert_eq!(
        entry("Unlinked").enclosures,
        [enclosure("https://cast.example.org/audio/2.mp3", "", 0)]
    );
    assert_eq!(
        entry("Unlinked").url.as_deref(),
        Some("https://cast.example.org/audio/2.mp3")
    );
    let many: Vec<&str> = entry("Many")
        .enclosures
        .iter()
        .map(|enclosure| enclosure.href.as_str())
        .collect();
    assert_eq!(many.len(), 8);
    assert_eq!(many[7], "https://cast.example.org/many/7.mp3");
    assert_eq!(entry("None").enclosures, []);

    let atom = parsed_body(atom, "https://atom.example.org/feed.atom");
    assert_eq!(
        atom.entries[0].enclosures,
        [enclosure("https://atom.example.org/v/1.mp4", "video/mp4", 99)]
    );
    assert_eq!(atom.entries[0].url.as_deref(), Some("https://atom.example.org/1"));

    let json = parsed_body(json, "https://json.example.org/feed.json");
    let [second, first] = &json.entries[..] else {
        panic!("{json:?}")
    };
    assert_eq!(
        first.enclosures,
        [enclosure("https://json.example.org/1.m4a", "audio/x-m4a", 12)]
    );
    assert_eq!(first.url.as_deref(), Some("https://json.example.org/1"));
    assert_eq!(
        second.enclosures,
        [enclosure("https://json.example.org/2.m4a", "audio/x-m4a", 0)]
    );
    assert_eq!(second.url.as_deref(), Some("https://json.example.org/2.m4a"));
}

#[test]
fn plain_text_bodies_keep_their_paragraphs_and_line_breaks() {
    let body = r#"{"version":"https://jsonfeed.org/version/1.1","title":"Text","items":[
        {"id":"1","content_text":"First line\r\nsecond <line>\n\n  \nNext & last\n"}]}"#;

    let feed = parsed_body(body, "https://text.example.org/feed.json");

    assert_eq!(
        feed.entries[0].content_html,
        "<p>First line<br>second &lt;line&gt;</p><p>Next &amp; last</p>"
    );
}

#[test]
fn rss_titles_with_markup_or_entities_become_plain_text() {
    let body = r#"<rss version="2.0"><channel><title><![CDATA[News &amp; <b>Notes</b>]]></title>
        <item><guid>1</guid><title><![CDATA[Q&amp;A: <em>Rust</em> in 2026]]></title></item>
        <item><guid>2</guid><title>Tom &amp;amp; Jerry</title></item>
        <item><guid>3</guid><title>AT&amp;T and a &lt; b</title></item>
        </channel></rss>"#;

    let feed = parsed_body(body, "https://titles.example.org/rss");

    assert_eq!(feed.title.as_deref(), Some("News & Notes"));
    let mut titles: Vec<(&str, &str)> = feed
        .entries
        .iter()
        .map(|entry| (entry.source_item_key.as_str(), entry.title.as_str()))
        .collect();
    titles.sort_unstable();
    assert_eq!(
        titles,
        [
            ("1", "Q&A: Rust in 2026"),
            ("2", "Tom & Jerry"),
            ("3", "AT&T and a < b")
        ]
    );
}

#[test]
fn rss_titles_that_only_mention_a_tag_keep_it() {
    for (sent, shown) in [
        ("Vec&lt;T&gt; in Rust", "Vec<T> in Rust"),
        (
            "Using &lt;template&gt; for lazy markup",
            "Using <template> for lazy markup",
        ),
        (
            "<![CDATA[How <script> tags block parsing]]>",
            "How <script> tags block parsing",
        ),
        ("&lt;antirez&gt;", "<antirez>"),
        (
            "Rust pattern: Iterating an over a Rc&lt;Vec&lt;T&gt;&gt;",
            "Rust pattern: Iterating an over a Rc<Vec<T>>",
        ),
        (
            "Styling &#060;audio&gt; and &#060;video&gt; with CSS",
            "Styling <audio> and <video> with CSS",
        ),
        (
            "Classy CSS&amp;colon; a Programmatic Approach",
            "Classy CSS: a Programmatic Approach",
        ),
        ("Let&amp;#8217;s talk about money", "Let\u{2019}s talk about money"),
    ] {
        let body = format!(
            r#"<rss version="2.0"><channel><title>{sent}</title><item><guid>1</guid><title>{sent}</title></item></channel></rss>"#
        );

        let feed = parsed_body(&body, "https://titles.example.org/rss");

        assert_eq!(feed.title.as_deref(), Some(shown), "channel title {sent}");
        assert_eq!(feed.entries[0].title, shown, "item title {sent}");
    }
}

#[test]
fn media_only_entries_get_their_description_and_thumbnail_and_atom_entries_inherit_the_feed_author() {
    let body = r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:media="http://search.yahoo.com/mrss/">
        <title>Channel</title><author><name>Channel Owner</name></author>
        <entry><id>yt:video:abc</id><title>Video</title><updated>2026-11-10T18:00:00Z</updated>
          <link rel="alternate" href="https://video.example.org/watch?v=abc"/>
          <media:group><media:title>Video</media:title>
            <media:thumbnail url="https://img.example.org/abc.jpg" width="480" height="360"/>
            <media:description>Line one
Line two &amp; more</media:description>
          </media:group>
        </entry>
        <entry><id>sneaky</id><title>Sneaky</title><updated>2026-11-09T18:00:00Z</updated>
          <media:group><media:thumbnail url="javascript:alert(1)&quot; onerror=&quot;steal()"/></media:group>
        </entry>
        <entry><id>post</id><title>Post</title><updated>2026-11-11T18:00:00Z</updated>
          <author><name>Guest</name></author><content type="html">&lt;p&gt;Hi&lt;/p&gt;</content></entry>
        </feed>"#;
    let feed = parsed_body(body, "https://video.example.org/feeds/videos.xml");

    let [sneaky, video, post] = &feed.entries[..] else {
        panic!("{feed:?}")
    };
    assert_eq!(
        video.content_html,
        r#"<p><img src="https://img.example.org/abc.jpg"></p><p>Line one<br>Line two &amp; more</p>"#
    );
    assert_eq!(video.author.as_deref(), Some("Channel Owner"));
    assert_eq!(sneaky.content_html, "<p><img></p>");
    assert_eq!(post.author.as_deref(), Some("Guest"));
}

#[test]
fn rss_1_atom_and_json_feeds_parse_into_entries() {
    let rdf = parsed("rss1.rdf", "https://rdf.example.org/index.rdf");
    assert_eq!(rdf.title.as_deref(), Some("RDF Site"));
    let [item, markup] = &rdf.entries[..] else {
        panic!("{rdf:?}")
    };
    assert_eq!(item.source_item_key, "https://rdf.example.org/items/1");
    assert_eq!(item.title, "RDF item");
    assert_eq!(item.author.as_deref(), Some("Bob"));
    assert_eq!(item.published_at, at("2026-11-08T09:30:00Z"));
    assert_eq!(item.content_html, "An item from an RDF feed.");
    assert_eq!(
        markup.content_html,
        r#"<p>Debian 13 (codename <q>trixie</q>) — <a href="https://rdf.example.org/x" rel="noopener noreferrer nofollow">read more</a></p><a href="https://rdf.example.org/embed" rel="noopener noreferrer nofollow">https://rdf.example.org/embed</a>"#,
        "an RSS 1.0 description is HTML, as in RSS 2.0"
    );

    let atom = parsed("atom.xml", "https://atom.example.org/feed.atom");
    assert_eq!(atom.title.as_deref(), Some("Atom Journal"));
    assert_eq!(atom.site_url.as_deref(), Some("https://atom.example.org/"));
    let [entry] = &atom.entries[..] else { panic!("{atom:?}") };
    assert_eq!(entry.source_item_key, "tag:atom.example.org,2026:1");
    assert_eq!(entry.title, "Bold & plain <tags>");
    assert_eq!(
        entry.url.as_deref(),
        Some("https://atom.example.org/2026/11/atom-entry")
    );
    assert_eq!(entry.author.as_deref(), Some("Carol"));
    assert_eq!(entry.published_at, at("2026-11-10T18:00:00Z"));
    assert!(
        entry
            .content_html
            .contains(r#"href="https://atom.example.org/2026/11/related""#),
        "{}",
        entry.content_html
    );
    assert!(
        entry
            .content_html
            .contains(r#"src="https://atom.example.org/2026/11/pic.jpg""#),
        "{}",
        entry.content_html
    );

    let json = parsed("feed.json", "https://json.example.org/feed.json");
    assert_eq!(json.title.as_deref(), Some("JSON Feed Example"));
    let keys: Vec<&str> = json
        .entries
        .iter()
        .map(|entry| entry.source_item_key.as_str())
        .collect();
    assert_eq!(keys, ["1", "https://json.example.org/2"]);
    assert_eq!(json.entries[0].content_html, "<p>Plain &lt;text&gt; &amp; more</p>");
    assert_eq!(json.entries[0].author.as_deref(), Some("Dana"));
    assert_eq!(json.entries[1].content_html, "<p>Newer</p>");
}

#[test]
fn ids_too_long_to_index_are_hashed_and_dates_out_of_range_are_dropped() {
    let long_id = "x".repeat(3_000);
    let body = format!(
        r#"<rss version="2.0"><channel><title>Edge</title><link>https://edge.example.org/</link>
        <item><title>Long</title><guid>{long_id}</guid><pubDate>Mon, 01 Jan 1900 00:00:00 GMT</pubDate></item>
        <item><title>Future</title><guid>future</guid><pubDate>Sat, 01 Jan 2100 00:00:00 GMT</pubDate></item>
        <item><title>Dup</title><guid>same</guid></item>
        <item><title>Dup again</title><guid>same</guid></item>
        </channel></rss>"#
    );

    let feed = parsed_body(&body, "https://edge.example.org/rss");

    let long = feed.entries.iter().find(|entry| entry.title == "Long").unwrap();
    assert!(long.source_item_key.starts_with("sha256:") && long.source_item_key.len() == 71);
    assert_eq!(long.published_at, None);
    let future = feed.entries.iter().find(|entry| entry.title == "Future").unwrap();
    assert_eq!(future.published_at, None);
    let duplicates: Vec<&str> = feed
        .entries
        .iter()
        .filter(|entry| entry.source_item_key == "same")
        .map(|entry| entry.title.as_str())
        .collect();
    assert_eq!(duplicates, ["Dup"]);
}

#[test]
fn a_refresh_keeps_the_first_5000_entries_a_document_lists() {
    let items: String = (0..5_001)
        .map(|n| format!("<item><guid>{n}</guid><title>{n}</title></item>"))
        .collect();
    let body = format!(r#"<rss version="2.0"><channel><title>Flood</title>{items}</channel></rss>"#);

    let feed = parsed_body(&body, "https://flood.example.org/rss");

    assert_eq!(feed.entries.len(), 5_000);
    assert!(feed.entries.iter().any(|entry| entry.source_item_key == "4999"));
    assert!(!feed.entries.iter().any(|entry| entry.source_item_key == "5000"));
}

#[test]
fn a_response_that_is_not_a_feed_is_an_error() {
    let url = Url::parse("https://example.org/").unwrap();

    assert!(parse(b"<!doctype html><html><body>Hi</body></html>", &url, &url, now()).is_err());
    assert!(parse(b"", &url, &url, now()).is_err());
}

#[test]
fn atom_xhtml_keeps_escaped_markup_as_text() {
    let body = r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:a="http://www.w3.org/2005/Atom">
        <title type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml">Using &lt;head&gt; &amp; more</div></title>
        <entry><id>1</id><title type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml">The &lt;code&gt; tag</div></title>
        <updated>2026-11-10T18:00:00Z</updated><link href="https://xhtml.example.org/1"/>
        <content type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml"><p>bots need complete <code>&lt;head&gt;</code> metadata; add <code>--project &lt;name&gt;</code> or <code>--repository &lt;owner&gt;/&lt;repo&gt;</code>. <a href="/q?a=1&amp;b=2" title="say &quot;hi&quot;">AT&amp;T</a> &#60;tag&#62; caf&#233; Fish & Chips</p><pre>'&lt;p onclick="x()">Hi&lt;script>alert(1)&lt;/script> &lt;a href="https://example.com">l&lt;/a>&lt;/p>'</pre></div></content></entry>
        <entry><id>2</id><title>Two &amp; more</title><updated>2026-11-11T18:00:00Z</updated>
        <a:summary type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml"><p>x &lt; y</p></div></a:summary></entry>
        <entry><id>3</id><title type="html">&lt;b&gt;Three&lt;/b&gt;</title><updated>2026-11-12T18:00:00Z</updated>
        <content type="html">&lt;p&gt;a &amp;lt;b&amp;gt; c&lt;/p&gt;</content></entry>
        </feed>"#;

    let feed = parsed_body(body, "https://xhtml.example.org/feed.atom");
    let [one, two, three] = &feed.entries[..] else {
        panic!("{feed:?}")
    };

    assert_eq!(feed.title.as_deref(), Some("Using <head> & more"));
    assert_eq!(one.title, "The <code> tag");
    for kept in [
        "<code>&lt;head&gt;</code>",
        "<code>--project &lt;name&gt;</code>",
        "<code>--repository &lt;owner&gt;/&lt;repo&gt;</code>",
        r#"<a href="https://xhtml.example.org/q?a=1&amp;b=2" title="say &quot;hi&quot;" rel="noopener noreferrer nofollow">AT&amp;T</a>"#,
        "&lt;tag&gt; café Fish &amp; Chips",
        r#"<pre>'&lt;p onclick="x()"&gt;Hi&lt;script&gt;alert(1)&lt;/script&gt; &lt;a href="https://example.com"&gt;l&lt;/a&gt;&lt;/p&gt;'</pre>"#,
    ] {
        assert!(one.content_html.contains(kept), "{kept} in {}", one.content_html);
    }
    assert_eq!(two.title, "Two & more");
    assert_eq!(two.content_html, "<div><p>x &lt; y</p></div>");
    assert_eq!(
        (three.title.as_str(), three.content_html.as_str()),
        ("Three", "<p>a &lt;b&gt; c</p>"),
        "escaped HTML reads as before"
    );
}

#[test]
fn xml_with_bare_ampersands_or_stray_bytes_reads_as_other_readers_read_it() {
    let rss = b"<?xml version=\"1.0\"?>\n<rss version=\"2.0\"><channel><title>Ben & Jerry</title><link>https://amp.example.org/?a=1&b=2</link>
        <item><guid>https://amp.example.org/?p=1&lang=en</guid><title>AT&T</title><link>https://amp.example.org/?p=1&lang=en</link>
          <description>Fish & Chips &amp; more &#233;&#x20AC; &nbsp;&</description></item>
        <item><guid>2</guid><title>Tom & Jerry</title><description>caf\xe9 au lait</description></item>
        <item><guid>3</guid><title><![CDATA[Q&amp;A]]></title><!-- R&D --><description><![CDATA[<p>a & b</p>]]></description></item>
        </channel></rss>";
    let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Q&A</title>
        <entry><id>1</id><title>Q&A</title><summary>R & D</summary><link href="https://amp.example.org/e?a=1&b=2"/><updated>2026-11-10T18:00:00Z</updated></entry></feed>"#;
    let latin =
        b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><rss version=\"2.0\"><channel><title>caf\xe9 & co</title>
        <item><guid>1</guid><title>na\xefve</title></item></channel></rss>";
    let url = Url::parse("https://amp.example.org/rss").unwrap();

    let feed = parse(rss, &url, &url, now()).unwrap();
    let entry = |key: &str| feed.entries.iter().find(|entry| entry.source_item_key == key).unwrap();

    assert_eq!(feed.title.as_deref(), Some("Ben & Jerry"));
    assert_eq!(feed.site_url.as_deref(), Some("https://amp.example.org/?a=1&b=2"));
    let first = entry("https://amp.example.org/?p=1&lang=en");
    assert_eq!(
        (first.title.as_str(), first.url.as_deref()),
        ("AT&T", Some("https://amp.example.org/?p=1&lang=en"))
    );
    assert_eq!(first.content_html, "Fish &amp; Chips &amp; more é€ &nbsp;&amp;");
    assert_eq!(
        (entry("2").title.as_str(), entry("2").content_html.as_str()),
        ("Tom & Jerry", "caf\u{fffd} au lait")
    );
    assert_eq!(
        (entry("3").title.as_str(), entry("3").content_html.as_str()),
        ("Q&A", "<p>a &amp; b</p>"),
        "CDATA is left as written"
    );

    let atom = parse(atom.as_bytes(), &url, &url, now()).unwrap();
    assert_eq!(atom.title.as_deref(), Some("Q&A"));
    let [entry] = &atom.entries[..] else { panic!("{atom:?}") };
    assert_eq!(
        (entry.title.as_str(), entry.content_html.as_str(), entry.url.as_deref()),
        ("Q&A", "<p>R &amp; D</p>", Some("https://amp.example.org/e?a=1&b=2"))
    );

    let latin = parse(latin, &url, &url, now()).unwrap();
    assert_eq!(latin.title.as_deref(), Some("café & co"));
    assert_eq!(latin.entries[0].title, "naïve");
}

#[test]
fn a_flood_of_unclosed_declarations_is_read_in_one_pass() {
    let body = format!(r#"<rss version="2.0"><channel><title>t</title>{}"#, "<!".repeat(60_000));
    let url = Url::parse("https://flood.example.org/rss").unwrap();

    let started = std::time::Instant::now();
    let parsed = parse(body.as_bytes(), &url, &url, now());

    assert!(parsed.is_err());
    assert!(
        started.elapsed() < std::time::Duration::from_millis(1_500),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_json_feed_item_with_a_numeric_id_is_keyed_by_it_as_text() {
    let body = r#" {"version":"https://jsonfeed.org/version/1.1","title":"Numbers","items":[
        {"id":12345,"content_text":"integer"},{"id":1.5,"content_text":"decimal"},{"id":"text","content_text":"string"},
        {"content_text":"none","url":"https://numbers.example.org/none"}]}"#;
    let mismatched =
        r#"{"version":"https://jsonfeed.org/version/1.1","title":"Numbers","items":[{"id":"1","title":7}]}"#;
    let url = Url::parse("https://numbers.example.org/feed.json").unwrap();

    let mut keys: Vec<String> = parsed_body(body, url.as_str())
        .entries
        .into_iter()
        .map(|entry| entry.source_item_key)
        .collect();
    keys.sort_unstable();

    assert_eq!(keys, ["1.5", "12345", "https://numbers.example.org/none", "text"]);
    assert!(parse(mismatched.as_bytes(), &url, &url, now()).is_err());
}

#[test]
fn json_feeds_with_many_unclosed_html_tags_parse() {
    let feed = |items: Vec<String>| {
        format!(
            r#"{{"version":"https://jsonfeed.org/version/1.1","title":"Photos","items":[{}]}}"#,
            items.join(",")
        )
    };
    let photos = feed(
        (0..150)
            .map(|n| {
                format!(r#"{{"id":"{n}","content_html":"<img src=\"https://img.example.org/{n}.jpg\"> photo {n}"}}"#)
            })
            .collect(),
    );
    let lines = feed(vec![format!(
        r#"{{"id":"1","content_html":"{}"}}"#,
        "line<br>".repeat(200)
    )]);
    let escaped_ends = feed(vec![format!(
        r#"{{"id":"1","content_html":"{}"}}"#,
        r"<p>x<\/p>".repeat(65)
    )]);

    assert_eq!(
        parsed_body(&photos, "https://photos.example.org/feed.json")
            .entries
            .len(),
        150
    );
    for body in [lines, escaped_ends] {
        assert_eq!(
            parsed_body(&body, "https://photos.example.org/feed.json").entries.len(),
            1,
            "{body}"
        );
    }
}

#[test]
fn relative_xml_base_on_the_feed_and_its_entries_is_honored() {
    let body = r#"<feed xmlns="http://www.w3.org/2005/Atom" xml:base="/blog/"><title>Based</title>
        <link rel="alternate" href="./"/>
        <entry><id>1</id><title>One</title><updated>2026-11-10T18:00:00Z</updated><link href="one"/>
        <content type="html">&lt;img src="pic.jpg"&gt;</content></entry>
        <entry xml:base="2026/"><id>2</id><title>Two</title><updated>2026-11-11T18:00:00Z</updated><link href="two"/></entry>
        </feed>"#;
    let feed = parsed_body(body, "https://based.example.org/feeds/atom.xml");

    assert_eq!(feed.site_url.as_deref(), Some("https://based.example.org/blog/"));
    let links: Vec<Option<&str>> = feed.entries.iter().map(|entry| entry.url.as_deref()).collect();
    assert_eq!(
        links,
        [
            Some("https://based.example.org/blog/one"),
            Some("https://based.example.org/blog/2026/two")
        ]
    );
    assert!(
        feed.entries[0]
            .content_html
            .contains(r#"src="https://based.example.org/blog/pic.jpg""#),
        "{}",
        feed.entries[0].content_html
    );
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
fn a_json_feeds_own_feed_url_is_never_its_site() {
    let site = |fields: &str| {
        let body = format!(r#"{{"version":"https://jsonfeed.org/version/1.1","title":"J",{fields}"items":[]}}"#);
        parsed_body(&body, "https://json.example.org/feed.json").site_url
    };

    assert_eq!(site(r#""feed_url":"https://json.example.org/feed.json","#), None);
    assert_eq!(site(r#""feed_url":"https://elsewhere.example.org/feed.json","#), None);
    assert_eq!(
        site(r#""feed_url":"https://json.example.org/feed.json","home_page_url":"/blog/","#).as_deref(),
        Some("https://json.example.org/blog/")
    );
}

#[test]
fn a_redirected_feed_links_to_the_url_that_answered_and_keys_entries_by_the_stored_one() {
    let body = r#"<feed xmlns="http://www.w3.org/2005/Atom" xml:base="/blog/"><title>Moved</title>
        <link rel="alternate" href="./"/>
        <entry><id>1</id><title>One</title><updated>2026-11-10T18:00:00Z</updated><link href="one"/>
        <content type="html">&lt;img src="pic.jpg"&gt;</content></entry>
        </feed>"#;
    let rss = r#"<rss version="2.0"><channel><title>Moved</title><item><title>Two</title><link>two</link></item></channel></rss>"#;
    let stored = Url::parse("https://old.example.org/feeds/atom.xml").unwrap();
    let answered = Url::parse("https://new.example.org/feeds/atom.xml").unwrap();

    let feed = parse(body.as_bytes(), &stored, &answered, now()).unwrap();
    let rss = parse(rss.as_bytes(), &stored, &answered, now()).unwrap();

    assert_eq!(feed.site_url.as_deref(), Some("https://new.example.org/blog/"));
    let entry = &feed.entries[0];
    assert_eq!(entry.url.as_deref(), Some("https://new.example.org/blog/one"));
    assert!(
        entry
            .content_html
            .contains(r#"src="https://new.example.org/blog/pic.jpg""#),
        "{}",
        entry.content_html
    );
    assert_eq!(
        (rss.entries[0].source_item_key.as_str(), rss.entries[0].url.as_deref()),
        (
            "https://old.example.org/feeds/two",
            Some("https://new.example.org/feeds/two")
        )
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
