use app::models::Feed;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn a_feed_url_is_stored_once_including_its_query_string(app: Application) -> laravel::Result<()> {
    create!(Feed::factory() { url: "https://example.org/feed?format=rss" }).await?;
    create!(Feed::factory() { url: "https://example.org/feed?format=atom" }).await?;

    let duplicate = create!(Feed::factory() { url: "https://example.org/feed?format=rss" }).await;

    assert!(duplicate.is_err_and(|error| db::is_unique_violation(&error)));
    app.assert_database_count("feeds", 2).await;

    Ok(())
}

/// A failing feed always says since when, and a healthy one says neither.
#[laravel::test]
async fn a_feed_is_failing_with_a_kind_only_since_a_time(_app: Application) -> laravel::Result<()> {
    let feed = Feed::factory().create().await?;

    // Each in a savepoint of its own, since a refused statement aborts the transaction it runs in...
    let kind_alone = db::transaction(async |_| {
        db::query!("UPDATE feeds SET failure_kind = '\"not_a_feed\"', failing_since = NULL WHERE id = {feed.id}")
            .update()
            .await
    })
    .await;
    let since_alone = db::transaction(async |_| {
        db::query!("UPDATE feeds SET failure_kind = NULL, failing_since = now() WHERE id = {feed.id}")
            .update()
            .await
    })
    .await;

    assert!(kind_alone.is_err_and(|error| db::is_check_violation(&error)));
    assert!(since_alone.is_err_and(|error| db::is_check_violation(&error)));

    Ok(())
}
