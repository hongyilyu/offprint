//! The browser's add: subscribing to a feed URL, the first fetch of a feed no account reads yet during the
//! request, refusing a page that isn't a feed, and filing the subscription in the same step.

mod support;

use std::sync::Arc;

use app::actions::feeds::{self, InRequest, POLLER_LOCK, backoff};
use app::actions::subscriptions::{self, FeedUrl};
use app::models::{FailureKind, Feed, Folder, Subscription, User};
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::task;
use laravel::testing::prelude::*;
use support::{library, parser, rss};
use tokio::sync::Notify;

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
    app.travel(backoff(1));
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

/// An add that meets another refresh holding the poller's lock fetches nothing: it answers at once, filed,
/// and leaves the feed due for the tick. It also leaves the account its in-request fetch, so its next new
/// feed in the same minute still gets its first fetch. The test session holds the lock as another process
/// would, in a session lock it can let go of before the test ends.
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
            .json(json!({ "url": url, "folder": "News" }))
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
    assert_filed_and_due(&user, "https://one.example.org/feed.xml").await?;
    add("https://two.example.org/feed.xml")
        .await
        .assert_created()
        .assert_json_path("title", "Fixture");

    http.assert_sent_count(1);

    Ok(())
}

/// An add after the account's in-request fetch for the minute is spent fetches nothing: it answers at once
/// with the feed's URL as its title, filed, and leaves the feed due for the tick.
#[laravel::test]
async fn an_add_over_the_accounts_fetch_for_the_minute_answers_with_the_url_and_leaves_the_feed_due(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let url = "https://two.example.org/feed.xml";
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));
    let add = async |url: &str| {
        app.post("/web-api/subscriptions")
            .acting_as(&user)
            .json(json!({ "url": url, "folder": "News" }))
            .await
    };

    add("https://one.example.org/feed.xml")
        .await
        .assert_created()
        .assert_json_path("title", "Fixture");
    add(url).await.assert_created().assert_json_path("title", url);

    http.assert_sent_count(1);
    assert_filed_and_due(&user, url).await
}

/// An add that fetched nothing still asks for the extra try a failing feed gets. Here the account's fetch
/// for the minute is spent, so the add of a failing feed nobody reads sends nothing, and the next tick
/// tries the feed rather than leaving it to its backoff.
#[laravel::test]
async fn an_over_budget_add_of_a_failing_feed_nobody_reads_asks_for_an_extra_try(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let now = laravel::now().timestamp();
    let user = User::factory().create().await?;
    let url = "https://flaky.example.org/feed.xml";
    let (tried_at, next_try) = (now - 2.minutes(), now + 8.minutes());
    let feed = create!(Feed::factory() {
        url: url,
        failure_count: 1,
        failure_kind: FailureKind::Status(503),
        failing_since: tried_at,
        last_refresh_at: tried_at,
        next_fetch_at: next_try,
    })
    .await?;
    let _parser = parser();
    let http = client::fake().with("*", rss(&[("a", "A")]));
    let add = async |url: &str| {
        app.post("/web-api/subscriptions")
            .acting_as(&user)
            .json(json!({ "url": url }))
            .await
    };

    add("https://one.example.org/feed.xml").await.assert_created();
    add(url).await.assert_created();

    http.assert_sent_count(1);
    let feed = Feed::find(feed.id).await?.unwrap();
    assert_eq!((feed.refresh_requested_at, feed.next_fetch_at), (Some(now), next_try));

    Ok(())
}

/// The account's subscription to `url` is filed in its News folder, and the feed is due for the next tick.
async fn assert_filed_and_due(user: &User, url: &str) -> laravel::Result<()> {
    let feed = Feed::first_where(Feed::url.eq(url)).await?.unwrap();
    assert!(feed.next_fetch_at <= laravel::now().timestamp(), "{url} is due");
    let news = Folder::first_where(Folder::user_id.eq(user.id) & Folder::name.eq("News"))
        .await?
        .unwrap();
    let subscription = Subscription::first_where(Subscription::user_id.eq(user.id) & Subscription::feed_id.eq(feed.id))
        .await?
        .unwrap();
    assert_eq!(subscription.folder_id, Some(news.id), "{url} is filed in News");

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
        task::timeout(5.seconds(), async {
            while feeds::refresh_due_feeds().await?.is_none() {}
            Ok::<_, laravel::Error>(())
        })
        .await
        .expect("the detached first fetch lets go of the poller's lock")?;
        // The next address's add is the account's next in-request fetch, which waits out the minute.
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

/// A new feed whose first fetch fails is still subscribed, in the folder asked for. That fetch was the
/// feed's try, so the subscribe after it asks for no extra one: the tick tries the feed again on its
/// backoff, as any failed feed, and the subscription says when.
#[laravel::test]
async fn a_new_feed_whose_first_fetch_fails_is_filed_and_tried_again_on_its_backoff(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let url = "https://news.example.org/feed.xml";
    let _parser = parser();
    let failing = client::fake().with("news.example.org/*", client::response().status(503));
    let retry_at = laravel::now().timestamp() + backoff(1);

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
        .assert_json_path("subscriptions.0.folder", "News")
        .assert_json_path("subscriptions.0.status.retry_at", retry_at);
    let feed = Feed::first_where(Feed::url.eq(url)).await?.unwrap();
    assert_eq!((feed.failure_count, feed.refresh_requested_at), (1, None));

    feeds::refresh_due_feeds().await?;
    failing.assert_sent_count(1);
    app.travel(backoff(1));
    feeds::refresh_due_feeds().await?;
    failing.assert_sent_count(2);
    assert_eq!(Feed::find(feed.id).await?.unwrap().failure_count, 2);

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

/// A browser add finds or inserts the shared feed once, so each new feed it adds spends one feed id.
#[laravel::test]
async fn two_browser_adds_of_new_feeds_leave_consecutive_feed_ids(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().create().await?;
    let _parser = parser();
    let _http = client::fake().with("*", rss(&[("a", "A")]));

    let mut feed_ids = Vec::new();
    for url in ["https://one.example.org/feed.xml", "https://two.example.org/feed.xml"] {
        let added = app
            .post("/web-api/subscriptions")
            .acting_as(&user)
            .json(json!({ "url": url }))
            .await;
        added.assert_created();
        feed_ids.push(added.json()["feed_id"].as_i64().unwrap());
    }

    assert_eq!(feed_ids[1], feed_ids[0] + 1, "{feed_ids:?}");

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
