//! The browser's subscriptions and folders: listing, subscribing, renaming, refiling and removing them, for
//! the signed-in account only. Where each feed's polling stands and "Fetch now" are in
//! web_api_feed_refreshes.rs.

mod support;

use std::sync::Arc;

use app::actions::feeds::{self, InRequest, POLLER_LOCK};
use app::actions::subscriptions::{self, FeedUrl};
use app::models::{FailureKind, Feed, Folder, Subscription, User};
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::task;
use laravel::testing::prelude::*;
use support::{Client, assert_bad_request, assert_json_error, assert_ok_body, library, parser, rss};
use tokio::sync::Notify;

/// Every endpoint here, with a body for the ones that write. `{feed}` stands for a feed's id.
const ENDPOINTS: [(&str, &str, Option<&str>); 8] = [
    ("GET", "/web-api/subscriptions", None),
    (
        "POST",
        "/web-api/subscriptions",
        Some(r#"{"url":"https://example.org/new.xml"}"#),
    ),
    ("PATCH", "/web-api/subscriptions/{feed}", Some(r#"{"title":"Renamed"}"#)),
    ("DELETE", "/web-api/subscriptions/{feed}", None),
    ("POST", "/web-api/subscriptions/{feed}/refresh", None),
    ("GET", "/web-api/folders", None),
    ("PATCH", "/web-api/folders/Tech", Some(r#"{"name":"Renamed"}"#)),
    ("DELETE", "/web-api/folders/Tech", None),
];

#[laravel::test]
async fn a_guest_gets_a_json_401_from_every_endpoint(app: Application) {
    for (method, path, body) in ENDPOINTS {
        let path = path.replace("{feed}", "1");
        let response = app
            .request(method.parse().unwrap(), &path)
            .header("content-type", "application/json")
            .body(body.unwrap_or_default())
            .await;

        assert_json_error(&response, 401, &format!("{method} {path}"));
    }
}

#[laravel::test]
async fn a_cross_site_write_without_the_xsrf_token_changes_nothing(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let path = |path: &str| path.replace("{feed}", &library.blog.id.to_string());

    for (method, raw_path, body) in ENDPOINTS.into_iter().filter(|(method, ..)| *method != "GET") {
        let path = path(raw_path);
        let response = app
            .request(method.parse().unwrap(), &path)
            .acting_as(&library.alice)
            .header("sec-fetch-site", "cross-site")
            .header("content-type", "application/json")
            .body(body.unwrap_or_default())
            .await;

        assert_json_error(&response, 403, &format!("{method} {path}"));
    }

    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": library.blog.id, "title": null }),
    )
    .await;
    app.assert_database_has("folders", json!({ "user_id": library.alice.id, "name": "Tech" }))
        .await;
    app.assert_database_missing("feeds", json!({ "url": "https://example.org/new.xml" }))
        .await;

    Ok(())
}

#[laravel::test]
async fn subscriptions_list_the_accounts_own_feeds_with_folders_and_unread_counts(app: Application) {
    let library = library().await;

    app.get("/web-api/subscriptions")
        .acting_as(&library.alice)
        .await
        .assert_ok()
        .assert_json_count_at("subscriptions", 1)
        .assert_json(json!({
            "subscriptions": [{
                "feed_id": library.blog.id,
                "title": "Example Blog",
                "url": "https://example.org/feed.xml",
                "site_url": "https://example.org/",
                "folder": "Tech",
                "unread": 4,
                "status": { "state": "waiting" },
            }]
        }));

    app.get("/web-api/subscriptions")
        .acting_as(&library.bob)
        .await
        .assert_json_count_at("subscriptions", 1)
        .assert_json_path("subscriptions.0.feed_id", library.bob_feed.id)
        .assert_json_path("subscriptions.0.unread", 3)
        .assert_json_path("subscriptions.0.folder", json!(null));
}

/// A site's page typed into the feed address box is the browser's ordinary mistake: its own first fetch
/// finding no feed refuses the address and keeps no subscription, so no feed is left failing forever. The
/// same address typed again within the minute is refused for what that fetch found, and after it, it's
/// fetched and refused again.
#[laravel::test]
async fn subscribing_in_the_browser_to_a_page_that_isnt_a_feed_is_refused(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let _parser = parser();
    let http = client::fake().with("blog.example.org/*", "<!doctype html><html><body>A blog</body></html>");
    let refused = async || {
        app.post("/web-api/subscriptions")
            .acting_as(&user)
            .json(json!({ "url": "https://blog.example.org/" }))
            .await
            .assert_invalid(&["url"]);
    };

    refused().await;
    app.travel(5.seconds());
    refused().await;
    http.assert_sent_count(1);

    app.travel(1.minutes());
    refused().await;

    http.assert_sent_count(2);
    app.assert_database_count("subscriptions", 0).await;
    let feed = Feed::first_where(Feed::url.eq("https://blog.example.org/"))
        .await?
        .unwrap();
    assert_eq!(feed.failure_kind, Some(FailureKind::NotAFeed));

    Ok(())
}

/// An address refused as not a feed can start serving one, so a refusal answers another add of it only
/// within the minute: after that, any account's add fetches it again.
#[laravel::test]
async fn a_refused_address_that_serves_a_feed_a_minute_later_is_fetched_again(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (alice, bob) = (User::factory().create().await?, User::factory().create().await?);
    let url = "https://blog.example.org/feed.xml";
    let _parser = parser();
    let page = client::fake().with("blog.example.org/*", "<!doctype html><html><body>A blog</body></html>");
    app.post("/web-api/subscriptions")
        .acting_as(&alice)
        .json(json!({ "url": url }))
        .await
        .assert_invalid(&["url"]);
    drop(page);
    let fixed = client::fake().with("blog.example.org/*", rss(&[("a", "A")]));

    app.travel(61.seconds());
    app.post("/web-api/subscriptions")
        .acting_as(&bob)
        .json(json!({ "url": url }))
        .await
        .assert_created()
        .assert_json_path("title", "Fixture");

    fixed.assert_sent_count(1);

    Ok(())
}

/// A new feed whose first fetch failed, and whose only reader then left, is added by another account a
/// minute after the poller last tried it. The publisher has recovered, so the add fetches it again and
/// names it by its own title.
#[laravel::test]
async fn a_failed_feed_nobody_reads_is_fetched_when_added_a_minute_after_its_last_try(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let (alice, bob) = (User::factory().create().await?, User::factory().create().await?);
    let url = "https://flaky.example.org/feed.xml";
    let _parser = parser();
    let down = client::fake().with("flaky.example.org/*", client::response().status(503));
    app.post("/web-api/subscriptions")
        .acting_as(&alice)
        .json(json!({ "url": url }))
        .await
        .assert_created();
    app.travel(61.seconds());
    feeds::refresh_due_feeds().await?;
    down.assert_sent_count(2);
    let feed = Feed::first_where(Feed::url.eq(url)).await?.unwrap();
    app.delete(format!("/web-api/subscriptions/{}", feed.id))
        .acting_as(&alice)
        .await
        .assert_no_content();
    drop(down);
    let recovered = client::fake().with("flaky.example.org/*", rss(&[("a", "A")]));

    app.travel(61.seconds());
    app.post("/web-api/subscriptions")
        .acting_as(&bob)
        .json(json!({ "url": url }))
        .await
        .assert_created()
        .assert_json_path("title", "Fixture");

    recovered.assert_sent_count(1);

    Ok(())
}

/// A page's first fetch claimed it and then stopped with its process, such as in a deploy. The claim says
/// nothing of the page, so adding it again fetches it and refuses it.
#[laravel::test]
async fn a_page_whose_first_fetch_stopped_with_its_process_is_fetched_when_added_again(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let url = "https://blog.example.org/";
    let claimed_at = laravel::now().timestamp() - 30.seconds();
    create!(Feed::factory() {
        url: url,
        failure_count: 1,
        failure_kind: FailureKind::Unfinished,
        failing_since: claimed_at,
        last_refresh_at: claimed_at,
        next_fetch_at: claimed_at + 10.minutes(),
    })
    .await?;
    let _parser = parser();
    let http = client::fake().with("blog.example.org/*", "<!doctype html><html><body>A blog</body></html>");

    app.post("/web-api/subscriptions")
        .acting_as(&user)
        .json(json!({ "url": url }))
        .await
        .assert_invalid(&["url"]);

    http.assert_sent_count(1);
    app.assert_database_count("subscriptions", 0).await;

    Ok(())
}

/// Two accounts add one new feed at once. The second's add found that no account reads the feed before the
/// first's fetch stored it, and asks for its first fetch only after that fetch: it finds the feed
/// fetched, sends nothing, and answers with the feed's own title. Sending nothing spends none of its
/// in-request fetches. The request finds this before it takes the lock; the look under the lock is
/// `under_the_lock_a_request_refreshes_only_a_feed_no_refresh_has_answered`.
#[laravel::test]
async fn a_second_account_adding_a_feed_the_first_just_fetched_sends_no_second_request(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let (alice, bob) = (User::factory().create().await?, User::factory().create().await?);
    let url = "https://news.example.org/feed.xml";
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    app.post("/web-api/subscriptions")
        .acting_as(&alice)
        .json(json!({ "url": url }))
        .await
        .assert_created()
        .assert_json_path("title", "Fixture");
    http.assert_sent_count(1);
    let feed = Feed::first_where(Feed::url.eq(url)).await?.unwrap();
    // Bob's add goes on as `subscriptions::add` does once it found the feed new.
    let first_fetch = feeds::refresh_in_request(bob.id, feed.id).await?;
    let subscribed = subscriptions::subscribe(bob.id, &FeedUrl::parse(url).unwrap(), None).await?;

    assert_eq!(first_fetch, InRequest::Fetched);
    http.assert_sent_count(1);
    assert_eq!(subscribed.title, "Fixture");
    app.post("/web-api/subscriptions")
        .acting_as(&bob)
        .json(json!({ "url": "https://other.example.org/feed.xml" }))
        .await
        .assert_created()
        .assert_json_path("title", "Fixture");
    http.assert_sent_count(2);

    Ok(())
}

/// An add that meets another refresh holding the poller's lock fetches nothing, so it leaves the account
/// its in-request fetch: its next new feed in the same minute still gets its first fetch. The test
/// session holds the lock as another process would, in a session lock it can let go of before the test
/// ends.
#[laravel::test]
async fn an_add_that_met_a_held_lock_leaves_the_account_its_fetch_for_the_minute(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));
    let add = async |url: &str| {
        app.post("/web-api/subscriptions")
            .acting_as(&user)
            .json(json!({ "url": url }))
            .await
    };

    let held = db::query!("SELECT pg_try_advisory_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    assert_eq!(held, Some(true), "the test session takes the lock first");
    let added = add("https://one.example.org/feed.xml").await;
    db::query!("SELECT pg_advisory_unlock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    added
        .assert_created()
        .assert_nothing_reported()
        .assert_json_path("title", "https://one.example.org/feed.xml");
    http.assert_nothing_sent();
    add("https://two.example.org/feed.xml")
        .await
        .assert_created()
        .assert_json_path("title", "Fixture");

    http.assert_sent_count(1);

    Ok(())
}

/// No refresh has answered a feed's first fetch yet, so it runs whatever the feed's schedule says, such as
/// a time a little ahead of this process's clock, written by another process's.
#[laravel::test]
async fn a_first_fetch_runs_before_the_feed_is_due(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let feed = create!(Feed::factory() {
        next_fetch_at: laravel::now().timestamp() + 1.second(),
    })
    .await?;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));

    let first_fetch = feeds::refresh_in_request(user.id, feed.id).await?;

    assert_eq!(first_fetch, InRequest::Fetched);
    http.assert_sent_count(1);

    Ok(())
}

/// A refused subscribe changes none of the account's folders: a folder it names that the account doesn't
/// have isn't made, and one it has keeps what it holds.
#[laravel::test]
async fn a_refused_browser_subscribe_leaves_the_folders_as_they_were(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let _parser = parser();
    let http = client::fake().with("*.example.org/*", "<!doctype html><html><body>A blog</body></html>");

    for (url, folder) in [
        ("https://blog.example.org/", "News"),
        ("https://shop.example.org/", "Tech"),
    ] {
        app.post("/web-api/subscriptions")
            .acting_as(&library.alice)
            .json(json!({ "url": url, "folder": folder }))
            .await
            .assert_invalid(&["url"]);
        app.travel(1.minutes());
    }

    http.assert_sent_count(2);
    let mut folders: Vec<String> = Folder::query()
        .filter(Folder::user_id.eq(library.alice.id))
        .get()
        .await?
        .into_iter()
        .map(|folder| folder.name)
        .collect();
    folders.sort_unstable();
    assert_eq!(folders, ["Empty", "Tech"]);
    app.get("/web-api/subscriptions")
        .acting_as(&library.alice)
        .await
        .assert_json_count_at("subscriptions", 1)
        .assert_json_path("subscriptions.0.feed_id", library.blog.id)
        .assert_json_path("subscriptions.0.folder", "Tech");

    Ok(())
}

/// A reader who reloads or closes the tab while a new feed's first fetch runs drops the request there. It
/// was never answered, so it leaves nothing for the account, for a feed or a page alike, and the fetch
/// still finishes on its own.
#[laravel::test]
async fn a_browser_subscribe_dropped_during_its_first_fetch_leaves_nothing(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let _parser = parser();
    let fetching = Arc::new(Notify::new());
    let _http = client::fake().with("*.example.org/*", {
        let fetching = fetching.clone();
        move |request: &client::Request| {
            fetching.notify_one();
            if request.url().starts_with("https://news.") {
                rss(&[("a", "A")])
            } else {
                "<!doctype html><html><body>A blog</body></html>".to_owned()
            }
        }
    });

    for url in ["https://news.example.org/feed.xml", "https://blog.example.org/"] {
        let subscribe = app
            .post("/web-api/subscriptions")
            .acting_as(&user)
            .json(json!({ "url": url, "folder": "News" }));
        task::select! {
            _ = subscribe => panic!("the subscribe answered before its fetch reached the publisher"),
            () = fetching.notified() => {}
        }
        while feeds::refresh_due_feeds().await?.is_none() {}
        app.travel(1.minutes());
    }

    app.assert_database_count("subscriptions", 0).await;
    app.assert_database_count("folders", 0).await;
    let feed = Feed::first_where(Feed::url.eq("https://news.example.org/feed.xml"))
        .await?
        .unwrap();
    assert!(feed.last_fetched_at.is_some(), "the fetch finished without the request");
    let page = Feed::first_where(Feed::url.eq("https://blog.example.org/"))
        .await?
        .unwrap();
    assert_eq!(page.failure_kind, Some(FailureKind::NotAFeed));

    Ok(())
}

/// Adding a failing shared feed again asks for an extra try, which the next tick runs without counting it
/// as another failure in a row, so deleting and adding a feed can't push the next try later for every
/// account that reads it.
#[laravel::test]
async fn adding_a_failing_feed_again_asks_for_a_try_that_keeps_its_backoff(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let now = laravel::now().timestamp();
    let (since, later, kind) = (now - 3.hours(), now + 1.hour(), FailureKind::Status(503));
    db::query!(
        "UPDATE feeds SET last_error = 'the server answered 503', failure_count = 3, failure_kind = {kind},
             failing_since = {since}, last_fetched_at = {since}, last_refresh_at = {since}, next_fetch_at = {later}
         WHERE id = {library.blog.id}"
    )
    .update()
    .await?;
    let _parser = parser();
    let failing = client::fake().with("example.org/feed.xml", client::response().status(503));
    let path = format!("/web-api/subscriptions/{}", library.blog.id);

    app.delete(&path).acting_as(&library.alice).await.assert_no_content();
    app.post("/web-api/subscriptions")
        .acting_as(&library.alice)
        .json(json!({ "url": "https://example.org/feed.xml" }))
        .await
        .assert_created()
        .assert_json_path("feed_id", library.blog.id);

    let feed = Feed::find(library.blog.id).await?.unwrap();
    assert_eq!((feed.refresh_requested_at, feed.next_fetch_at), (Some(now), later));
    feeds::refresh_due_feeds().await?;
    let tries = failing
        .sent()
        .iter()
        .filter(|request| request.url() == library.blog.url)
        .count();
    assert_eq!(tries, 1);
    let feed = Feed::find(library.blog.id).await?.unwrap();
    assert_eq!((feed.failure_count, feed.refresh_requested_at), (3, None));
    assert!(feed.next_fetch_at <= later, "the next try is never later than it was");

    Ok(())
}

/// A new feed whose first fetch fails is still subscribed, in the folder asked for. The account subscribes
/// after that fetch, to a feed that is now failing, so the next tick gives it the extra try a failing feed
/// gets, without counting it as another failure in a row.
#[laravel::test]
async fn a_new_feed_whose_first_fetch_fails_is_filed_and_tried_again_at_the_next_tick(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let url = "https://news.example.org/feed.xml";
    let _parser = parser();
    let failing = client::fake().with("news.example.org/*", client::response().status(503));

    app.post("/web-api/subscriptions")
        .acting_as(&user)
        .json(json!({ "url": url, "folder": "News" }))
        .await
        .assert_created()
        .assert_json_path("title", url);
    app.get("/web-api/subscriptions")
        .acting_as(&user)
        .await
        .assert_json_count_at("subscriptions", 1)
        .assert_json_path("subscriptions.0.folder", "News");
    let feed = Feed::first_where(Feed::url.eq(url)).await?.unwrap();
    assert_eq!(
        (feed.failure_count, feed.refresh_requested_at),
        (1, Some(laravel::now().timestamp()))
    );

    feeds::refresh_due_feeds().await?;
    failing.assert_sent_count(2);
    let feed = Feed::find(feed.id).await?.unwrap();
    assert_eq!((feed.failure_count, feed.refresh_requested_at), (1, None));

    Ok(())
}

/// Both APIs parse text into the same types, so a native client and the browser are refused the same
/// input.
#[laravel::test]
async fn the_browser_is_refused_what_the_reader_api_refuses(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let native = Client::new(&app, &library.alice).await;
    let blog = format!("feed/{}", library.blog.id);
    let subscription = format!("/web-api/subscriptions/{}", library.blog.id);
    let browser_patch =
        async |path: &str, body: serde_json::Value| app.patch(path).acting_as(&library.alice).json(body).await;
    let too_long = "é".repeat(256);

    for (encoded, url) in [
        ("http:%2F%2F10.0.0.8%2Ffeed.xml", "http://10.0.0.8/feed.xml"),
        ("https:%2F%2Fexample.org%2F%00.xml", "https://example.org/\u{0}.xml"),
    ] {
        assert_eq!(native.quickadd(encoded).await["numResults"], json!(0), "{url}");
        app.post("/web-api/subscriptions")
            .acting_as(&library.alice)
            .json(json!({ "url": url }))
            .await
            .assert_invalid(&["url"]);
    }
    app.assert_database_count("feeds", 2).await;

    for (encoded, text) in [(too_long.as_str(), too_long.as_str()), ("Te%00ch", "Te\u{0}ch")] {
        let filed = native
            .post(
                "subscription/edit",
                format!("s={blog}&ac=edit&a=user/-/label/{encoded}"),
            )
            .await;
        assert_bad_request(&filed, "filing in the folder");
        browser_patch(&subscription, json!({ "folder": text }))
            .await
            .assert_invalid(&["folder"]);

        let renamed = native
            .post("rename-tag", format!("s=user/-/label/Tech&dest=user/-/label/{encoded}"))
            .await;
        assert_bad_request(&renamed, "renaming the folder");
        browser_patch("/web-api/folders/Tech", json!({ "name": text }))
            .await
            .assert_invalid(&["name"]);

        let titled = native
            .post("subscription/edit", format!("s={blog}&ac=edit&t={encoded}"))
            .await;
        assert_bad_request(&titled, "renaming the subscription");
        browser_patch(&subscription, json!({ "title": text }))
            .await
            .assert_invalid(&["title"]);
    }
    // An empty name is refused too; `folder: null` is how the browser unfiles...
    for dots in [".", "..", "", "   "] {
        let filed = native
            .post("subscription/edit", format!("s={blog}&ac=edit&a=user/-/label/{dots}"))
            .await;
        assert_bad_request(&filed, "filing in a dot-segment or empty folder");
        browser_patch(&subscription, json!({ "folder": dots }))
            .await
            .assert_invalid(&["folder"]);
        app.post("/web-api/subscriptions")
            .acting_as(&library.alice)
            .json(json!({ "url": "https://example.org/other.xml", "folder": dots }))
            .await
            .assert_invalid(&["folder"]);

        let renamed = native
            .post("rename-tag", format!("s=user/-/label/Tech&dest=user/-/label/{dots}"))
            .await;
        assert_bad_request(&renamed, "renaming the folder to a dot segment");
        browser_patch("/web-api/folders/Tech", json!({ "name": dots }))
            .await
            .assert_invalid(&["name"]);
    }
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": library.blog.id, "title": null }),
    )
    .await;
    assert_eq!(native.folders().await, ["user/-/label/Empty", "user/-/label/Tech"]);

    Ok(())
}

/// Both APIs trim a folder name the same way and allow the same longest folder name and title.
#[laravel::test]
async fn the_browser_is_allowed_what_the_reader_api_allows(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let native = Client::new(&app, &library.alice).await;
    let blog = format!("feed/{}", library.blog.id);
    let subscription = format!("/web-api/subscriptions/{}", library.blog.id);
    let browser_patch =
        async |path: &str, body: serde_json::Value| app.patch(path).acting_as(&library.alice).json(body).await;
    let longest = "é".repeat(255);

    let folder = async || {
        app.get("/web-api/subscriptions").acting_as(&library.alice).await.json()["subscriptions"][0]["folder"].clone()
    };
    browser_patch(&subscription, json!({ "folder": null }))
        .await
        .assert_no_content();
    assert_ok_body(
        &native
            .post(
                "subscription/edit",
                format!("s={blog}&ac=edit&a=user/-/label/%20Tech%20"),
            )
            .await,
    );
    assert_eq!(folder().await, "Tech");
    browser_patch(&subscription, json!({ "folder": null }))
        .await
        .assert_no_content();
    browser_patch(&subscription, json!({ "folder": " Tech " }))
        .await
        .assert_no_content();
    assert_eq!(folder().await, "Tech");
    assert_eq!(native.folders().await, ["user/-/label/Empty", "user/-/label/Tech"]);

    assert_ok_body(
        &native
            .post(
                "subscription/edit",
                format!("s={blog}&ac=edit&a=user/-/label/{longest}&t={longest}"),
            )
            .await,
    );
    browser_patch(&subscription, json!({ "folder": longest, "title": longest }))
        .await
        .assert_no_content();
    app.get("/web-api/subscriptions")
        .acting_as(&library.alice)
        .await
        .assert_json_path("subscriptions.0.folder", longest.as_str())
        .assert_json_path("subscriptions.0.title", longest.as_str());

    Ok(())
}

#[laravel::test]
async fn subscribing_shares_one_feed_per_url_and_files_it_in_a_folder(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let url = "https://news.example.org/feed.xml?format=rss";
    let _parser = parser();
    let http = client::fake().with("news.example.org/*", rss(&[("a", "A")]));

    let alice = app
        .post("/web-api/subscriptions")
        .acting_as(&library.alice)
        .json(json!({ "url": format!("  {url} "), "folder": "News" }))
        .await;
    alice.assert_created().assert_json_path("title", "Fixture");
    let feed = Feed::first_where(Feed::url.eq(url)).await?.unwrap();
    alice.assert_json_path("feed_id", feed.id);
    assert_eq!(
        feed.last_fetched_at,
        Some(laravel::now().timestamp()),
        "the new feed is fetched during the request, as quickadd fetches it"
    );

    app.post("/web-api/subscriptions")
        .acting_as(&library.bob)
        .json(json!({ "url": url }))
        .await
        .assert_created()
        .assert_json_path("feed_id", feed.id)
        .assert_json_path("title", "Fixture");

    http.assert_sent_count(1);
    app.assert_database_count("feeds", 3).await;
    let news = Folder::first_where(Folder::user_id.eq(library.alice.id) & Folder::name.eq("News"))
        .await?
        .unwrap();
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": feed.id, "folder_id": news.id }),
    )
    .await;
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.bob.id, "feed_id": feed.id, "folder_id": null }),
    )
    .await;

    Ok(())
}

/// Subscribing and filing commit together, so a subscription never exists without the folder it was
/// asked for.
#[laravel::test]
async fn a_subscription_that_cannot_be_filed_is_not_made(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let _parser = parser();
    let _http = client::fake().with("example.org/new.xml", rss(&[("a", "A")]));
    db::query!(
        "CREATE FUNCTION refuse_folders() RETURNS trigger LANGUAGE plpgsql AS
         $$ BEGIN RAISE EXCEPTION 'no new folders'; END $$"
    )
    .statement()
    .await?;
    db::query!("CREATE TRIGGER refuse_folders BEFORE INSERT ON folders FOR EACH ROW EXECUTE FUNCTION refuse_folders()")
        .statement()
        .await?;

    app.post("/web-api/subscriptions")
        .acting_as(&library.alice)
        .json(json!({ "url": "https://example.org/new.xml", "folder": "News" }))
        .await
        .assert_server_error();

    let feed = Feed::first_where(Feed::url.eq("https://example.org/new.xml"))
        .await?
        .unwrap();
    app.assert_database_missing(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": feed.id }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn only_public_web_feed_urls_can_be_subscribed_to(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let too_long = format!("https://example.org/{}", "a".repeat(2_048));

    for url in [
        "",
        "not a url",
        "ftp://example.org/feed.xml",
        "javascript:alert(1)",
        "http://localhost/feed.xml",
        "http://127.0.0.1/feed.xml",
        "http://10.0.0.8/feed.xml",
        "https://router.internal/feed.xml",
        "https://example.org/\u{0}.xml",
        too_long.as_str(),
    ] {
        app.post("/web-api/subscriptions")
            .acting_as(&user)
            .json(json!({ "url": url }))
            .await
            .assert_invalid(&["url"]);
    }
    app.assert_database_count("feeds", 0).await;

    app.post("/web-api/subscriptions")
        .acting_as(&user)
        .json(json!({ "url": "https://example.org/feed.xml", "folder": "a\u{0}b" }))
        .await
        .assert_invalid(&["folder"]);
    app.assert_database_count("feeds", 0).await;

    Ok(())
}

#[laravel::test]
async fn a_subscription_is_renamed_refiled_and_unfiled(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let path = format!("/web-api/subscriptions/{}", library.blog.id);
    let subscription = async || {
        Subscription::first_where(
            Subscription::user_id.eq(library.alice.id) & Subscription::feed_id.eq(library.blog.id),
        )
        .await
        .unwrap()
        .unwrap()
    };

    app.patch(&path)
        .acting_as(&library.alice)
        .json(json!({ "title": "My Blog" }))
        .await
        .assert_no_content();
    let renamed = subscription().await;
    assert_eq!(renamed.title.as_deref(), Some("My Blog"));
    let tech_id = renamed.folder_id;

    app.patch(&path)
        .acting_as(&library.alice)
        .json(json!({ "folder": "Reading" }))
        .await
        .assert_no_content();
    let refiled = subscription().await;
    let reading = Folder::first_where(Folder::user_id.eq(library.alice.id) & Folder::name.eq("Reading"))
        .await?
        .unwrap();
    assert_eq!(refiled.folder_id, Some(reading.id));
    assert_ne!(refiled.folder_id, tech_id);
    assert_eq!(refiled.title.as_deref(), Some("My Blog"));

    app.patch(&path)
        .acting_as(&library.alice)
        .json(json!({ "folder": null }))
        .await
        .assert_no_content();
    assert_eq!(subscription().await.folder_id, None);

    for body in [
        json!({ "title": "" }),
        json!({ "title": "x\u{0}y" }),
        json!({ "folder": "y\u{0}z" }),
    ] {
        let response = app.patch(&path).acting_as(&library.alice).json(&body).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    for blank in ["", "   "] {
        app.patch(&path)
            .acting_as(&library.alice)
            .json(json!({ "title": blank }))
            .await
            .assert_invalid_messages(&[("title", "A title can't be empty")]);
    }
    assert_eq!(subscription().await.title.as_deref(), Some("My Blog"));

    app.patch(&path)
        .acting_as(&library.alice)
        .json(json!({ "title": null }))
        .await
        .assert_no_content();
    assert_eq!(subscription().await.title, None, "back to the publisher's title");
    app.get("/web-api/subscriptions")
        .acting_as(&library.alice)
        .await
        .assert_json_path("subscriptions.0.title", "Example Blog");

    Ok(())
}

#[laravel::test]
async fn another_accounts_subscription_is_not_found(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let bobs = format!("/web-api/subscriptions/{}", library.bob_feed.id);

    for path in [bobs.as_str(), "/web-api/subscriptions/999999999"] {
        for change in [
            json!({ "title": "Mine now", "folder": null }),
            json!({ "folder": "Stolen" }),
        ] {
            let changed = app.patch(path).acting_as(&library.alice).json(change).await;
            assert_json_error(&changed, 404, &format!("PATCH {path}"));
        }

        let removed = app.delete(path).acting_as(&library.alice).await;
        assert_json_error(&removed, 404, &format!("DELETE {path}"));
    }
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.bob.id, "feed_id": library.bob_feed.id, "title": null }),
    )
    .await;
    app.assert_database_missing("folders", json!({ "name": "Stolen" }))
        .await;

    Ok(())
}

#[laravel::test]
async fn unsubscribing_removes_only_this_accounts_subscription(app: Application) -> laravel::Result<()> {
    let library = library().await;
    create!(Subscription {
        user: &library.bob,
        feed: &library.blog
    })
    .await?;
    let path = format!("/web-api/subscriptions/{}", library.blog.id);

    app.delete(&path).acting_as(&library.alice).await.assert_no_content();

    app.assert_database_missing(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": library.blog.id }),
    )
    .await;
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.bob.id, "feed_id": library.blog.id }),
    )
    .await;
    let again = app.delete(&path).acting_as(&library.alice).await;
    assert_json_error(&again, 404, "unsubscribing twice");

    Ok(())
}

#[laravel::test]
async fn folders_list_every_folder_with_its_unread_count(app: Application) {
    let library = library().await;

    app.get("/web-api/folders")
        .acting_as(&library.alice)
        .await
        .assert_ok()
        .assert_exact_json(json!({
            "folders": [{ "name": "Empty", "unread": 0 }, { "name": "Tech", "unread": 4 }]
        }));

    app.get("/web-api/folders")
        .acting_as(&library.bob)
        .await
        .assert_exact_json(json!({ "folders": [] }));
}

#[laravel::test]
async fn a_folder_is_renamed_by_name_even_with_a_slash_or_space(app: Application) -> laravel::Result<()> {
    let library = library().await;

    app.patch("/web-api/folders/Tech")
        .acting_as(&library.alice)
        .json(json!({ "name": "Tech / Science" }))
        .await
        .assert_no_content();
    app.assert_database_has(
        "folders",
        json!({ "user_id": library.alice.id, "name": "Tech / Science" }),
    )
    .await;

    app.patch("/web-api/folders/Tech%20%2F%20Science")
        .acting_as(&library.alice)
        .json(json!({ "name": "Science" }))
        .await
        .assert_no_content();

    app.get("/web-api/subscriptions")
        .acting_as(&library.alice)
        .await
        .assert_json_path("subscriptions.0.folder", "Science");

    Ok(())
}

#[laravel::test]
async fn renaming_onto_another_folder_is_invalid_and_a_missing_folder_is_not_found(app: Application) {
    let library = library().await;
    create!(Folder {
        user: &library.bob,
        name: "Bob's"
    })
    .await
    .unwrap();

    app.patch("/web-api/folders/Tech")
        .acting_as(&library.alice)
        .json(json!({ "name": "Empty" }))
        .await
        .assert_invalid(&["name"]);

    for path in [
        "/web-api/folders/Bob's",
        "/web-api/folders/Nope",
        "/web-api/folders/a%00b",
    ] {
        let renamed = app
            .patch(path)
            .acting_as(&library.alice)
            .json(json!({ "name": "Mine" }))
            .await;
        assert_json_error(&renamed, 404, &format!("PATCH {path}"));

        let deleted = app.delete(path).acting_as(&library.alice).await;
        assert_json_error(&deleted, 404, &format!("DELETE {path}"));
    }

    app.assert_database_has("folders", json!({ "user_id": library.alice.id, "name": "Tech" }))
        .await;
    app.assert_database_has("folders", json!({ "user_id": library.bob.id, "name": "Bob's" }))
        .await;
}

#[laravel::test]
async fn deleting_a_folder_unfiles_its_subscriptions(app: Application) {
    let library = library().await;

    app.delete("/web-api/folders/Tech")
        .acting_as(&library.alice)
        .await
        .assert_no_content();

    app.assert_database_missing("folders", json!({ "user_id": library.alice.id, "name": "Tech" }))
        .await;
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": library.blog.id, "folder_id": null }),
    )
    .await;
}
