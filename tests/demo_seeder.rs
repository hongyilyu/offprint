use app::models::{Feed, Subscription};
use app::seeders;
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_demo_seeds_two_accounts_sharing_one_feed(app: Application) {
    app.seed(seeders::demo).await;

    app.assert_database_count("users", 2).await;
    app.assert_database_count("feeds", 2).await;
    app.assert_database_count("subscriptions", 3).await;
    app.assert_database_count("folders", 3).await;
    app.assert_database_count("entries", 9).await;
    app.assert_database_count("app_passwords", 0).await;

    let shared = Feed::first_where(Feed::url.eq("https://offprint.example/shared.xml?format=rss"))
        .await
        .unwrap()
        .unwrap();
    let subscribers = Subscription::query()
        .filter(Subscription::feed_id.eq(shared.id))
        .pluck(Subscription::user_id)
        .await
        .unwrap();
    assert_eq!(subscribers.len(), 2);
}

#[laravel::test]
async fn the_default_seed_creates_no_demo_accounts(app: Application) {
    app.command("db:seed").await.assert_failed();

    app.assert_database_empty("users").await;
}
