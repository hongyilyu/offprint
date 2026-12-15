//! The browser's streams, articles and read and starred state, which must agree with what the account's
//! native clients see through the Reader API.

mod support;

use app::models::Entry;
use laravel::testing::prelude::*;
use serde_json::Value;
use support::{entries, library};

fn ids(page: &Value) -> Vec<i64> {
    page["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].as_i64().unwrap())
        .collect()
}

fn newest_first<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Vec<i64> {
    let mut ids: Vec<i64> = entries.into_iter().map(|entry| entry.id).collect();
    ids.reverse();
    ids
}

#[laravel::test]
async fn the_reading_list_shows_the_accounts_entries_newest_first_without_bodies(app: Application) {
    let library = library().await;

    let page = app.get("/web-api/entries").acting_as(&library.alice).await;

    page.assert_ok()
        .assert_json_path("next", json!(null))
        .assert_json_path_where("as_of", |at: String| at.ends_with('Z'))
        .assert_json_missing_path("entries.0.content_html")
        .assert_json(json!({
            "entries": [{
                "id": library.items[4].id,
                "feed_title": "Example Blog",
                "title": "Item 5",
                "url": "https://example.org/posts/5",
                "is_read": false,
                "is_starred": true,
            }]
        }));
    assert_eq!(ids(&page.json()), newest_first(&library.items));
}

#[laravel::test]
async fn streams_select_a_feed_a_folder_starred_or_unread_entries(app: Application) {
    let library = library().await;
    let blog = newest_first(&library.items);
    let get = async |query: String| {
        let response = app
            .get(format!("/web-api/entries?{query}"))
            .acting_as(&library.alice)
            .await;
        response.assert_ok();
        ids(&response.json())
    };

    assert_eq!(get(format!("feed={}", library.blog.id)).await, blog);
    assert_eq!(get("folder=Tech".to_owned()).await, blog);
    assert_eq!(get("starred=true".to_owned()).await, vec![library.items[4].id]);
    let unread: Vec<i64> = blog.iter().copied().filter(|id| *id != library.items[2].id).collect();
    assert_eq!(get("unread=true".to_owned()).await, unread);
    assert_eq!(
        get("folder=Tech&unread=true&starred=true".to_owned()).await,
        vec![library.items[4].id]
    );

    for nothing in [
        format!("feed={}", library.bob_feed.id),
        "folder=Empty".to_owned(),
        "feed=999999999".to_owned(),
    ] {
        assert_eq!(get(nothing.clone()).await, Vec::<i64>::new(), "{nothing}");
    }
    for refused in ["folder=..", "folder=a%00b"] {
        app.get(format!("/web-api/entries?{refused}"))
            .acting_as(&library.alice)
            .await
            .assert_invalid_messages(&[("folder", "A folder name can't be empty")]);
    }
}

#[laravel::test]
async fn pages_follow_the_cursor_without_skipping_or_repeating(app: Application) {
    let library = library().await;
    let more = entries(&library.blog, 55).await;
    let all = newest_first(library.items.iter().chain(&more));

    let first = app.get("/web-api/entries").acting_as(&library.alice).await.json();
    let next = first["next"].as_i64().unwrap();
    let second = app
        .get(format!("/web-api/entries?after={next}"))
        .acting_as(&library.alice)
        .await
        .json();

    assert_eq!(ids(&first).len(), 50);
    assert_eq!(next, ids(&first)[49]);
    assert_eq!(second["next"], json!(null));
    assert_eq!([ids(&first), ids(&second)].concat(), all);
}
