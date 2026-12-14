mod support;

use app::actions::app_passwords;
use app::actions::feeds::POLLER_LOCK;
use app::models::{AppPassword, Feed, User};
use laravel::db;
use laravel::hash;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use support::{ReaderRequest, assert_json_error, due_feed, parser, reload, rss};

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
        .expects_password("Type it again", "correct horse")
        .await
        .assert_successful()
        .assert_output_missing("Browser password");

    let user = User::first_where(User::email.eq("bob@example.org")).await?.unwrap();
    assert!(hash::check("correct horse", &user.password).await);

    Ok(())
}

#[laravel::test]
async fn an_account_is_not_created_when_its_typed_password_is_mistyped(app: Application) {
    app.command("user:create Bob bob@example.org")
        .expects_password("Browser password (leave blank to generate one)", "correct horse")
        .expects_password("Type it again", "correct hrose")
        .await
        .assert_failed()
        .assert_error_output_contains("The passwords don't match");

    app.assert_database_count("users", 0).await;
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

/// An account must be able to sign in to the browser too, so `user:create` refuses what the browser's
/// sign-in refuses as an email address.
#[laravel::test]
async fn an_account_needs_an_address_the_browser_sign_in_accepts(app: Application) {
    for email in ["bob@my_nas", "no-at-sign", "two words@example.org"] {
        app.command_args(["user:create", "Bob", email])
            .await
            .assert_failed()
            .assert_error_output_contains("isn't an email address");
    }

    app.assert_database_count("users", 0).await;
}

/// Sign the browser in with the account password, returning the response whose cookies carry the session.
async fn browser_sign_in(app: &Application, email: &str, password: &str) -> TestResponse {
    let response = app
        .post("/web-api/session")
        .json(serde_json::json!({ "email": email, "password": password }))
        .await;
    response.assert_ok();

    response
}

#[laravel::test]
async fn resetting_a_browser_password_prints_a_new_one_once_and_signs_every_browser_out(
    app: Application,
) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org", password: "old password" }).await?;
    let secret = app_passwords::issue(&user, "newsboat").await?;
    let browser = browser_sign_in(&app, "alice@example.org", "old password").await;
    app.get("/web-api/session")
        .with_cookies_from(&browser)
        .await
        .assert_ok();

    let result = app.command("user:password Alice@Example.org").await;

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
    assert!(hash::check(&password, &user.password).await);
    assert!(!hash::check("old password", &user.password).await);

    let before_the_reset = app.get("/web-api/session").with_cookies_from(&browser).await;
    assert_json_error(&before_the_reset, 401, "a browser signed in before the reset");
    app.post("/accounts/ClientLogin")
        .form_body(format!("Email=alice%40example.org&Passwd={secret}"))
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn a_browser_password_may_be_reset_to_a_typed_one(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "bob@example.org" }).await?;

    app.command("user:password bob@example.org")
        .expects_password("New browser password (leave blank to generate one)", "correct horse")
        .expects_password("Type it again", "correct horse")
        .await
        .assert_successful()
        .assert_output_missing("Browser password");

    browser_sign_in(&app, "bob@example.org", "correct horse").await;

    Ok(())
}

#[laravel::test]
async fn a_mistyped_new_browser_password_changes_nothing(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "bob@example.org", password: "old password" }).await?;

    app.command("user:password bob@example.org")
        .expects_password("New browser password (leave blank to generate one)", "correct horse")
        .expects_password("Type it again", "correct hrose")
        .await
        .assert_failed()
        .assert_error_output_contains("The passwords don't match");

    browser_sign_in(&app, "bob@example.org", "old password").await;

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
    for command in [
        "app-password:list nobody@example.org",
        "user:password nobody@example.org",
    ] {
        app.command(command)
            .await
            .assert_failed()
            .assert_error_output_contains("No account has the email");
    }
}

#[laravel::test]
async fn feeds_refresh_polls_due_feeds_or_one_feed_on_demand(app: Application) -> laravel::Result<()> {
    let (due, _) = due_feed("https://due.example.org/feed.xml").await;
    let unsubscribed = create!(Feed::factory() { url: "https://alone.example.org/feed.xml" }).await?;
    let _parser = parser();
    let http = client::fake()
        .with("due.example.org/*", rss(&[("a", "A")]))
        .with("alone.example.org/*", 404);

    app.command("feeds:refresh")
        .await
        .assert_successful()
        .assert_error_output_contains("Refreshed 1 due feed.");
    http.assert_sent_count(1);
    assert_eq!(reload(&due).await.title, "Fixture");

    app.command(&format!("feeds:refresh --feed={}", unsubscribed.id))
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("the server answered 404");
    http.assert_sent_count(2);
    assert_eq!(reload(&unsubscribed).await.failure_count, 1);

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
    assert_eq!(reload(&feed).await.failure_count, 0);

    Ok(())
}

#[laravel::test]
async fn refreshing_due_feeds_runs_every_batch_and_names_the_feeds_that_failed(
    app: Application,
) -> laravel::Result<()> {
    for index in 0..51 {
        due_feed(&format!("https://feed{index}.example.org/feed.xml")).await;
    }
    let _parser = parser();
    let http = client::fake()
        .with("feed7.example.org/*", 404)
        .with("feed8.example.org/*", 503)
        .with("*", rss(&[("a", "A")]));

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
