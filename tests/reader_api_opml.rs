mod support;

use std::time::{Duration, Instant};

use app::models::{Feed, User};
use laravel::http::client;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use support::{ReaderRequest, assert_bad_request, assert_ok_body, library, sign_in};

async fn import(app: &Application, auth: &str, document: impl Into<String>) -> TestResponse {
    app.post("/reader/api/0/subscription/import")
        .reader(auth)
        .header("content-type", "text/xml")
        .body(document.into())
        .await
}

/// Each subscription's URL with the folder it's in, if any, in the order subscription/list gives.
async fn filed(app: &Application, auth: &str) -> Vec<(String, Option<String>)> {
    let list = app
        .get("/reader/api/0/subscription/list?output=json")
        .reader(auth)
        .await;

    list.json()["subscriptions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|subscription| {
            let folder = subscription["categories"][0]["label"].as_str().map(str::to_owned);
            (subscription["url"].as_str().unwrap().to_owned(), folder)
        })
        .collect()
}

/// An OPML document whose body lists these outlines.
fn opml(outlines: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><opml version="1.0"><head><title>t</title></head><body>{outlines}</body></opml>"#
    )
}

fn feeds(count: usize) -> String {
    (0..count)
        .map(|index| format!(r#"<outline type="rss" xmlUrl="https://feed-{index}.example.org/feed.xml"/>"#))
        .collect()
}

#[laravel::test]
async fn import_files_feeds_in_the_folder_of_their_top_outline_and_skips_what_it_cant_subscribe_to(
    app: Application,
) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let http = client::fake();
    let document = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE opml [<!ENTITY secret SYSTEM "file:///etc/passwd"><!ENTITY name "Expanded">]>
<opml version="1.0">
  <head><title>Fish & Chips's feeds</title></head>
  <body>
    <outline text="Top" title="Top" type="rss" xmlUrl="https://top.example.org/feed.xml" htmlUrl="https://top.example.org/"/>
    <outline text=" Tech " title="Technology">
      <outline text="Rust" type="rss" xmlUrl="https://rust.example.org/feed?a=1&amp;b=2"/>
      <outline text="Loopback" type="rss" xmlUrl="http://127.0.0.1:8000/feed"/>
      <outline text="File" type="rss" xmlUrl="file:///etc/passwd"/>
      <outline text="Entity" type="rss" xmlUrl="https://entity.example.org/&secret;"/>
      <outline text="Not a URL" type="rss" xmlUrl="not a url"/>
    </outline>
    <outline title="News">
      <outline text="World">
        <outline text="Deep" type="rss" xmlUrl="https://deep.example.org/feed"/>
      </outline>
    </outline>
    <outline text=".."><outline xmlUrl="https://dots.example.org/feed"/></outline>
    <outline text="&name;"><outline xmlUrl="https://named.example.org/feed"/></outline>
    <outline text="Moved"><outline xmlUrl="https://example.org/feed.xml"/></outline>
    <outline text="News & Politics"><outline xmlUrl="https://example.org/feed?format=rss&lang=en"/></outline>
  </body>
</opml>"#;

    let imported = import(&app, &auth, document).await;

    assert_ok_body(&imported);
    let folder = |name: &str| Some(name.to_owned());
    let mut subscriptions = filed(&app, &auth).await;
    subscriptions.sort();
    assert_eq!(
        subscriptions,
        [
            ("https://deep.example.org/feed".to_owned(), folder("News")),
            ("https://dots.example.org/feed".to_owned(), None),
            ("https://entity.example.org/&secret;".to_owned(), folder("Tech")),
            ("https://example.org/feed.xml".to_owned(), folder("Moved")),
            (
                "https://example.org/feed?format=rss&lang=en".to_owned(),
                folder("News & Politics")
            ),
            ("https://named.example.org/feed".to_owned(), folder("&name;")),
            ("https://rust.example.org/feed?a=1&b=2".to_owned(), folder("Tech")),
            ("https://top.example.org/feed.xml".to_owned(), None),
        ],
        "nested outlines file into the top one, refused URLs are skipped, a value that doesn't decode, such \
         as one with a bare &, reads as written, and a refused folder name leaves its feeds unfiled"
    );
    http.assert_nothing_sent();
    let now = laravel::now().timestamp();
    let deep = Feed::first_where(Feed::url.eq("https://deep.example.org/feed"))
        .await?
        .unwrap();
    assert!(
        deep.next_fetch_at <= now && deep.last_fetched_at.is_none(),
        "due for the tick"
    );

    let again = import(&app, &auth, document).await;
    assert_ok_body(&again);
    assert_eq!(filed(&app, &auth).await.len(), 8, "importing again changes nothing");

    Ok(())
}

#[laravel::test]
async fn import_refuses_what_isnt_an_opml_document_of_at_most_1000_feeds_and_10_mib(
    app: Application,
) -> laravel::Result<()> {
    let auth = sign_in(&app, &User::factory().create().await?).await;

    for (document, case) in [
        (String::new(), "an empty body"),
        ("not xml at all".to_owned(), "text"),
        (
            r#"<html><body><outline xmlUrl="https://a.example.org/feed"/></body></html>"#.to_owned(),
            "another root element",
        ),
        (
            r#"<opml><body><outline xmlUrl="https://a.example.org/feed"></body></opml>"#.to_owned(),
            "mismatched tags",
        ),
        (
            r#"<opml><body><outline text="News"><outline xmlUrl="https://a.example.org/feed"/>"#.to_owned(),
            "an unclosed document",
        ),
        (
            r#"<opml/><outline text="News"><outline xmlUrl="https://a.example.org/feed"/></outline>"#.to_owned(),
            "an outline after the root",
        ),
        (format!("{}<opml/>", opml(&feeds(1))), "a second root"),
        (format!("{} and more", opml(&feeds(1))), "text after the root"),
        (
            opml(r#"<outline text="News"><outline type=rss xmlUrl="https://a.example.org/feed"/></outline>"#),
            "an unquoted attribute",
        ),
        (
            opml(r#"<outline text="News"><outline xmlUrl="https://a.example.org/feed" type/></outline>"#),
            "an attribute without a value",
        ),
        (opml(&feeds(1_001)), "1,001 feeds"),
    ] {
        assert_bad_request(&import(&app, &auth, document).await, case);
    }
    app.assert_database_empty("subscriptions").await;
    app.assert_database_empty("folders").await;
    let fetched = app.get("/reader/api/0/subscription/import").reader(&auth).await;
    assert_eq!(fetched.status(), StatusCode::METHOD_NOT_ALLOWED, "import by GET");
    app.post("/reader/api/0/subscription/import")
        .body(opml(&feeds(1)))
        .await
        .assert_unauthorized();

    assert_ok_body(&import(&app, &auth, opml(&feeds(1_000))).await);
    app.assert_database_count("subscriptions", 1_000).await;

    let padded = |bytes: usize| {
        let document = opml(&feeds(1).replace("feed-0", "padded"));
        format!("{document}<!--{}-->", "x".repeat(bytes - document.len() - 7))
    };
    let largest = padded(10 * 1024 * 1024);
    assert_ok_body(&import(&app, &auth, largest).await);
    let too_large = import(&app, &auth, padded(10 * 1024 * 1024 + 1)).await;
    assert_eq!(too_large.status(), StatusCode::PAYLOAD_TOO_LARGE);
    app.assert_database_count("subscriptions", 1_001).await;

    Ok(())
}

#[laravel::test]
async fn import_reads_an_outline_with_tens_of_thousands_of_repeated_attribute_names_at_once(
    app: Application,
) -> laravel::Result<()> {
    let auth = sign_in(&app, &User::factory().create().await?).await;
    let names: String = (0..40_000).map(|n| format!(r#" a{n}="""#)).collect();
    let repeats = r#" a39999="""#.repeat(40_000);
    let document = opml(&format!(
        r#"<outline{names}{repeats}><outline xmlUrl="https://crowded.example.org/feed"/></outline>"#
    ));

    let started = Instant::now();
    let imported = import(&app, &auth, document).await;

    // A debug build answers in about 0.1 s; reading the names quadratically took minutes...
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    assert_ok_body(&imported);
    assert_eq!(
        filed(&app, &auth).await,
        [("https://crowded.example.org/feed".to_owned(), None)]
    );

    Ok(())
}
