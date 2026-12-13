use app::actions::folders::FolderName;
use app::actions::subscriptions::{FeedUrl, SubscriptionTitle};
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

#[test]
fn only_public_web_urls_that_fit_the_feeds_index_may_be_subscribed_to() {
    let longest = format!("https://example.org/{}", "a".repeat(Feed::MAX_URL_BYTES - 20));
    assert_eq!(longest.len(), Feed::MAX_URL_BYTES);

    for (raw, stored) in [
        (
            "  https://example.org/feed.xml?format=rss \n",
            "https://example.org/feed.xml?format=rss",
        ),
        (longest.as_str(), longest.as_str()),
    ] {
        assert_eq!(FeedUrl::parse(raw).unwrap().as_str(), stored, "{raw}");
    }

    let too_long = format!("{longest}a");
    for refused in [
        too_long.as_str(),
        "https://example.org/feed\0.xml",
        "ftp://example.org/feed.xml",
        "file:///etc/passwd",
        "http://127.0.0.1:8000/feed",
        "http://localhost/feed",
        "http://10.0.0.7/feed",
        "https://not-a-feed.invalid/",
        "not a url",
        "",
    ] {
        assert_eq!(FeedUrl::parse(refused), None, "{refused}");
    }
}

#[test]
fn folder_names_are_trimmed_never_empty_or_dot_segments_fit_the_index_and_hold_no_nul() {
    let longest = "é".repeat(Folder::MAX_NAME_CHARS);
    for (raw, stored) in [
        ("News & Politics", "News & Politics"),
        (" padded \t\n", "padded"),
        ("...", "..."),
        (longest.as_str(), longest.as_str()),
    ] {
        assert_eq!(FolderName::parse(raw).unwrap().as_str(), stored, "{raw:?}");
    }

    let too_long = format!("{longest}a");
    for refused in ["", " \n", ".", "..", " .. ", "Bad\0Name", too_long.as_str()] {
        assert_eq!(FolderName::parse(refused), None, "{refused:?}");
    }
}

#[test]
fn subscription_titles_are_trimmed_never_empty_fit_255_characters_and_hold_no_nul() {
    let longest = "é".repeat(Subscription::MAX_TITLE_CHARS);
    for (raw, stored) in [(" My Feed \n", "My Feed"), (longest.as_str(), longest.as_str())] {
        assert_eq!(SubscriptionTitle::parse(raw).unwrap().as_str(), stored, "{raw:?}");
    }

    let too_long = format!("{longest}a");
    for refused in ["", " \n", "Bad\0Title", too_long.as_str()] {
        assert_eq!(SubscriptionTitle::parse(refused), None, "{refused:?}");
    }
}
