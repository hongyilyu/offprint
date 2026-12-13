use app::models::{Feed, Folder, Subscription, User};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn a_subscription_cannot_be_filed_in_another_accounts_folder(app: Application) -> laravel::Result<()> {
    let alice = User::factory().create().await?;
    let bob = User::factory().create().await?;
    let bobs_folder = create!(Folder {
        user: &bob,
        name: "Secret"
    })
    .await?;
    let feed = Feed::factory().create().await?;

    let filed = create!(Subscription {
        user: &alice,
        feed: &feed,
        folder: &bobs_folder
    })
    .await;

    assert!(filed.is_err_and(|error| db::is_foreign_key_violation(&error)));
    app.assert_database_empty("subscriptions").await;

    Ok(())
}

#[laravel::test]
async fn deleting_a_folder_keeps_its_subscriptions_unfiled(app: Application) -> laravel::Result<()> {
    let alice = User::factory().create().await?;
    let tech = create!(Folder {
        user: &alice,
        name: "Tech"
    })
    .await?;
    let feed = Feed::factory().create().await?;
    let subscription = create!(Subscription {
        user: &alice,
        feed: &feed,
        folder: &tech
    })
    .await?;

    tech.delete().await?;

    let kept = Subscription::find(subscription.id).await?.unwrap();
    assert_eq!((kept.user_id, kept.folder_id), (alice.id, None));
    app.assert_database_count("subscriptions", 1).await;

    Ok(())
}
