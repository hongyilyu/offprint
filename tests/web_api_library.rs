//! The browser's subscriptions and folders: listing, renaming, refiling and removing them, for the signed-in
//! account only. Subscribing is in web_api_subscribing.rs, and where each feed's polling stands and "Fetch
//! now" are in web_api_feed_refreshes.rs.

mod support;

use app::models::{Folder, Subscription};
use laravel::model::create;
use laravel::testing::prelude::*;
use support::{assert_json_error, library};

/// Every endpoint behind the browser's sign-in but the session's, with a body for the ones that write.
/// `{feed}` stands for a feed's id.
const ENDPOINTS: [(&str, &str, Option<&str>); 11] = [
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
    ("GET", "/web-api/entries", None),
    ("PATCH", "/web-api/entries/1/state", Some(r#"{"starred":true}"#)),
    (
        "POST",
        "/web-api/stream-reads",
        Some(r#"{"all":true,"cutoff":"2030-01-01T00:00:00Z"}"#),
    ),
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

/// The browser is refused what no folder or subscription can hold. The rule is one parse type for both
/// APIs (tests/subscriptions.rs), and the Reader API's refusals are in reader_api_subscription_edits.rs.
#[laravel::test]
async fn the_browser_is_refused_names_and_titles_no_folder_or_subscription_can_hold(
    app: Application,
) -> laravel::Result<()> {
    let library = library().await;
    let subscription = format!("/web-api/subscriptions/{}", library.blog.id);
    let browser_patch =
        async |path: &str, body: serde_json::Value| app.patch(path).acting_as(&library.alice).json(body).await;
    let too_long = "é".repeat(256);

    for text in [too_long.as_str(), "Te\u{0}ch"] {
        browser_patch(&subscription, json!({ "folder": text }))
            .await
            .assert_invalid(&["folder"]);
        browser_patch("/web-api/folders/Tech", json!({ "name": text }))
            .await
            .assert_invalid(&["name"]);
        browser_patch(&subscription, json!({ "title": text }))
            .await
            .assert_invalid(&["title"]);
    }
    for dots in [".", "..", "", "   "] {
        browser_patch("/web-api/folders/Tech", json!({ "name": dots }))
            .await
            .assert_invalid(&["name"]);
    }
    for dots in [".", ".."] {
        browser_patch(&subscription, json!({ "folder": dots }))
            .await
            .assert_invalid(&["folder"]);
        app.post("/web-api/subscriptions")
            .acting_as(&library.alice)
            .json(json!({ "url": "https://example.org/other.xml", "folder": dots }))
            .await
            .assert_invalid(&["folder"]);
    }
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": library.blog.id, "title": null }),
    )
    .await;
    app.assert_database_count("folders", 2).await;

    Ok(())
}

/// The browser trims a folder name and allows the longest folder name and title, as the Reader API does.
#[laravel::test]
async fn the_browser_trims_folder_names_and_allows_the_longest_name_and_title(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let subscription = format!("/web-api/subscriptions/{}", library.blog.id);
    let browser_patch =
        async |path: &str, body: serde_json::Value| app.patch(path).acting_as(&library.alice).json(body).await;
    let longest = "é".repeat(255);

    browser_patch(&subscription, json!({ "folder": null }))
        .await
        .assert_no_content();
    browser_patch(&subscription, json!({ "folder": " Tech " }))
        .await
        .assert_no_content();
    app.get("/web-api/subscriptions")
        .acting_as(&library.alice)
        .await
        .assert_json_path("subscriptions.0.folder", "Tech");
    app.assert_database_count("folders", 2).await;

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
