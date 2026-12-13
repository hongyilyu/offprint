mod support;

use app::actions::app_passwords;
use app::actions::feeds::POLLER_LOCK;
use app::models::{AppPassword, Feed, Subscription, User};
use laravel::db;
use laravel::hash;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use support::parser;

#[laravel::test]
async fn creating_an_account_prints_a_generated_browser_password_once(app: Application) -> laravel::Result<()> {
    let result = app.command("user:create Alice Alice@Example.org").await;

    result
        .assert_successful()
        .assert_error_output_contains("alice@example.org");
    let password = result
        .output()
        .trim()
        .strip_prefix("Browser password: ")
        .unwrap()
        .to_owned();

    let user = User::first_where(User::email.eq("alice@example.org")).await?.unwrap();
    assert_eq!(user.name, "Alice");
    assert!(hash::check(&password, &user.password).await);

    Ok(())
}

#[laravel::test]
async fn an_account_may_be_created_with_a_typed_browser_password(app: Application) -> laravel::Result<()> {
    app.command("user:create Bob bob@example.org")
        .expects_password("Browser password (leave blank to generate one)", "correct horse")
        .await
        .assert_successful()
        .assert_output_missing("Browser password");

    let user = User::first_where(User::email.eq("bob@example.org")).await?.unwrap();
    assert!(hash::check("correct horse", &user.password).await);

    Ok(())
}

#[laravel::test]
async fn an_email_may_have_only_one_account(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "alice@example.org" }).await?;

    app.command("user:create Alice alice@example.org")
        .await
        .assert_failed()
        .assert_error_output_contains("already exists");

    app.assert_database_count("users", 1).await;

    Ok(())
}

#[laravel::test]
async fn issuing_an_app_password_prints_a_secret_that_is_stored_only_as_a_hash(
    app: Application,
) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;

    let result = app
        .command_args(["app-password:create", "alice@example.org", "laptop newsboat"])
        .await;

    result.assert_successful();
    let secret = result.output().trim().to_owned();
    assert_eq!(secret.len(), 32);
    assert!(secret.chars().all(|c| c.is_ascii_alphanumeric()));

    let stored = AppPassword::first_where(AppPassword::user_id.eq(user.id))
        .await?
        .unwrap();
    assert_eq!(stored.label, "laptop newsboat");
    assert_ne!(stored.secret_hash, secret);
    assert!(app_passwords::sign_in("alice@example.org", &secret).await?.is_some());

    Ok(())
}

fn app_behind_a_url_with_a_path() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://reader.example.org/offprint/")
        .create()
}

#[laravel::test(app = app_behind_a_url_with_a_path)]
async fn issuing_an_app_password_says_which_server_url_and_username_to_use(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "alice@example.org" }).await?;

    let result = app.command("app-password:create Alice@Example.org phone").await;

    result
        .assert_successful()
        .assert_error_output_contains(
            "server URL https://reader.example.org/offprint (not https://reader.example.org/offprint/api/greader.php)",
        )
        .assert_error_output_contains("username alice@example.org");
    assert_eq!(result.output().trim().len(), 32);

    Ok(())
}

#[laravel::test]
async fn an_app_password_label_is_unique_per_account(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    app_passwords::issue(&user, "phone").await?;

    app.command("app-password:create alice@example.org phone")
        .await
        .assert_failed()
        .assert_error_output_contains("already has an app password labeled `phone`");

    Ok(())
}

#[laravel::test]
async fn listing_app_passwords_never_shows_secrets(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    let phone = app_passwords::issue(&user, "phone").await?;
    let laptop = app_passwords::issue(&user, "laptop").await?;
    app_passwords::sign_in("alice@example.org", &laptop).await?;

    let result = app.command("app-password:list alice@example.org").await;

    result
        .assert_successful()
        .assert_output_contains("phone")
        .assert_output_contains("laptop")
        .assert_output_contains("never")
        .assert_output_missing(&phone)
        .assert_output_missing(&laptop);

    Ok(())
}

#[laravel::test]
async fn revoking_an_app_password_deletes_it_and_invalidates_its_token(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    let secret = app_passwords::issue(&user, "phone").await?;
    let token = app_passwords::sign_in("alice@example.org", &secret).await?.unwrap();

    app.command("app-password:revoke alice@example.org phone")
        .await
        .assert_successful();

    app.assert_database_empty("app_passwords").await;
    assert!(app_passwords::user_for_token(&token).await?.is_none());

    app.command("app-password:revoke alice@example.org phone")
        .await
        .assert_failed()
        .assert_error_output_contains("no app password labeled `phone`");

    Ok(())
}

#[laravel::test]
async fn commands_for_an_unknown_email_fail(app: Application) {
    app.command("app-password:list nobody@example.org")
        .await
        .assert_failed()
        .assert_error_output_contains("No account has the email");
}

#[laravel::test]
async fn feeds_refresh_polls_due_feeds_or_one_feed_on_demand(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let due = create!(Feed::factory() {
        url: "https://due.example.org/feed.xml",
        next_fetch_at: laravel::now().timestamp() - 1.hour(),
    })
    .await?;
    create!(Subscription {
        user: &user,
        feed: &due
    })
    .await?;
    let unsubscribed = create!(Feed::factory() { url: "https://alone.example.org/feed.xml" }).await?;
    let _parser = parser();
    let http = client::fake()
        .with(
            "due.example.org/*",
            r#"<rss version="2.0"><channel><title>Due</title><item><guid>a</guid><title>A</title></item></channel></rss>"#,
        )
        .with("alone.example.org/*", 404);

    app.command("feeds:refresh")
        .await
        .assert_successful()
        .assert_error_output_contains("Refreshed 1 due feed.");
    http.assert_sent_count(1);
    assert_eq!(Feed::find(due.id).await?.unwrap().title, "Due");

    app.command(&format!("feeds:refresh --feed={}", unsubscribed.id))
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("the server answered 404");
    http.assert_sent_count(2);
    assert_eq!(Feed::find(unsubscribed.id).await?.unwrap().failure_count, 1);

    app.command("feeds:refresh --feed=999999999")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("No feed has the id 999999999.");

    Ok(())
}

#[laravel::test]
async fn refreshing_one_feed_refuses_while_another_process_polls(app: Application) -> laravel::Result<()> {
    let feed = create!(Feed::factory() { url: "https://busy.example.org/feed.xml" }).await?;
    let http = client::fake().with("*", 404);

    let acquired = db::query!("SELECT pg_try_advisory_xact_lock({POLLER_LOCK})")
        .scalar::<bool>()
        .await?;
    assert_eq!(acquired, Some(true), "the test session takes the lock first");

    app.command(&format!("feeds:refresh --feed={}", feed.id))
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Another process is polling feeds right now.");
    http.assert_nothing_sent();
    assert_eq!(Feed::find(feed.id).await?.unwrap().failure_count, 0);

    Ok(())
}

#[laravel::test]
async fn refreshing_due_feeds_runs_every_batch_and_names_the_feeds_that_failed(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let overdue = laravel::now().timestamp() - 1.hour();
    for index in 0..51 {
        let feed = create!(Feed::factory() {
            url: format!("https://feed{index}.example.org/feed.xml"),
            next_fetch_at: overdue,
        })
        .await?;
        create!(Subscription {
            user: &user,
            feed: &feed
        })
        .await?;
    }
    let _parser = parser();
    let http = client::fake()
        .with("feed7.example.org/*", 404)
        .with("feed8.example.org/*", 503)
        .with(
            "*",
            r#"<rss version="2.0"><channel><title>Due</title><item><guid>a</guid><title>A</title></item></channel></rss>"#,
        );

    app.command("feeds:refresh")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Refreshed 51 due feeds; 2 failed:")
        .assert_error_output_contains("`https://feed7.example.org/feed.xml`: the server answered 404")
        .assert_error_output_contains("`https://feed8.example.org/feed.xml`: the server answered 503");
    http.assert_sent_count(51);

    app.command("feeds:refresh")
        .await
        .assert_successful()
        .assert_error_output_contains("No feeds are due.");

    Ok(())
}
