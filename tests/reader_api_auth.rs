mod support;

use app::actions::app_passwords;
use app::models::User;
use laravel::http::Method;
use laravel::model::create;
use laravel::testing::prelude::*;
use support::{ReaderRequest, auth_of, client_login, sign_in};

#[laravel::test]
async fn client_login_returns_an_auth_line(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    let secret = app_passwords::issue(&user, "newsboat").await?;

    let response = app
        .post("/accounts/ClientLogin")
        .form_body(format!(
            "Email=Alice%40example.org&Passwd={secret}&source=Newsboat%2F2.41"
        ))
        .await;

    response.assert_header("content-type", "text/plain; charset=UTF-8");
    let auth = auth_of(&response);
    assert!(!auth.is_empty() && auth.chars().all(|c| c.is_ascii_alphanumeric()));

    Ok(())
}

#[laravel::test]
async fn client_login_never_reads_credentials_from_the_url(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    let secret = app_passwords::issue(&user, "phone").await?;

    app.post(format!(
        "/accounts/ClientLogin?Email=alice%40example.org&Passwd={secret}"
    ))
    .form_body("")
    .await
    .assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn client_login_rejects_unknown_emails_wrong_secrets_and_the_browser_password(
    app: Application,
) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org", password: "browser password" }).await?;
    let secret = app_passwords::issue(&user, "phone").await?;
    create!(User::factory() { email: "bob@example.org" }).await?;
    let anothers_email = format!("Email=bob%40example.org&Passwd={secret}");

    for path in spellings("/accounts/ClientLogin") {
        for body in [
            "Email=alice%40example.org&Passwd=wrong",
            "Email=alice%40example.org&Passwd=browser%20password",
            "Email=nobody%40example.org&Passwd=wrong",
            &anothers_email,
        ] {
            let response = app.post(&path).form_body(body).await;
            assert_unauthorized(&response, &format!("POST {path} {body}"));
        }
    }

    Ok(())
}

#[laravel::test]
async fn client_login_allows_ten_failures_a_minute_for_an_email_and_address(app: Application) -> laravel::Result<()> {
    let alice = create!(User::factory() { email: "alice@example.org" }).await?;
    let secret = app_passwords::issue(&alice, "phone").await?;
    let bob = create!(User::factory() { email: "bob@example.org" }).await?;
    let bobs_secret = app_passwords::issue(&bob, "phone").await?;
    let attempt = |email: &str, passwd: &str| {
        app.post("/accounts/ClientLogin")
            .form_body(format!("Email={email}%40example.org&Passwd={passwd}"))
    };

    for _ in 0..10 {
        assert_unauthorized(&attempt("alice", "wrong").await, "a wrong Passwd");
    }
    let limited = attempt("Alice", &secret).await;

    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    limited.assert_header_present("retry-after");
    attempt("bob", &bobs_secret).await.assert_ok();
    attempt("alice", &secret).with_ip([203, 0, 113, 8]).await.assert_ok();

    Ok(())
}

#[laravel::test]
async fn client_logins_sent_at_once_are_limited_like_ones_sent_in_a_row(app: Application) -> laravel::Result<()> {
    let alice = create!(User::factory() { email: "alice@example.org" }).await?;
    app_passwords::issue(&alice, "phone").await?;
    let attempts: Vec<_> = (0..30)
        .map(|_| {
            let attempt = app
                .post("/accounts/ClientLogin")
                .form_body("Email=alice%40example.org&Passwd=wrong");
            laravel::task::spawn(attempt.into_future())
        })
        .collect();

    let mut tested = 0;
    for attempt in attempts {
        tested += usize::from(attempt.await.unwrap().status() == StatusCode::UNAUTHORIZED);
    }

    assert_eq!(tested, 10, "of 30 wrong secrets sent at once, ten are tested");

    Ok(())
}

#[laravel::test]
async fn a_successful_client_login_clears_earlier_failures(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    let secret = app_passwords::issue(&user, "phone").await?;
    let attempt = |passwd: &str| {
        app.post("/accounts/ClientLogin")
            .form_body(format!("Email=alice%40example.org&Passwd={passwd}"))
    };

    for _ in 0..9 {
        assert_unauthorized(&attempt("wrong").await, "a wrong Passwd");
    }
    attempt(&secret).await.assert_ok();
    for _ in 0..9 {
        assert_unauthorized(&attempt("wrong").await, "a wrong Passwd");
    }

    attempt(&secret).await.assert_ok();

    Ok(())
}

#[laravel::test]
async fn every_device_signing_in_with_an_app_password_gets_the_same_working_token(
    app: Application,
) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    let secret = app_passwords::issue(&user, "phone").await?;
    let login = async || client_login(&app, format!("Email=alice%40example.org&Passwd={secret}")).await;

    let first = login().await;
    let second = login().await;

    assert_eq!(first, second);
    app.get("/reader/api/0/token").reader(&first).await.assert_ok();
    app.assert_database_count("app_passwords", 1).await;

    Ok(())
}

#[laravel::test]
async fn reader_api_requests_need_a_live_google_login_token(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let auth = sign_in(&app, &user).await;

    let missing = app.get("/reader/api/0/token").await;
    let bogus = app.get("/reader/api/0/token").reader("alice/deadbeef").await;
    let bearer = app
        .get("/reader/api/0/token")
        .header("authorization", format!("Bearer {auth}"))
        .await;
    let in_query = app.get(format!("/reader/api/0/token?auth={auth}")).await;
    let empty = app
        .get("/reader/api/0/token")
        .header("authorization", "GoogleLogin auth=")
        .await;

    for response in [missing, bogus, bearer, in_query, empty] {
        assert_unauthorized(&response, "GET /reader/api/0/token");
    }

    Ok(())
}

#[laravel::test]
async fn a_revoked_app_password_stops_its_token_working(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    let secret = app_passwords::issue(&user, "phone").await?;
    let auth = app_passwords::sign_in("alice@example.org", &secret).await?.unwrap();
    app.get("/reader/api/0/token").reader(&auth).await.assert_ok();

    app_passwords::revoke(&user, "phone").await?;

    assert_unauthorized(
        &app.get("/reader/api/0/token").reader(&auth).await,
        "GET /reader/api/0/token",
    );
    assert_unauthorized(
        &app.post("/accounts/ClientLogin")
            .form_body(format!("Email=alice%40example.org&Passwd={secret}"))
            .await,
        "POST /accounts/ClientLogin",
    );

    Ok(())
}

#[laravel::test]
async fn unknown_reader_api_requests_get_api_errors_not_html(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let auth = sign_in(&app, &user).await;

    for (method, row) in [
        (Method::GET, "/reader/api/0/no-such-endpoint"),
        (Method::POST, "/reader/api/0/no/such/endpoint"),
        (Method::GET, "/reader/api"),
        (Method::GET, "/reader/api/0"),
        (Method::POST, "/reader/api/0/"),
        (Method::GET, "/reader/api/0/edit-tag"),
        (Method::DELETE, "/reader/api/0/token"),
        (Method::GET, "/reader/api/1/token"),
        (Method::GET, "/accounts/ClientLogin"),
        (Method::PUT, "/accounts/ClientLogin"),
    ] {
        for path in spellings(row) {
            for request in [
                app.request(method.clone(), &path),
                app.request(method.clone(), &path).reader(&auth),
            ] {
                let response = request.await;
                assert!(response.status().is_client_error(), "{method} {path}");
                assert_eq!(
                    response.header("content-type"),
                    Some("application/json"),
                    "{method} {path}"
                );
            }
        }
    }

    Ok(())
}

#[laravel::test]
async fn other_unknown_paths_keep_the_web_not_found_page(app: Application) {
    for row in [
        "/no-such-page",
        "/accounts",
        "/accounts/nope",
        "/accounts/ClientLogin/x",
        "/reader/apix",
    ] {
        for path in spellings(row) {
            let response = app.get(&path).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "GET {path}");
            response.assert_header_contains("content-type", "text/html");
        }
    }
}

#[laravel::test]
async fn a_form_over_the_field_limit_gets_a_413(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let auth = sign_in(&app, &user).await;
    let fields: Vec<String> = (1..=2_001).map(|id| format!("i={id}")).collect();
    let body = fields.join("&");

    for response in [
        app.post("/reader/api/0/edit-tag")
            .reader(&auth)
            .form_body(body.clone())
            .await,
        app.post("/accounts/ClientLogin").form_body(body.clone()).await,
    ] {
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    Ok(())
}

#[laravel::test]
async fn a_body_over_the_size_limit_gets_a_413_before_any_credential(app: Application) {
    let body = format!("Email={}", "x".repeat(3 * 1024 * 1024));

    let response = app.post("/accounts/ClientLogin").form_body(body).await;

    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[laravel::test]
async fn a_base_url_ending_in_a_slash_still_routes_without_a_redirect(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    let secret = app_passwords::issue(&user, "newsboat").await?;

    let login = app
        .post("//accounts/ClientLogin")
        .form_body(format!("Email=alice%40example.org&Passwd={secret}"))
        .await;
    let auth = auth_of(&login);

    app.get("//reader/api/0/token").reader(&auth).await.assert_ok();
    app.get("//reader/api/0/tag/list")
        .reader(&auth)
        .await
        .assert_ok()
        .assert_header("content-type", "application/json");
    assert_unauthorized(&app.get("//reader/api/0/token").await, "GET //reader/api/0/token");

    Ok(())
}

fn assert_unauthorized(response: &laravel::testing::TestResponse, request: &str) {
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{request}");
}

/// The ways a client may spell a path, all of which route alike: as is, after a base URL ending in `/`, with
/// one or two trailing slashes, and after a base URL ending in `/` with a trailing slash.
fn spellings(path: &str) -> [String; 5] {
    [
        path.to_owned(),
        format!("/{path}"),
        format!("{path}/"),
        format!("{path}//"),
        format!("/{path}/"),
    ]
}
