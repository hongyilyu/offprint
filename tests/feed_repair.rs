use std::time::{Duration, Instant};

use app::actions::feeds::parse::{ParsedFeed, parse};
use laravel::time::Timestamp;
use url::Url;

fn now() -> Timestamp {
    "2026-12-13T12:00:00Z".parse().unwrap()
}

fn parsed_body(body: &str, url: &str) -> ParsedFeed {
    let url = Url::parse(url).unwrap();

    parse(body.as_bytes(), None, &url, &url, now()).unwrap()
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
fn cdata_in_atom_xhtml_stays_text() {
    let body = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>CDATA</title>
        <entry><id>1</id><title>One</title><updated>2026-11-10T18:00:00Z</updated>
        <content type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml"><p>Literally <![CDATA[<b>b</b> & <script>x</script>]]> here</p></div></content></entry>
        <entry><id>2</id><title>Two</title><updated>2026-11-11T18:00:00Z</updated>
        <content type="html"><![CDATA[<p>a <b>b</b> &amp; c</p>]]></content></entry>
        </feed>"#;

    let feed = parsed_body(body, "https://cdata.example.org/feed.atom");
    let [one, two] = &feed.entries[..] else {
        panic!("{feed:?}")
    };

    assert_eq!(
        one.content_html,
        "<div><p>Literally &lt;b&gt;b&lt;/b&gt; &amp; &lt;script&gt;x&lt;/script&gt; here</p></div>"
    );
    assert_eq!(
        two.content_html, "<p>a <b>b</b> &amp; c</p>",
        "CDATA outside xhtml is left as written"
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

    let feed = parse(rss, None, &url, &url, now()).unwrap();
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

    let atom = parse(atom.as_bytes(), None, &url, &url, now()).unwrap();
    assert_eq!(atom.title.as_deref(), Some("Q&A"));
    let [entry] = &atom.entries[..] else { panic!("{atom:?}") };
    assert_eq!(
        (entry.title.as_str(), entry.content_html.as_str(), entry.url.as_deref()),
        ("Q&A", "<p>R &amp; D</p>", Some("https://amp.example.org/e?a=1&b=2"))
    );

    let latin = parse(latin, None, &url, &url, now()).unwrap();
    assert_eq!(latin.title.as_deref(), Some("café & co"));
    assert_eq!(latin.entries[0].title, "naïve");
}

#[test]
fn a_flood_of_unclosed_declarations_is_read_in_one_pass() {
    let url = Url::parse("https://flood.example.org/rss").unwrap();
    let read = |declarations: usize| {
        let body = format!(
            r#"<rss version="2.0"><channel><title>t</title>{}"#,
            "<!".repeat(declarations)
        );
        let started = Instant::now();
        assert!(parse(body.as_bytes(), None, &url, &url, now()).is_err());
        started.elapsed()
    };

    let (few, many) = (read(30_000), read(240_000));

    // Eight times the declarations take about eight times as long to read once, and 64 times as long
    // to read once per declaration; the margin is for a loaded machine...
    assert!(many < few * 32 + Duration::from_millis(500), "{few:?}, then {many:?}");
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
    assert!(parse(mismatched.as_bytes(), None, &url, &url, now()).is_err());
}

#[test]
fn a_json_feed_that_starts_with_a_byte_order_mark_parses() {
    let body = "\u{feff} {\"version\":\"https://jsonfeed.org/version/1.1\",\"title\":\"Marked\",\"items\":[{\"id\":\"1\",\"content_text\":\"hi\"}]}";

    let feed = parsed_body(body, "https://bom.example.org/feed.json");

    assert_eq!(feed.title.as_deref(), Some("Marked"));
    assert_eq!(feed.entries.len(), 1);
}
