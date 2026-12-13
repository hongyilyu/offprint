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
