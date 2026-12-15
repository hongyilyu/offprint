//! The reader's changes to its library: renaming, refiling and unsubscribing from feeds, and renaming and
//! removing folders, for the signed-in account only. Subscribing is in web_subscribing.rs and "Fetch now" in
//! web_fetch_now.rs.

mod support;

use app::models::{Folder, Subscription};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::testing::{TestRequest, TestResponse};
use serde_json::Value;
use support::{Library, inertia_form, library};

/// A change from the feed settings on the blog's page, showing unread articles.
fn feed_settings(app: &Application, library: &Library, feed_id: i64, change: Value) -> TestRequest {
    inertia_form(
        app.patch(format!("/app/subscriptions/{feed_id}"))
            .acting_as(&library.alice),
        change,
    )
    .from(&format!("/app/feeds/{}?show=unread", library.blog.id))
}

fn unsubscribe(app: &Application, library: &Library, feed_id: i64) -> TestRequest {
    inertia_form(
        app.delete(format!("/app/subscriptions/{feed_id}"))
            .acting_as(&library.alice),
        json!({}),
    )
    .from(&format!("/app/feeds/{feed_id}"))
}

/// A change from the folder settings on the folder's page, `path` naming the folder as its address does.
fn rename_folder(app: &Application, library: &Library, path: &str, name: &str) -> TestRequest {
    inertia_form(
        app.patch(format!("/app/folders/{path}")).acting_as(&library.alice),
        json!({ "name": name }),
    )
    .from(&format!("/app/folders/{path}"))
}

fn remove_folder(app: &Application, library: &Library, path: &str) -> TestRequest {
    inertia_form(
        app.delete(format!("/app/folders/{path}")).acting_as(&library.alice),
        json!({}),
    )
    .from(&format!("/app/folders/{path}"))
}

fn assert_refused(response: &TestResponse, field: &str, message: &str) {
    response
        .assert_redirect_back_with_errors(&[field])
        .assert_invalid_messages(&[(field, message)]);
}

async fn alices_subscription(library: &Library) -> Subscription {
    Subscription::first_where(Subscription::user_id.eq(library.alice.id) & Subscription::feed_id.eq(library.blog.id))
        .await
        .unwrap()
        .unwrap()
}

/// The rule is one parse type for both APIs (tests/subscriptions.rs), and the Reader API's refusals are in
/// reader_api_subscription_edits.rs.
#[laravel::test]
async fn names_and_titles_no_folder_or_subscription_can_hold_are_refused(app: Application) {
    let library = library().await;
    let blog = library.blog.id;

    let refused = feed_settings(&app, &library, blog, json!({ "folder": "é".repeat(256) })).await;
    assert_refused(&refused, "folder", "A folder name can't be empty");
    let refused = feed_settings(&app, &library, blog, json!({ "title": "Te\u{0}ch" })).await;
    assert_refused(&refused, "title", "A title can't be empty, and can have at most");
    let refused = rename_folder(&app, &library, "Tech", "..").await;
    assert_refused(&refused, "name", "A folder name can't be empty");

    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": blog, "title": null }),
    )
    .await;
    app.assert_database_count("folders", 2).await;
}

#[laravel::test]
async fn a_feed_is_renamed_refiled_and_unfiled_on_the_page_it_was_changed_on(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let blog = library.blog.id;
    let tech_id = alices_subscription(&library).await.folder_id;

    feed_settings(&app, &library, blog, json!({ "title": "My Blog" }))
        .await
        .assert_status(StatusCode::SEE_OTHER)
        .assert_redirect_back_without_errors();
    assert_eq!(alices_subscription(&library).await.title.as_deref(), Some("My Blog"));

    feed_settings(&app, &library, blog, json!({ "folder": "Reading" }))
        .await
        .assert_redirect_back_without_errors();
    let refiled = alices_subscription(&library).await;
    let reading = Folder::first_where(Folder::user_id.eq(library.alice.id) & Folder::name.eq("Reading"))
        .await?
        .unwrap();
    assert_eq!(refiled.folder_id, Some(reading.id));
    assert_ne!(refiled.folder_id, tech_id);
    assert_eq!(refiled.title.as_deref(), Some("My Blog"));

    feed_settings(&app, &library, blog, json!({ "folder": null }))
        .await
        .assert_redirect_back_without_errors();
    assert_eq!(alices_subscription(&library).await.folder_id, None);

    feed_settings(&app, &library, blog, json!({ "title": null }))
        .await
        .assert_redirect_back_without_errors();
    assert_eq!(
        alices_subscription(&library).await.title,
        None,
        "back to the publisher's title"
    );

    Ok(())
}

#[laravel::test]
async fn another_accounts_feed_is_not_found_and_stays(app: Application) {
    let library = library().await;

    for feed_id in [library.bob_feed.id, 999_999_999] {
        for change in [
            json!({ "title": "Mine now", "folder": null }),
            json!({ "folder": "Stolen" }),
        ] {
            feed_settings(&app, &library, feed_id, change).await.assert_not_found();
        }
        unsubscribe(&app, &library, feed_id).await.assert_not_found();
    }

    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.bob.id, "feed_id": library.bob_feed.id, "title": null }),
    )
    .await;
    app.assert_database_missing("folders", json!({ "name": "Stolen" }))
        .await;
}

#[laravel::test]
async fn unsubscribing_removes_only_this_accounts_subscription_and_opens_every_article(
    app: Application,
) -> laravel::Result<()> {
    let library = library().await;
    create!(Subscription {
        user: &library.bob,
        feed: &library.blog
    })
    .await?;

    unsubscribe(&app, &library, library.blog.id)
        .await
        .assert_status(StatusCode::SEE_OTHER)
        .assert_redirect_to("/app");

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
    unsubscribe(&app, &library, library.blog.id).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_renamed_folder_opens_at_its_new_address_even_with_a_slash_or_space(app: Application) -> laravel::Result<()> {
    let library = library().await;

    rename_folder(&app, &library, "Tech", "Tech / Science")
        .await
        .assert_status(StatusCode::SEE_OTHER)
        .assert_redirect_to("/app/folders/Tech%20%2F%20Science");
    app.assert_database_has(
        "folders",
        json!({ "user_id": library.alice.id, "name": "Tech / Science" }),
    )
    .await;

    rename_folder(&app, &library, "Tech%20%2F%20Science", "Science-Fiction")
        .await
        .assert_redirect_to("/app/folders/Science-Fiction");
    let folder = Folder::find(alices_subscription(&library).await.folder_id.unwrap())
        .await?
        .unwrap();
    assert_eq!(folder.name, "Science-Fiction");

    Ok(())
}

#[laravel::test]
async fn renaming_onto_another_folder_is_refused_and_another_accounts_folder_is_not_found(app: Application) {
    let library = library().await;
    create!(Folder {
        user: &library.bob,
        name: "Bob's"
    })
    .await
    .unwrap();

    let refused = rename_folder(&app, &library, "Tech", "Empty").await;
    assert_refused(&refused, "name", "You already have a folder with this name.");

    for path in ["Bob's", "Nope", "a%00b"] {
        rename_folder(&app, &library, path, "Mine").await.assert_not_found();
        remove_folder(&app, &library, path).await.assert_not_found();
    }

    app.assert_database_has("folders", json!({ "user_id": library.alice.id, "name": "Tech" }))
        .await;
    app.assert_database_has("folders", json!({ "user_id": library.bob.id, "name": "Bob's" }))
        .await;
    app.assert_database_missing("folders", json!({ "name": "Mine" })).await;
}

#[laravel::test]
async fn removing_a_folder_unfiles_its_feeds_and_opens_every_article(app: Application) {
    let library = library().await;

    remove_folder(&app, &library, "Tech")
        .await
        .assert_status(StatusCode::SEE_OTHER)
        .assert_redirect_to("/app");

    app.assert_database_missing("folders", json!({ "user_id": library.alice.id, "name": "Tech" }))
        .await;
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": library.blog.id, "folder_id": null }),
    )
    .await;
}
