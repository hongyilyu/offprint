//! The reader's library, on every page beside the account's articles: its feeds with their folders, unread
//! counts and where their polling stands, and every folder it has, for the signed-in account only.

mod support;

use app::models::{FailureKind, Feed, Subscription};
use laravel::model::create;
use laravel::testing::prelude::*;
use support::library;

#[laravel::test]
async fn the_library_lists_the_accounts_own_feeds_with_folders_and_unread_counts(app: Application) {
    let library = library().await;

    app.get("/app")
        .acting_as(&library.alice)
        .await
        .assert_inertia()
        .equals(
            "library.subscriptions",
            json!([{
                "feed_id": library.blog.id,
                "title": "Example Blog",
                "url": "https://example.org/feed.xml",
                "folder": "Tech",
                "unread": 4,
                "status": { "state": "waiting" },
            }]),
        )
        .equals(
            "library.folders",
            json!([{ "name": "Empty", "unread": 0 }, { "name": "Tech", "unread": 4 }]),
        );

    app.get("/app")
        .acting_as(&library.bob)
        .await
        .assert_inertia()
        .has_count("library.subscriptions", 1)
        .equals("library.subscriptions.0.feed_id", library.bob_feed.id)
        .equals("library.subscriptions.0.unread", 3)
        .equals("library.subscriptions.0.folder", json!(null))
        .equals("library.folders", json!([]));
}

#[laravel::test]
async fn a_failing_feed_says_why_since_when_and_when_it_is_tried_again(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let library = library().await;
    let since = laravel::now().timestamp() - 2.hours();
    let retry_at = laravel::now().timestamp() + 30.minutes();
    let broken = create!(Feed::factory() {
        failure_kind: Some(FailureKind::Status(404)),
        failing_since: Some(since),
        next_fetch_at: retry_at,
    })
    .await?;
    create!(Subscription {
        user: &library.alice,
        feed: &broken
    })
    .await?;

    app.get("/app")
        .acting_as(&library.alice)
        .await
        .assert_inertia()
        .first("library.subscriptions", |feed| {
            feed.equals("feed_id", broken.id)
                .equals(
                    "status",
                    json!({ "state": "failing", "error": "the server answered 404", "since": since, "retry_at": retry_at }),
                )
                .etc()
        });

    Ok(())
}
