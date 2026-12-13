mod support;

use app::models::{Feed, Subscription};
use app::seeders;
use laravel::testing::prelude::*;
use support::ReaderRequest;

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
async fn a_client_signs_in_to_the_demo_with_an_operator_issued_app_password(app: Application) {
    app.seed(seeders::demo).await;

    let issued = app.command("app-password:create alice@example.org newsboat").await;
    issued.assert_successful();
    let secret = issued.output().trim().to_owned();

    let login = app
        .post("/accounts/ClientLogin")
        .form_body(format!("Email=alice%40example.org&Passwd={secret}"))
        .await;
    login.assert_ok();
    let auth = login
        .text()
        .lines()
        .find_map(|line| line.strip_prefix("Auth="))
        .unwrap()
        .to_owned();

    let ids = app
        .get(
            "/reader/api/0/stream/items/ids?n=2&s=user/-/state/com.google/reading-list&xt=user/-/state/com.google/read",
        )
        .reader(&auth)
        .await;
    let refs = support::item_refs(&ids);
    assert_eq!(refs.len(), 2);
    let continuation = ids.json()["continuation"].as_str().unwrap().to_owned();
    assert_eq!(continuation, refs[1]);

    app.get("/reader/api/0/unread-count")
        .reader(&auth)
        .await
        .assert_json_path("max", 8);
}

#[laravel::test]
async fn the_default_seed_creates_no_demo_accounts(app: Application) {
    app.command("db:seed").await.assert_failed();

    app.assert_database_empty("users").await;
}
