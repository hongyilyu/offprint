mod support;

use app::models::{Entry, Feed, Folder, Subscription, User};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use support::{ReaderRequest, sign_in};

#[laravel::test]
async fn user_info_describes_the_signed_in_account(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { name: "Alice", email: "alice@example.org" }).await?;
    let auth = sign_in(&app, &user).await;

    let id = user.id.to_string();
    app.get("/reader/api/0/user-info?output=json")
        .reader(&auth)
        .await
        .assert_ok()
        .assert_exact_json(json!({
            "userId": id,
            "userName": "Alice",
            "userProfileId": id,
            "userEmail": "alice@example.org",
        }));

    app.get("/reader/api/0/user-info").await.assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn tag_list_shows_the_states_and_every_folder_of_the_account(app: Application) -> laravel::Result<()> {
    let alice = User::factory().create().await?;
    let bob = User::factory().create().await?;
    create!(Folder {
        user: &alice,
        name: "Tech"
    })
    .await?;
    create!(Folder {
        user: &alice,
        name: "Empty"
    })
    .await?;
    create!(Folder {
        user: &alice,
        name: "Daily News"
    })
    .await?;
    create!(Folder {
        user: &bob,
        name: "Secret"
    })
    .await?;
    let auth = sign_in(&app, &alice).await;

    app.get("/reader/api/0/tag/list?output=json")
        .reader(&auth)
        .await
        .assert_ok()
        .assert_exact_json(json!({ "tags": [
            { "id": "user/-/state/com.google/starred" },
            { "id": "user/-/state/com.google/reading-list" },
            { "id": "user/-/label/Daily News", "type": "folder" },
            { "id": "user/-/label/Empty", "type": "folder" },
            { "id": "user/-/label/Tech", "type": "folder" },
        ]}));

    app.get("/reader/api/0/tag/list").await.assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn subscription_list_shows_the_accounts_own_titles_and_folders(app: Application) -> laravel::Result<()> {
    let alice = User::factory().create().await?;
    let bob = User::factory().create().await?;
    let tech = create!(Folder {
        user: &alice,
        name: "Tech"
    })
    .await?;
    let blog = create!(Feed::factory() {
        url: "https://example.org/feed.xml?format=rss",
        title: "Example Blog",
        site_url: "https://example.org/",
    })
    .await?;
    let news = create!(Feed::factory() { title: "News", site_url: None::<String> }).await?;
    let hidden = Feed::factory().create().await?;
    create!(Subscription {
        user: &alice,
        feed: &blog,
        folder: &tech
    })
    .await?;
    create!(Subscription {
        user: &alice,
        feed: &news,
        title: "My News"
    })
    .await?;
    create!(Subscription {
        user: &bob,
        feed: &blog,
        title: "Bob's name for it"
    })
    .await?;
    create!(Subscription {
        user: &bob,
        feed: &hidden
    })
    .await?;
    let auth = sign_in(&app, &alice).await;

    app.get("/reader/api/0/subscription/list?output=json")
        .reader(&auth)
        .await
        .assert_ok()
        .assert_header("content-type", "application/json; charset=UTF-8")
        .assert_exact_json(json!({ "subscriptions": [
            {
                "id": format!("feed/{}", news.id),
                "title": "My News",
                "categories": [],
                "url": news.url,
                "htmlUrl": "",
                "iconUrl": "",
            },
            {
                "id": format!("feed/{}", blog.id),
                "title": "Example Blog",
                "categories": [{ "id": "user/-/label/Tech", "label": "Tech" }],
                "url": "https://example.org/feed.xml?format=rss",
                "htmlUrl": "https://example.org/",
                "iconUrl": "",
            },
        ]}));

    Ok(())
}

#[laravel::test]
async fn an_account_without_subscriptions_lists_none(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let auth = sign_in(&app, &user).await;

    app.get("/reader/api/0/subscription/list?output=json")
        .reader(&auth)
        .await
        .assert_exact_json(json!({ "subscriptions": [] }));
    app.get("/reader/api/0/subscription/list").await.assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn unread_counts_cover_every_feed_and_folder_with_the_reading_list_last(app: Application) -> laravel::Result<()> {
    let alice = User::factory().create().await?;
    let bob = User::factory().create().await?;
    let tech = create!(Folder {
        user: &alice,
        name: "Tech"
    })
    .await?;
    create!(Folder {
        user: &alice,
        name: "Empty"
    })
    .await?;
    let shared = Feed::factory().create().await?;
    let quiet = Feed::factory().create().await?;
    create!(Subscription {
        user: &alice,
        feed: &shared,
        folder: &tech
    })
    .await?;
    create!(Subscription {
        user: &alice,
        feed: &quiet
    })
    .await?;
    create!(Subscription {
        user: &bob,
        feed: &shared
    })
    .await?;
    let entries = Entry::factory().for_(Entry::feed, &shared).count(3).create().await?;
    mark_read(&bob, &entries[0]).await?;
    mark_read(&bob, &entries[1]).await?;
    mark_read(&alice, &entries[2]).await?;
    let newest = entries[..2].iter().map(|entry| entry.first_seen_at).max().unwrap();
    let newest = newest.as_microsecond().to_string();
    let auth = sign_in(&app, &alice).await;

    app.get("/reader/api/0/unread-count?output=json")
        .reader(&auth)
        .await
        .assert_ok()
        .assert_exact_json(json!({
            "max": 2,
            "unreadcounts": [
                { "id": format!("feed/{}", shared.id), "count": 2, "newestItemTimestampUsec": newest },
                { "id": format!("feed/{}", quiet.id), "count": 0, "newestItemTimestampUsec": "0" },
                { "id": "user/-/label/Empty", "count": 0, "newestItemTimestampUsec": "0" },
                { "id": "user/-/label/Tech", "count": 2, "newestItemTimestampUsec": newest },
                { "id": "user/-/state/com.google/reading-list", "count": 2, "newestItemTimestampUsec": newest },
            ],
        }));

    let bob_auth = sign_in(&app, &bob).await;
    app.get("/reader/api/0/unread-count")
        .reader(&bob_auth)
        .await
        .assert_json_path("max", 1);

    app.get("/reader/api/0/unread-count").await.assert_unauthorized();

    Ok(())
}

async fn mark_read(user: &User, entry: &Entry) -> laravel::Result<()> {
    let (user_id, entry_id, now) = (user.id, entry.id, laravel::now().timestamp());

    db::query!(
        "INSERT INTO entry_states (user_id, entry_id, is_read, updated_at) VALUES ({user_id}, {entry_id}, true, {now})"
    )
    .insert()
    .await?;

    Ok(())
}
