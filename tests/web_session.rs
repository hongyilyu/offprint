//! Signing the browser in and out with the account password, on the reader's sign-in page.

mod support;

use app::actions::app_passwords;
use app::models::User;
use laravel::model::create;
use laravel::task;
use laravel::testing::prelude::*;
use support::{assert_refused, browser_sign_in, inertia_form, xsrf_token};

const NO_MATCH: &str = "These credentials do not match our records.";

#[laravel::test]
async fn the_account_password_signs_the_browser_in_and_out(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org", password: "browser password" }).await?;

    let signed_in = browser_sign_in(&app, "  Alice@Example.org ", "browser password").await;
    signed_in.assert_authenticated_as(&user);

    let reader = app.get("/app").with_cookies_from(&signed_in).await;
    reader
        .assert_inertia()
        .component("stream")
        .equals("user", json!({ "id": user.id, "email": "alice@example.org" }));

    let signed_out = app
        .delete("/app/session")
        .header("x-inertia", "true")
        .with_cookies_from(&reader)
        .await;
    signed_out.assert_redirect_to("/app/login").assert_guest();

    app.get("/app")
        .with_cookies_from(&signed_out)
        .await
        .assert_redirect_to("/app/login");

    Ok(())
}

#[laravel::test]
async fn signing_in_and_out_clears_the_encrypted_history(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "alice@example.org", password: "browser password" }).await?;

    let signed_in = sign_in_on_the_form(&app, "alice@example.org", "browser password").await;
    let reader = app.get("/app").with_cookies_from(&signed_in).await;
    let page = reader.assert_inertia();
    page.component("stream");
    assert!(page.page().clear_history && page.page().encrypt_history);

    let signed_out = app
        .delete("/app/session")
        .header("x-inertia", "true")
        .with_cookies_from(&reader)
        .await;
    let sign_in_page = app.get("/app/login").with_cookies_from(&signed_out).await;
    let page = sign_in_page.assert_inertia();
    page.component("login").equals("user", json!(null));
    assert!(page.page().clear_history);

    Ok(())
}

#[laravel::test]
async fn a_guest_signs_in_where_they_were_going(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "alice@example.org", password: "browser password" }).await?;

    let guest = app.get("/app/feeds/7?show=unread").await;
    guest.assert_redirect_to("/app/login");

    sign_in_on_the_form(&app, "alice@example.org", "browser password")
        .with_cookies_from(&guest)
        .await
        .assert_redirect_to("/app/feeds/7?show=unread");

    Ok(())
}

#[laravel::test]
async fn the_sign_in_page_is_for_guests(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;

    app.get("/app/login")
        .await
        .assert_ok()
        .assert_inertia()
        .component("login")
        .equals("user", json!(null));
    app.get("/app/login").acting_as(&user).await.assert_redirect_to("/app");

    Ok(())
}

#[laravel::test]
async fn a_wrong_password_or_an_app_password_is_refused_on_the_form(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org", password: "browser password" }).await?;
    let app_password = app_passwords::issue(&user, "phone").await?;

    for password in ["wrong", app_password.as_str()] {
        let refused = sign_in_on_the_form(&app, "alice@example.org", password).await;
        refused.assert_redirect_back_with_errors(&["email"]).assert_guest();

        app.get("/app/login")
            .with_cookies_from(&refused)
            .await
            .assert_inertia()
            .component("login")
            .equals("errors.email", NO_MATCH);
    }

    Ok(())
}

#[laravel::test]
async fn sign_in_allows_an_email_five_failures_a_minute_then_says_so_on_the_form(
    app: Application,
) -> laravel::Result<()> {
    create!(User::factory() { email: "alice@example.org", password: "browser password" }).await?;
    create!(User::factory() { email: "bob@example.org", password: "bob password" }).await?;
    let attempt = async |password: &str| sign_in_on_the_form(&app, "alice@example.org", password).await;

    for _ in 0..4 {
        assert_refused(&attempt("wrong").await, "email", NO_MATCH);
    }
    attempt("browser password").await.assert_redirect_to("/app");
    for _ in 0..5 {
        assert_refused(&attempt("wrong").await, "email", NO_MATCH);
    }

    let limited = attempt("browser password").await;
    assert_refused(&limited, "email", "Too Many Attempts.");
    limited.assert_guest();
    sign_in_on_the_form(&app, "bob@example.org", "bob password")
        .await
        .assert_redirect_to("/app");

    Ok(())
}

#[laravel::test]
async fn sign_in_counts_every_address_in_an_ipv6_64_together(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "alice@example.org", password: "browser password" }).await?;
    let attempt = async |password: &str, network: u16, host: u16| {
        sign_in_on_the_form(&app, "alice@example.org", password)
            .with_ip([0x2001, 0xdb8, 0, network, 0, 0, 0, host])
            .await
    };

    for host in 1..=5 {
        assert_refused(&attempt("wrong", 1, host).await, "email", NO_MATCH);
    }

    assert_refused(&attempt("browser password", 1, 6).await, "email", "Too Many Attempts.");
    attempt("browser password", 2, 1).await.assert_redirect_to("/app");

    Ok(())
}

#[laravel::test]
async fn sign_ins_sent_at_once_are_limited_like_ones_sent_in_a_row(app: Application) {
    let attempts: Vec<_> = (0..20)
        .map(|_| {
            let attempt = sign_in_on_the_form(&app, "alice@example.org", "wrong");
            task::spawn(attempt.into_future())
        })
        .collect();

    let credentials_refused = json!([NO_MATCH]);
    let mut tested = 0;
    for attempt in attempts {
        let refused = attempt.await.unwrap();
        refused.assert_redirect_back_with_errors(&["email"]);
        tested += usize::from(refused.session("errors.default.email") == Some(&credentials_refused));
    }

    assert_eq!(tested, 5, "of 20 wrong passwords sent at once, five are tested");
}

#[laravel::test]
async fn a_cross_site_write_needs_the_xsrf_token_from_the_cookie(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "alice@example.org", password: "browser password" }).await?;
    let guest = app.get("/app/login").await;
    let credentials = json!({ "email": "alice@example.org", "password": "browser password" });

    let forged = app
        .post("/app/login")
        .with_cookies_from(&guest)
        .header("sec-fetch-site", "cross-site")
        .json(&credentials)
        .await;
    forged.assert_forbidden().assert_guest();

    let signed_in = app
        .post("/app/login")
        .with_cookies_from(&guest)
        .header("sec-fetch-site", "cross-site")
        .header("x-xsrf-token", xsrf_token(&guest))
        .json(&credentials)
        .await;
    signed_in.assert_redirect_to("/app");

    let forged = app
        .delete("/app/session")
        .with_cookies_from(&signed_in)
        .header("sec-fetch-site", "cross-site")
        .await;
    forged.assert_forbidden();
    app.delete("/app/session")
        .with_cookies_from(&signed_in)
        .header("sec-fetch-site", "cross-site")
        .header("x-xsrf-token", xsrf_token(&signed_in))
        .await
        .assert_redirect_to("/app/login")
        .assert_guest();

    Ok(())
}

#[laravel::test]
async fn signing_in_as_another_account_signs_the_first_one_out(app: Application) -> laravel::Result<()> {
    let alice = create!(User::factory() { email: "alice@example.org", password: "alice password" }).await?;
    let bob = create!(User::factory() { email: "bob@example.org", password: "bob password" }).await?;
    // Inertia's form sends a checked box as "on".
    let as_alice = inertia_form(
        app.post("/app/login"),
        json!({ "email": "alice@example.org", "password": "alice password", "remember": "on" }),
    )
    .await;
    as_alice.assert_authenticated_as(&alice);
    assert!(as_alice.cookie("remember_web").is_some_and(|cookie| !cookie.is_empty()));

    let as_bob = sign_in_on_the_form(&app, "bob@example.org", "bob password")
        .with_cookies_from(&as_alice)
        .await;
    as_bob.assert_redirect_to("/app").assert_authenticated_as(&bob);

    let session_cookie = as_bob
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok()?.split('=').next())
        .find(|name| name.ends_with("_session"))
        .expect("the sign-in sets a session cookie")
        .to_owned();
    // Bob's session ends, and Alice's remember cookie is gone with her session.
    app.get("/app")
        .with_cookies_from(&as_alice)
        .with_cookies_from(&as_bob)
        .cookie(&session_cookie, "ended")
        .await
        .assert_redirect_to("/app/login");

    Ok(())
}

/// A sign-in from the sign-in page.
fn sign_in_on_the_form(app: &Application, email: &str, password: &str) -> laravel::testing::TestRequest {
    inertia_form(app.post("/app/login"), json!({ "email": email, "password": password })).from("/app/login")
}
