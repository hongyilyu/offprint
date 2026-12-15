//! The reader's writes to articles: one article's read and starred marks, and marking a stream read up to
//! the moment its page was read. Each goes back to the page it was made on.

mod support;

use app::actions::subscriptions::{self, FeedUrl};
use app::models::User;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use support::{ReaderRequest, STARRED, State, entries, inertia_form, item_refs, library, sign_in, state};

#[laravel::test]
async fn an_article_is_marked_read_and_starred_on_the_page_it_was_changed_on(app: Application) {
    let library = library().await;
    let entry = &library.items[0];
    let path = format!("/app/entries/{}/state", entry.id);
    let page = format!("/app/feeds/{}?show=unread", library.blog.id);
    let change = async |body: Value| {
        inertia_form(app.patch(&path).acting_as(&library.alice), body)
            .from(&page)
            .await
    };

    change(json!({ "read": true }))
        .await
        .assert_redirect_back_without_errors();
    assert_eq!(
        state(&library.alice, entry).await,
        Some(State {
            is_read: true,
            is_starred: false
        })
    );
    change(json!({ "starred": true }))
        .await
        .assert_redirect_back_without_errors();
    assert_eq!(
        state(&library.alice, entry).await,
        Some(State {
            is_read: true,
            is_starred: true
        })
    );
    change(json!({ "read": false, "starred": false }))
        .await
        .assert_redirect_back_without_errors();
    assert_eq!(
        state(&library.alice, entry).await,
        Some(State {
            is_read: false,
            is_starred: false
        })
    );
}

#[laravel::test]
async fn another_accounts_article_is_not_found_and_keeps_its_state(app: Application) {
    let library = library().await;
    let bobs = &library.bob_items[0];

    for entry_id in [bobs.id, 999_999_999] {
        inertia_form(
            app.patch(format!("/app/entries/{entry_id}/state"))
                .acting_as(&library.alice),
            json!({ "read": true, "starred": true }),
        )
        .from("/app")
        .await
        .assert_not_found();
    }

    assert_eq!(state(&library.alice, bobs).await, None);
    assert_eq!(state(&library.bob, bobs).await, None);
}

#[laravel::test]
async fn a_star_in_the_browser_reaches_the_native_client(app: Application) {
    let library = library().await;
    let auth = sign_in(&app, &library.alice).await;
    let entry = &library.items[0];

    inertia_form(
        app.patch(format!("/app/entries/{}/state", entry.id))
            .acting_as(&library.alice),
        json!({ "starred": true }),
    )
    .from("/app")
    .await
    .assert_redirect_back_without_errors();

    let starred = item_refs(
        &app.get(format!("/reader/api/0/stream/items/ids?s={STARRED}&n=100"))
            .reader(&auth)
            .await,
    );
    assert!(starred.contains(&entry.id.to_string()), "{starred:?}");
}

/// The moment the stream page at `path` was read, which marking it read sends as its cutoff.
async fn as_of(app: &Application, user: &User, path: &str) -> Value {
    app.get(path).acting_as(user).await.assert_inertia().page().props["as_of"].clone()
}

#[laravel::test]
async fn marking_a_stream_read_stops_at_the_pages_cutoff(app: Application) {
    let library = library().await;
    let as_of = as_of(&app, &library.alice, &format!("/app/feeds/{}", library.blog.id)).await;
    app.travel(1.hours());
    let later = entries(&library.blog, 1).await;

    mark_read(
        &app,
        &library.alice,
        json!({ "feed": library.blog.id, "cutoff": as_of }),
    )
    .await
    .assert_redirect_back_without_errors();

    for item in &library.items {
        assert_eq!(state(&library.alice, item).await.map(|state| state.is_read), Some(true));
    }
    assert_eq!(state(&library.alice, &later[0]).await, None);
    assert!(state(&library.alice, &library.items[4]).await.unwrap().is_starred);
}

/// A feed added after the page was read brings entries first seen before it, which no page showed.
#[laravel::test]
async fn marking_all_read_leaves_a_feed_added_after_the_cutoff_unread(app: Application) -> laravel::Result<()> {
    let library = library().await;
    let as_of = as_of(&app, &library.alice, "/app").await;
    app.travel(1.hours());
    subscriptions::subscribe(library.alice.id, &FeedUrl::parse(&library.bob_feed.url).unwrap(), None).await?;

    mark_read(&app, &library.alice, json!({ "all": true, "cutoff": as_of }))
        .await
        .assert_redirect_back_without_errors();

    assert_eq!(
        state(&library.alice, &library.items[0])
            .await
            .map(|state| state.is_read),
        Some(true)
    );
    assert_eq!(state(&library.alice, &library.bob_items[0]).await, None);

    Ok(())
}

#[laravel::test]
async fn marking_another_feed_or_the_starred_page_read_touches_only_those_entries(app: Application) {
    let library = library().await;
    let cutoff = "2100-01-01T00:00:00Z";

    mark_read(
        &app,
        &library.alice,
        json!({ "feed": library.bob_feed.id, "cutoff": cutoff }),
    )
    .await
    .assert_redirect_back_without_errors();
    assert_eq!(state(&library.alice, &library.bob_items[0]).await, None);
    assert_eq!(state(&library.bob, &library.bob_items[0]).await, None);

    mark_read(&app, &library.alice, json!({ "starred": true, "cutoff": cutoff }))
        .await
        .assert_redirect_back_without_errors();
    assert!(state(&library.alice, &library.items[4]).await.unwrap().is_read);
    assert_eq!(state(&library.alice, &library.items[0]).await, None);
}

#[laravel::test]
async fn marking_read_names_one_stream_and_its_cutoff_or_is_refused(app: Application) {
    let library = library().await;
    let cutoff = "2100-01-01T00:00:00Z";

    mark_read(&app, &library.alice, json!({ "feed": library.blog.id }))
        .await
        .assert_redirect_back_with_errors(&["cutoff"]);
    mark_read(&app, &library.alice, json!({ "folder": "..", "cutoff": cutoff }))
        .await
        .assert_redirect_back_with_errors(&["folder"])
        .assert_invalid_messages(&[("folder", "A folder name can't be empty")]);
    for body in [
        json!({ "cutoff": cutoff }),
        json!({ "feed": null, "cutoff": cutoff }),
        json!({ "all": false, "cutoff": cutoff }),
        json!({ "folder": "  ", "cutoff": cutoff }),
        json!({ "all": true, "feed": library.blog.id, "cutoff": cutoff }),
        json!({ "feed": library.blog.id, "starred": true, "cutoff": cutoff }),
        json!({ "folder": "Tech", "all": true, "cutoff": cutoff }),
    ] {
        mark_read(&app, &library.alice, body)
            .await
            .assert_redirect_back_with_errors(&["all"])
            .assert_invalid_messages(&[(
                "all",
                "Name one stream to mark read: a feed, a folder, the starred page, or all.",
            )]);
    }
    assert_eq!(state(&library.alice, &library.items[0]).await, None);

    mark_read(&app, &library.alice, json!({ "folder": "Tech", "cutoff": cutoff }))
        .await
        .assert_redirect_back_without_errors();
    assert_eq!(
        state(&library.alice, &library.items[0])
            .await
            .map(|state| state.is_read),
        Some(true)
    );
}

/// "Mark all read", sent from the Tech folder's page with whichever stream the body names.
async fn mark_read(app: &Application, user: &User, body: Value) -> TestResponse {
    inertia_form(app.post("/app/stream-reads").acting_as(user), body)
        .from("/app/folders/Tech?show=unread")
        .await
}
