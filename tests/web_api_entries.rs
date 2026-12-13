//! The browser's streams, articles and read and starred state, which must agree with what the account's
//! native clients see through the Reader API.

mod support;

use app::models::{Entry, User};
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::Value;
use support::{READ, ReaderRequest, STARRED, assert_json_error, entries, item_refs, library, long_id, sign_in};

#[derive(Debug, PartialEq, Eq, db::FromRow)]
struct State {
    is_read: bool,
    is_starred: bool,
}

async fn state(user: &User, entry: &Entry) -> Option<State> {
    db::query!("SELECT is_read, is_starred FROM entry_states WHERE user_id = {user.id} AND entry_id = {entry.id}")
        .select_one_as()
        .await
        .unwrap()
}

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
async fn a_guest_gets_a_json_401_and_a_forged_write_a_json_403(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let entry = library.items[0].id;
    let state_path = format!("/web-api/entries/{entry}/state");

    for (method, path, body) in [
        ("GET", "/web-api/entries", ""),
        ("PATCH", state_path.as_str(), r#"{"starred":true}"#),
        ("POST", "/web-api/stream-reads", r#"{"cutoff":"2030-01-01T00:00:00Z"}"#),
    ] {
        let guest = app
            .request(method.parse().unwrap(), path)
            .header("content-type", "application/json")
            .body(body)
            .await;
        assert_json_error(&guest, 401, &format!("guest {method} {path}"));

        if method != "GET" {
            let forged = app
                .request(method.parse().unwrap(), path)
                .acting_as(&library.alice)
                .header("sec-fetch-site", "cross-site")
                .header("content-type", "application/json")
                .body(body)
                .await;
            assert_json_error(&forged, 403, &format!("cross-site {method} {path}"));
        }
    }
    assert_eq!(state(&library.alice, &library.items[0]).await, None);

    Ok(())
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
                "feed_id": library.blog.id,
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
    for refused in ["folder=", "folder=%20%20", "folder=..", "folder=a%00b"] {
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

/// The management UI has no reading view, so the browser API serves no entry by id and no body.
#[laravel::test]
async fn no_route_serves_one_entry_or_its_body(app: Application) {
    let library = library().await;
    let path = format!("/web-api/entries/{}", library.items[0].id);

    let response = app.get(&path).acting_as(&library.alice).await;

    assert_json_error(&response, 404, &path);
}

#[laravel::test]
async fn an_entry_is_marked_read_and_starred_and_answers_as_it_is_now(app: Application) {
    let library = library().await;
    let entry = &library.items[0];
    let path = format!("/web-api/entries/{}/state", entry.id);

    app.patch(&path)
        .acting_as(&library.alice)
        .json(json!({ "read": true }))
        .await
        .assert_ok()
        .assert_json(json!({ "id": entry.id, "is_read": true, "is_starred": false }))
        .assert_json_missing_path("content_html");
    app.patch(&path)
        .acting_as(&library.alice)
        .json(json!({ "starred": true }))
        .await
        .assert_json(json!({ "is_read": true, "is_starred": true }));
    app.patch(&path)
        .acting_as(&library.alice)
        .json(json!({ "read": false, "starred": false }))
        .await
        .assert_json(json!({ "is_read": false, "is_starred": false }));

    assert_eq!(
        state(&library.alice, entry).await,
        Some(State {
            is_read: false,
            is_starred: false
        })
    );
}

#[laravel::test]
async fn another_accounts_entry_is_not_found_and_keeps_its_state(app: Application) {
    let library = library().await;
    let bobs = &library.bob_items[0];

    let response = app
        .patch(format!("/web-api/entries/{}/state", bobs.id))
        .acting_as(&library.alice)
        .json(json!({ "read": true, "starred": true }))
        .await;

    assert_json_error(&response, 404, "alice changing bob's entry");
    assert_eq!(state(&library.alice, bobs).await, None);
    assert_eq!(state(&library.bob, bobs).await, None);
}

#[laravel::test]
async fn marking_a_stream_read_stops_at_the_pages_cutoff(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let as_of = app
        .get(format!("/web-api/entries?feed={}", library.blog.id))
        .acting_as(&library.alice)
        .await
        .json()["as_of"]
        .clone();
    app.travel(1.hours());
    let later = entries(&library.blog, 1).await;

    app.post("/web-api/stream-reads")
        .acting_as(&library.alice)
        .json(json!({ "feed": library.blog.id, "cutoff": as_of }))
        .await
        .assert_no_content();

    for item in &library.items {
        assert_eq!(state(&library.alice, item).await.map(|state| state.is_read), Some(true));
    }
    assert_eq!(state(&library.alice, &later[0]).await, None);
    assert!(state(&library.alice, &library.items[4]).await.unwrap().is_starred);
    app.get("/web-api/subscriptions")
        .acting_as(&library.alice)
        .await
        .assert_json_path("subscriptions.0.unread", 1);

    Ok(())
}

#[laravel::test]
async fn marking_another_feed_or_the_starred_page_read_touches_only_those_entries(
    app: Application,
) -> laravel::Result<()> {
    let library = library().await;
    let cutoff = "2100-01-01T00:00:00Z";

    app.post("/web-api/stream-reads")
        .acting_as(&library.alice)
        .json(json!({ "feed": library.bob_feed.id, "cutoff": cutoff }))
        .await
        .assert_no_content();
    assert_eq!(state(&library.alice, &library.bob_items[0]).await, None);
    assert_eq!(state(&library.bob, &library.bob_items[0]).await, None);

    app.post("/web-api/stream-reads")
        .acting_as(&library.alice)
        .json(json!({ "starred": true, "cutoff": cutoff }))
        .await
        .assert_no_content();
    assert!(state(&library.alice, &library.items[4]).await.unwrap().is_read);
    assert_eq!(state(&library.alice, &library.items[0]).await, None);

    app.post("/web-api/stream-reads")
        .acting_as(&library.alice)
        .json(json!({ "feed": library.blog.id }))
        .await
        .assert_invalid(&["cutoff"]);

    Ok(())
}

/// Marking every entry read can't be undone, so a write names one stream, `all` included, and one that
/// names none or more than one, or a blank folder, is refused.
#[laravel::test]
async fn marking_read_names_its_stream_or_is_refused(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let cutoff = "2100-01-01T00:00:00Z";

    for (body, field) in [
        (json!({ "cutoff": cutoff }), "all"),
        (json!({ "feed": null, "cutoff": cutoff }), "all"),
        (json!({ "all": false, "cutoff": cutoff }), "all"),
        (json!({ "folder": "  ", "cutoff": cutoff }), "folder"),
        (json!({ "all": true, "feed": library.blog.id, "cutoff": cutoff }), "all"),
        (
            json!({ "feed": library.blog.id, "starred": true, "cutoff": cutoff }),
            "all",
        ),
        (json!({ "folder": "Tech", "all": true, "cutoff": cutoff }), "all"),
    ] {
        app.post("/web-api/stream-reads")
            .acting_as(&library.alice)
            .json(&body)
            .await
            .assert_invalid(&[field]);
    }
    assert_eq!(state(&library.alice, &library.items[0]).await, None);

    app.post("/web-api/stream-reads")
        .acting_as(&library.alice)
        .json(json!({ "all": true, "cutoff": cutoff }))
        .await
        .assert_no_content();
    assert_eq!(
        state(&library.alice, &library.items[0])
            .await
            .map(|state| state.is_read),
        Some(true)
    );

    Ok(())
}

#[laravel::test]
async fn a_star_in_the_browser_reaches_the_native_client_and_back(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let auth = sign_in(&app, &library.alice).await;
    let entry = &library.items[0];
    let starred_ids = async || {
        item_refs(
            &app.get(format!("/reader/api/0/stream/items/ids?s={STARRED}&n=100"))
                .reader(&auth)
                .await,
        )
    };

    app.patch(format!("/web-api/entries/{}/state", entry.id))
        .acting_as(&library.alice)
        .json(json!({ "starred": true, "read": true }))
        .await
        .assert_ok();
    assert!(starred_ids().await.contains(&entry.id.to_string()));
    let unread = item_refs(
        &app.get(format!(
            "/reader/api/0/stream/items/ids?s=feed/{}&xt={READ}&n=100",
            library.blog.id
        ))
        .reader(&auth)
        .await,
    );
    assert!(!unread.contains(&entry.id.to_string()));

    let other = &library.items[1];
    app.post("/reader/api/0/edit-tag")
        .reader(&auth)
        .form_body(format!("i={}&r={STARRED}", long_id(library.items[4].id)))
        .await
        .assert_ok();
    app.post("/reader/api/0/edit-tag")
        .reader(&auth)
        .form_body(format!("i={}&a={STARRED}", long_id(other.id)))
        .await
        .assert_ok();

    let starred = app
        .get("/web-api/entries?starred=true")
        .acting_as(&library.alice)
        .await
        .json();
    assert_eq!(ids(&starred), vec![other.id, entry.id]);

    Ok(())
}
