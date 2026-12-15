//! The reader's stream pages: which articles each lists, a page at a time, for the signed-in account only, and
//! in agreement with what the account's native clients see through the Reader API.

mod support;

use app::models::{Entry, Feed, Folder, Subscription, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Map, Value};
use support::{ReaderRequest, STARRED, entries, library, long_id, sign_in};

fn newest_first<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Vec<i64> {
    let mut ids: Vec<i64> = entries.into_iter().map(|entry| entry.id).collect();
    ids.reverse();
    ids
}

fn article_ids(props: &Map<String, Value>) -> Vec<i64> {
    props["articles"]["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|article| article["id"].as_i64().unwrap())
        .collect()
}

async fn listed(app: &Application, user: &User, path: &str) -> Vec<i64> {
    let page = app.get(path).acting_as(user).await;
    assert_eq!(page.status(), StatusCode::OK, "GET {path}");

    article_ids(&page.assert_inertia().page().props)
}

#[laravel::test]
async fn all_articles_lists_the_accounts_articles_newest_first_without_bodies(app: Application) {
    let library = library().await;

    let response = app.get("/app").acting_as(&library.alice).await;
    response.assert_head().title("All articles · offprint");
    let page = response.assert_inertia();

    page.component("stream")
        .equals("stream", json!({ "kind": "all" }))
        .equals("show", "all")
        .satisfies("as_of", |at: String| at.ends_with('Z'))
        .first("articles.data", |article| {
            article
                .equals("id", library.items[4].id)
                .equals("feed_title", "Example Blog")
                .equals("title", "Item 5")
                .equals("url", "https://example.org/posts/5")
                .equals("is_read", false)
                .equals("is_starred", true)
                .has("published_at")
                .has("first_seen_at")
        });
    assert_eq!(article_ids(&page.page().props), newest_first(&library.items));
    assert_eq!(page.page().metadata.scroll_props["articles"].metadata.next_page, None);
}

#[laravel::test]
async fn each_stream_lists_its_own_articles_or_only_the_unread_ones(app: Application) {
    let library = library().await;
    create!(Folder {
        user: &library.bob,
        name: "Tech"
    })
    .await
    .unwrap();
    let alice = &library.alice;
    let news = Feed::factory().create().await.unwrap();
    create!(Subscription {
        user: alice,
        feed: &news
    })
    .await
    .unwrap();
    let news_items = entries(&news, 2).await;
    let blog = newest_first(&library.items);
    let everything = newest_first(library.items.iter().chain(&news_items));
    let unread = |ids: &[i64]| -> Vec<i64> { ids.iter().copied().filter(|id| *id != library.items[2].id).collect() };
    let starred = vec![library.items[4].id];
    let feed = format!("/app/feeds/{}", library.blog.id);

    assert_eq!(listed(&app, alice, "/app").await, everything);
    assert_eq!(listed(&app, alice, &feed).await, blog);
    assert_eq!(listed(&app, alice, "/app/folders/Tech").await, blog);
    assert_eq!(listed(&app, alice, "/app/starred").await, starred);
    assert_eq!(listed(&app, alice, "/app?show=unread").await, unread(&everything));
    assert_eq!(listed(&app, alice, &format!("{feed}?show=unread")).await, unread(&blog));
    assert_eq!(
        listed(&app, alice, "/app/folders/Tech?show=unread").await,
        unread(&blog)
    );
    assert_eq!(listed(&app, alice, "/app/starred?show=unread").await, starred);
    assert_eq!(listed(&app, alice, "/app/folders/Empty").await, Vec::<i64>::new());
    assert_eq!(listed(&app, &library.bob, "/app/folders/Tech").await, Vec::<i64>::new());

    let page = app.get(format!("{feed}?show=unread")).acting_as(alice).await;
    page.assert_head().title("Example Blog · offprint");
    page.assert_inertia()
        .equals("stream", json!({ "kind": "feed", "feed_id": library.blog.id }))
        .equals("show", "unread");
    let page = app.get("/app/folders/Tech").acting_as(alice).await;
    page.assert_head().title("Tech · offprint");
    page.assert_inertia()
        .equals("stream", json!({ "kind": "folder", "name": "Tech" }));
    let page = app.get("/app/starred").acting_as(alice).await;
    page.assert_head().title("Starred · offprint");
    page.assert_inertia().equals("stream", json!({ "kind": "starred" }));
}

#[laravel::test]
async fn another_accounts_feed_or_folder_is_not_found(app: Application) {
    let library = library().await;
    create!(Folder {
        user: &library.bob,
        name: "Bob's"
    })
    .await
    .unwrap();

    for path in [
        format!("/app/feeds/{}", library.bob_feed.id),
        "/app/feeds/999999999".to_owned(),
        "/app/feeds/nope".to_owned(),
        "/app/folders/Bob's".to_owned(),
        "/app/folders/Nope".to_owned(),
    ] {
        let missing = app.get(&path).acting_as(&library.alice).await;

        assert_eq!(missing.status(), StatusCode::NOT_FOUND, "GET {path}");
        missing.assert_inertia().component("error").equals("error.status", 404);
    }
}

#[laravel::test]
async fn older_articles_follow_the_first_page_without_a_gap_or_a_repeat(app: Application) {
    let library = library().await;
    let more = entries(&library.blog, 55).await;
    let all = newest_first(library.items.iter().chain(&more));
    let path = format!("/app/feeds/{}", library.blog.id);

    let first = app.get(&path).acting_as(&library.alice).await.assert_inertia();
    let first_ids = article_ids(&first.page().props);
    let scroll = &first.page().metadata.scroll_props["articles"].metadata;
    let next = scroll.next_page.as_ref().and_then(Value::as_str).unwrap();
    assert_eq!(first_ids.len(), 50);

    let second = app
        .get(format!("{path}?{}={next}", scroll.page_name))
        .acting_as(&library.alice)
        .header("x-inertia", "true")
        .header("x-inertia-version", &first.page().version)
        .header("x-inertia-partial-component", "stream")
        .header("x-inertia-partial-data", "articles")
        .header("x-inertia-infinite-scroll-merge-intent", "append")
        .await
        .assert_inertia();

    second.missing("as_of").missing("library").missing("stream");
    assert_eq!(second.page().metadata.merge_props, ["articles.data"]);
    assert_eq!(second.page().metadata.match_props_on, ["articles.data.id"]);
    assert_eq!(second.page().metadata.scroll_props["articles"].metadata.next_page, None);
    assert_eq!([first_ids, article_ids(&second.page().props)].concat(), all);
}

#[laravel::test]
async fn a_reload_sends_the_library_or_the_articles_alone(app: Application) {
    let library = library().await;

    let page = app.get("/app").acting_as(&library.alice).await.assert_inertia();
    page.has("library.subscriptions").has("library.folders");

    page.reload_only(&["articles"]).await.missing("library");
    page.reload_only(&["library"])
        .await
        .missing("articles")
        .has_count("library.subscriptions", 1);
    app.get("/app/login").await.assert_inertia().missing("library");
}

#[laravel::test]
async fn a_star_from_a_native_client_shows_on_the_starred_page(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let auth = sign_in(&app, &library.alice).await;
    let other = &library.items[1];

    for tag in [
        format!("i={}&r={STARRED}", long_id(library.items[4].id)),
        format!("i={}&a={STARRED}", long_id(other.id)),
    ] {
        app.post("/reader/api/0/edit-tag")
            .reader(&auth)
            .form_body(tag)
            .await
            .assert_ok();
    }

    assert_eq!(listed(&app, &library.alice, "/app/starred").await, vec![other.id]);

    Ok(())
}
