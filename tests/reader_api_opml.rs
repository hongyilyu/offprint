mod support;

use app::models::{Feed, Subscription, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use support::{ReaderRequest, assert_bad_request, library, sign_in};

#[laravel::test]
async fn export_lists_the_accounts_subscriptions_as_opml_with_folders_around_their_feeds(
    app: Application,
) -> laravel::Result<()> {
    let lib = library().await;
    let unfiled = create!(Feed::factory() {
        url: "https://qa.example.org/feed?a=1&b=2",
        title: "Q&A <\"live\">\u{1}",
        site_url: None::<String>,
    })
    .await?;
    create!(Subscription {
        user: &lib.alice,
        feed: &unfiled
    })
    .await?;
    let auth = sign_in(&app, &lib.alice).await;

    let exported = app.get("/reader/api/0/subscription/export").reader(&auth).await;

    exported
        .assert_ok()
        .assert_header("content-type", "application/xml; charset=UTF-8");
    assert_eq!(
        exported.text(),
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<opml version=\"2.0\">\n",
            "  <head>\n",
            "    <title>offprint subscriptions</title>\n",
            "  </head>\n",
            "  <body>\n",
            "    <outline text=\"Q&amp;A &lt;&quot;live&quot;&gt;\" title=\"Q&amp;A &lt;&quot;live&quot;&gt;\" ",
            "type=\"rss\" xmlUrl=\"https://qa.example.org/feed?a=1&amp;b=2\"/>\n",
            "    <outline text=\"Tech\" title=\"Tech\">\n",
            "      <outline text=\"Example Blog\" title=\"Example Blog\" type=\"rss\" ",
            "xmlUrl=\"https://example.org/feed.xml\" htmlUrl=\"https://example.org/\"/>\n",
            "    </outline>\n",
            "  </body>\n",
            "</opml>\n",
        ),
        "only Alice's feeds, unfiled first, with markup escaped and a control character dropped"
    );

    app.get("/reader/api/0/subscription/export").await.assert_unauthorized();
    let posted = app.post("/reader/api/0/subscription/export").reader(&auth).await;
    assert_bad_request(&posted, "export by POST");

    Ok(())
}

#[laravel::test]
async fn an_account_with_no_subscriptions_exports_an_empty_body(app: Application) -> laravel::Result<()> {
    let auth = sign_in(&app, &User::factory().create().await?).await;

    let exported = app.get("/reader/api/0/subscription/export").reader(&auth).await;

    exported.assert_ok();
    assert!(exported.text().contains("  <body>\n  </body>\n"), "{}", exported.text());

    Ok(())
}
