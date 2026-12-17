mod support;

use app::http::handlers::reader_api::feed_icons;
use app::models::{Feed, Folder, Subscription, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use support::{ReaderRequest, sign_in, store_icon};

#[laravel::test]
async fn tag_list_shows_every_folder_of_the_account(app: Application) -> laravel::Result<()> {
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
            { "id": "user/-/label/Daily News" },
            { "id": "user/-/label/Empty" },
            { "id": "user/-/label/Tech" },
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
    // Feeds with a stored icon include their authenticated Reader API icon URL; others omit `iconUrl`.
    store_icon(&blog, b"\x89PNG").await;
    let auth = sign_in(&app, &alice).await;

    app.get("/reader/api/0/subscription/list?output=json")
        .reader(&auth)
        .await
        .assert_ok()
        .assert_header("content-type", "application/json")
        .assert_exact_json(json!({ "subscriptions": [
            {
                "id": format!("feed/{}", news.id),
                "title": "My News",
                "categories": [],
                "url": news.url,
                "htmlUrl": "",
            },
            {
                "id": format!("feed/{}", blog.id),
                "title": "Example Blog",
                "categories": [{ "id": "user/-/label/Tech", "label": "Tech" }],
                "url": "https://example.org/feed.xml?format=rss",
                "htmlUrl": "https://example.org/",
                "iconUrl": route!(feed_icons::show, blog.icon_key)?,
            },
        ]}));

    Ok(())
}
