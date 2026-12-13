//! Signing the browser in and out with the account password, and the JSON-only boundary of `/web-api`.

mod support;

use app::actions::app_passwords;
use app::models::User;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use support::assert_json_error;

#[laravel::test]
async fn the_account_password_signs_the_browser_in_and_out(app: Application) -> laravel::Result<()> {
    let user =
        create!(User::factory() { name: "Alice", email: "alice@example.org", password: "browser password" }).await?;

    let signed_in = browser_sign_in(&app, "  Alice@Example.org ", "browser password").await;
    signed_in.assert_authenticated_as(&user).assert_exact_json(json!({
        "user": { "id": user.id, "name": "Alice", "email": "alice@example.org" }
    }));

    let session = app.get("/web-api/session").with_cookies_from(&signed_in).await;
    session.assert_ok().assert_json_path("user.email", "alice@example.org");

    let signed_out = app.delete("/web-api/session").with_cookies_from(&session).await;
    signed_out.assert_no_content().assert_guest();

    let after = app.get("/web-api/session").with_cookies_from(&signed_out).await;
    assert_json_error(&after, 401, "after signing out");

    Ok(())
}

#[laravel::test]
async fn a_guest_gets_a_json_401_from_reading_or_ending_a_session(app: Application) {
    for (method, path) in [("GET", "/web-api/session"), ("DELETE", "/web-api/session")] {
        let response = app.request(method.parse().unwrap(), path).await;

        assert_json_error(&response, 401, &format!("guest {method} {path}"));
    }
}

#[laravel::test]
async fn a_wrong_password_or_an_app_password_is_a_validation_error(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org", password: "browser password" }).await?;
    let app_password = app_passwords::issue(&user, "phone").await?;

    for password in ["wrong", app_password.as_str()] {
        let response = app
            .post("/web-api/session")
            .json(json!({ "email": "alice@example.org", "password": password }))
            .await;

        response.assert_unprocessable().assert_guest();
        response.assert_invalid(&["email"]);
    }

    Ok(())
}

#[laravel::test]
async fn sign_in_allows_five_failures_a_minute_then_answers_429(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "alice@example.org", password: "browser password" }).await?;
    let attempt = async |password: &str| {
        app.post("/web-api/session")
            .json(json!({ "email": "alice@example.org", "password": password }))
            .await
    };

    for _ in 0..5 {
        attempt("wrong").await.assert_unprocessable();
    }
    let limited = attempt("browser password").await;

    assert_json_error(&limited, 429, "sixth attempt");
    limited.assert_header_present("retry-after").assert_guest();

    Ok(())
}

#[laravel::test]
async fn a_nul_in_the_email_is_a_validation_error(app: Application) {
    app.post("/web-api/session")
        .json(json!({ "email": "alice\u{0}@example.org", "password": "password" }))
        .await
        .assert_invalid(&["email"]);
}

#[laravel::test]
async fn a_cross_site_write_needs_the_xsrf_token_from_the_cookie(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "alice@example.org", password: "browser password" }).await?;
    let guest = app.get("/web-api/session").await;
    let credentials = json!({ "email": "alice@example.org", "password": "browser password" });

    let forged = app
        .post("/web-api/session")
        .with_cookies_from(&guest)
        .header("sec-fetch-site", "cross-site")
        .json(&credentials)
        .await;
    assert_json_error(&forged, 403, "without X-XSRF-TOKEN");
    forged.assert_guest();

    let signed_in = app
        .post("/web-api/session")
        .with_cookies_from(&guest)
        .header("sec-fetch-site", "cross-site")
        .header("x-xsrf-token", xsrf_token(&guest))
        .json(&credentials)
        .await;
    signed_in.assert_ok();

    let stale = app
        .delete("/web-api/session")
        .with_cookies_from(&signed_in)
        .header("sec-fetch-site", "cross-site")
        .header("x-xsrf-token", xsrf_token(&guest))
        .await;
    assert_json_error(&stale, 403, "with the token from before signing in");

    app.delete("/web-api/session")
        .with_cookies_from(&signed_in)
        .header("sec-fetch-site", "cross-site")
        .header("x-xsrf-token", xsrf_token(&signed_in))
        .await
        .assert_no_content();

    Ok(())
}

#[laravel::test]
async fn the_browser_api_answers_in_json_whatever_the_client_accepts(app: Application) {
    for path in ["/web-api/nope", "//web-api/nope", "/web-api/nope/", "/web-api"] {
        for accept in [None, Some("text/html")] {
            let request = app.get(path);
            let request = match accept {
                Some(accept) => request.header("accept", accept),
                None => request,
            };

            assert_json_error(&request.await, 404, &format!("GET {path} accepting {accept:?}"));
        }
    }

    for path in ["/web-api/session", "/web-api/session/"] {
        let guest = app.get(path).header("accept", "text/html").await;
        assert_json_error(&guest, 401, &format!("guest GET {path}"));

        let wrong_method = app.put(path).await;
        assert_json_error(&wrong_method, 405, &format!("PUT {path}"));
        wrong_method.assert_header_contains("allow", "GET");
    }
}

/// Signing in as another account on a browser that's signed in signs the first one out, remember cookie
/// and all, so the browser never falls back to the first account once the second one's session ends.
#[laravel::test]
async fn signing_in_as_another_account_signs_the_first_one_out(app: Application) -> laravel::Result<()> {
    let alice = create!(User::factory() { email: "alice@example.org", password: "alice password" }).await?;
    let bob = create!(User::factory() { email: "bob@example.org", password: "bob password" }).await?;
    let as_alice = app
        .post("/web-api/session")
        .json(json!({ "email": "alice@example.org", "password": "alice password", "remember": true }))
        .await;
    as_alice.assert_authenticated_as(&alice);
    assert!(as_alice.cookie("remember_web").is_some_and(|cookie| !cookie.is_empty()));

    let as_bob = app
        .post("/web-api/session")
        .with_cookies_from(&as_alice)
        .header("x-xsrf-token", xsrf_token(&as_alice))
        .json(json!({ "email": "bob@example.org", "password": "bob password" }))
        .await;
    as_bob.assert_ok().assert_authenticated_as(&bob);

    let session_cookie = as_bob
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok()?.split('=').next())
        .find(|name| name.ends_with("_session"))
        .expect("the sign-in sets a session cookie")
        .to_owned();
    let session_ended = app
        .get("/web-api/session")
        .with_cookies_from(&as_alice)
        .with_cookies_from(&as_bob)
        .cookie(&session_cookie, "ended")
        .await;

    assert_json_error(
        &session_ended,
        401,
        "Bob's session ended, and Alice's remember cookie is gone",
    );

    Ok(())
}

/// A browser tab names the account it was opened for in `X-Offprint-Account`; once another account signs
/// in on the same browser, the tab's requests are refused before any handler runs instead of acting on the
/// new account. Without the header nothing changes.
#[laravel::test]
async fn a_request_pinned_to_another_account_is_refused_before_it_runs(app: Application) -> laravel::Result<()> {
    let library = support::library().await;
    let alice = &library.alice;
    let subscription = format!("/web-api/subscriptions/{}", library.blog.id);
    let own = alice.id.to_string();

    app.get("/web-api/subscriptions")
        .acting_as(alice)
        .header("x-offprint-account", &own)
        .await
        .assert_ok();
    app.patch(&subscription)
        .acting_as(alice)
        .header("x-offprint-account", &own)
        .json(json!({ "title": "Mine" }))
        .await
        .assert_no_content();

    for other in [
        library.bob.id.to_string(),
        "alice".to_owned(),
        String::new(),
        format!("{own}0"),
    ] {
        app.patch(&subscription)
            .acting_as(alice)
            .header("x-offprint-account", &other)
            .json(json!({ "title": "Not mine" }))
            .await
            .assert_status(409)
            .assert_exact_json(json!({ "message": "Another account is signed in." }));
    }
    app.get("/web-api/subscriptions")
        .acting_as(alice)
        .await
        .assert_json_path("subscriptions.0.title", "Mine");

    let guest = app
        .get("/web-api/subscriptions")
        .header("x-offprint-account", &own)
        .await;
    assert_json_error(&guest, 401, "a guest with a pin");

    Ok(())
}

/// A stale tab's sign-out doesn't sign out the account that's signed in now, and signing in ignores the
/// header, since it's how a browser changes account.
#[laravel::test]
async fn a_pin_to_another_account_neither_signs_out_nor_blocks_signing_in(app: Application) -> laravel::Result<()> {
    let alice = create!(User::factory() { email: "alice@example.org", password: "alice password" }).await?;
    let elsewhere = (alice.id + 1).to_string();

    let signed_in = app
        .post("/web-api/session")
        .header("x-offprint-account", &elsewhere)
        .json(json!({ "email": "alice@example.org", "password": "alice password" }))
        .await;
    signed_in.assert_ok().assert_authenticated_as(&alice);

    app.delete("/web-api/session")
        .with_cookies_from(&signed_in)
        .header("x-xsrf-token", xsrf_token(&signed_in))
        .header("x-offprint-account", &elsewhere)
        .await
        .assert_status(409);
    app.get("/web-api/session")
        .with_cookies_from(&signed_in)
        .await
        .assert_ok()
        .assert_json_path("user.id", alice.id);

    Ok(())
}

/// The `X-XSRF-TOKEN` value for the session a response belongs to: its `XSRF-TOKEN` cookie as the web
/// reader reads it from `document.cookie`, percent-decoded.
pub fn xsrf_token(response: &TestResponse) -> String {
    let raw = response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|cookie| cookie.strip_prefix("XSRF-TOKEN="))
        .expect("the response sets XSRF-TOKEN")
        .split(';')
        .next()
        .unwrap();

    percent_encoding::percent_decode_str(raw)
        .decode_utf8()
        .unwrap()
        .into_owned()
}

/// Sign the browser in with the account password, returning the response whose cookies carry the session.
pub async fn browser_sign_in(app: &Application, email: &str, password: &str) -> TestResponse {
    let response = app
        .post("/web-api/session")
        .json(serde_json::json!({ "email": email, "password": password }))
        .await;
    response.assert_ok();

    response
}
