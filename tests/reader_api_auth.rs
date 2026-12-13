mod support;

use app::actions::app_passwords;
use app::models::{Feed, Folder, Subscription, User};
use laravel::db;
use laravel::http::Method;
use laravel::model::create;
use laravel::testing::prelude::*;
use support::{POLICY, ReaderRequest, assert_bad_request, auth_of, client_login, entries, item_refs, sign_in};

#[laravel::test]
async fn client_login_returns_sid_lsid_and_auth_lines(app: Application) -> laravel::Result<()> {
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
async fn client_login_without_email_or_password_is_a_bad_request(app: Application) {
    for path in spellings("/accounts/ClientLogin") {
        for body in ["Passwd=x", "Email=alice%40example.org", "Email=&Passwd="] {
            let response = app.post(&path).form_body(body).await;
            assert_bad_request(&response, &format!("POST {path} {body}"));
        }
    }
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
    .assert_bad_request();

    Ok(())
}

#[laravel::test]
async fn client_login_rejects_unknown_emails_wrong_secrets_and_the_browser_password(
    app: Application,
) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org", password: "browser password" }).await?;
    app_passwords::issue(&user, "phone").await?;

    for path in spellings("/accounts/ClientLogin") {
        for body in [
            "Email=alice%40example.org&Passwd=wrong",
            "Email=alice%40example.org&Passwd=browser%20password",
            "Email=nobody%40example.org&Passwd=wrong",
        ] {
            let response = app.post(&path).form_body(body).await;
            assert_unauthorized(&response, &format!("POST {path} {body}"));
        }
    }

    Ok(())
}

#[laravel::test]
async fn client_login_failures_are_rate_limited(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    let secret = app_passwords::issue(&user, "phone").await?;

    for _ in 0..10 {
        let response = app
            .post("/accounts/ClientLogin")
            .form_body("Email=alice%40example.org&Passwd=wrong")
            .await;
        assert_unauthorized(&response, "POST /accounts/ClientLogin");
    }

    for path in spellings("/accounts/ClientLogin") {
        let limited = app
            .post(&path)
            .form_body(format!("Email=alice%40example.org&Passwd={secret}"))
            .await;
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS, "POST {path}");
        limited
            .assert_header("content-type", "text/plain; charset=UTF-8")
            .assert_header("content-security-policy", POLICY)
            .assert_header_present("retry-after");
        assert_eq!(limited.text(), "Too Many Requests!", "POST {path}");
    }

    Ok(())
}

#[laravel::test]
async fn a_successful_login_clears_earlier_failures(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    let secret = app_passwords::issue(&user, "phone").await?;
    let attempt = async |passwd: &str| {
        app.post("/accounts/ClientLogin")
            .form_body(format!("Email=alice%40example.org&Passwd={passwd}"))
            .await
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
async fn the_google_login_header_is_parsed_permissively(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let auth = sign_in(&app, &user).await;

    for header in [
        format!("GoogleLogin auth={auth}"),
        format!("googlelogin \t AUTH={auth}"),
        format!("GOOGLELOGIN auth={auth} "),
    ] {
        app.get("/reader/api/0/token")
            .header("authorization", header)
            .await
            .assert_ok();
    }

    Ok(())
}

#[laravel::test]
async fn the_action_token_is_57_letters_and_digits_and_stable(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let auth = sign_in(&app, &user).await;
    let other = sign_in(&app, &user).await;

    let response = app.get("/reader/api/0/token").reader(&auth).await;
    response
        .assert_ok()
        .assert_header("content-type", "text/plain; charset=UTF-8");
    let body = response.text();
    let token = body.strip_suffix('\n').unwrap();

    assert_eq!(token.len(), 57);
    let (digest, padding) = token.split_at(40);
    assert!(digest.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    assert_eq!(padding, "Z".repeat(17));
    assert_eq!(app.post("/reader/api/0/token").reader(&auth).await.text(), body);
    assert_ne!(app.get("/reader/api/0/token").reader(&other).await.text(), body);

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
        (Method::POST, "/reader/api/0/nope"),
        (Method::GET, "/reader/api/0/edit-tag"),
        (Method::DELETE, "/reader/api/0/token"),
        (Method::GET, "/reader/api/1/token"),
    ] {
        for path in spellings(row) {
            let request = format!("{method} {path}");
            assert_unauthorized(&app.request(method.clone(), &path).await, &request);

            let response = app.request(method.clone(), &path).reader(&auth).await;
            assert_bad_request(&response, &request);
        }
    }

    for method in [Method::GET, Method::PUT] {
        for path in spellings("/accounts/ClientLogin") {
            for request in [
                app.request(method.clone(), &path),
                app.request(method.clone(), &path).reader(&auth),
            ] {
                assert_bad_request(&request.await, &format!("{method} {path}"));
            }
        }
    }

    Ok(())
}

#[laravel::test]
async fn a_failing_token_lookup_on_an_unknown_path_is_a_plain_server_error(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let auth = sign_in(&app, &user).await;
    db::query!("DROP TABLE app_passwords").statement().await?;

    let response = app.get("/reader/api/0/no-such-endpoint").reader(&auth).await;

    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    response
        .assert_header("content-type", "text/plain; charset=UTF-8")
        .assert_header("content-security-policy", POLICY);
    assert_eq!(response.text(), "Internal Server Error!");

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
async fn reader_api_responses_forbid_sniffing_and_rendering(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    let secret = app_passwords::issue(&user, "phone").await?;
    let auth = sign_in(&app, &user).await;

    let mut responses = vec![
        app.get("/reader/api/0/token").reader(&auth).await,
        app.get("/reader/api/0/token").await,
    ];
    for path in spellings("/accounts/ClientLogin") {
        let login = app
            .post(&path)
            .form_body(format!("Email=alice%40example.org&Passwd={secret}"))
            .await;
        auth_of(&login);
        responses.push(login);
        responses.push(app.post(&path).form_body("Passwd=x").await);
    }

    for response in responses {
        response
            .assert_header("x-content-type-options", "nosniff")
            .assert_header("content-security-policy", POLICY);
    }

    Ok(())
}

#[laravel::test]
async fn a_form_over_the_field_limit_gets_the_reader_api_413_not_html(app: Application) -> laravel::Result<()> {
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
        response
            .assert_header("content-type", "text/plain; charset=UTF-8")
            .assert_header("content-security-policy", POLICY)
            .assert_header("x-content-type-options", "nosniff");
        assert_eq!(response.text(), "Payload Too Large!");
    }

    Ok(())
}

#[laravel::test]
async fn a_body_over_the_size_limit_gets_the_reader_api_413_on_every_spelling(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let auth = sign_in(&app, &user).await;
    let opml = "x".repeat(10 * 1024 * 1024 + 1);
    let form = format!("i={}", "x".repeat(3 * 1024 * 1024));

    let mut requests = Vec::new();
    for path in spellings("/reader/api/0/subscription/import")
        .into_iter()
        .chain(["/reader/api/0//subscription/import".to_owned()])
    {
        requests.push((path, "text/xml", opml.clone()));
    }
    for path in spellings("/reader/api/0/edit-tag")
        .into_iter()
        .chain(spellings("/reader/api/0/no-such-route"))
        .chain(spellings("/accounts/ClientLogin"))
        .chain(["/reader//api/0/edit-tag".to_owned()])
    {
        requests.push((path, "application/x-www-form-urlencoded", form.clone()));
    }

    for (path, content_type, body) in requests {
        let response = app
            .post(&path)
            .reader(&auth)
            .header("content-type", content_type)
            .body(body)
            .await;
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE, "POST {path}");
        response
            .assert_header("content-type", "text/plain; charset=UTF-8")
            .assert_header("content-security-policy", POLICY)
            .assert_header("x-content-type-options", "nosniff");
        assert_eq!(response.text(), "Payload Too Large!", "POST {path}");
    }

    Ok(())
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
        .assert_header("content-type", "application/json; charset=UTF-8")
        .assert_header("content-security-policy", POLICY);
    assert_unauthorized(&app.get("//reader/api/0/token").await, "GET //reader/api/0/token");

    Ok(())
}

#[laravel::test]
async fn a_run_of_slashes_anywhere_in_a_path_routes_as_one_slash(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "alice@example.org" }).await?;
    let secret = app_passwords::issue(&user, "newsboat").await?;

    let login = app
        .post("/accounts//ClientLogin")
        .form_body(format!("Email=alice%40example.org&Passwd={secret}"))
        .await;
    let auth = auth_of(&login);

    for path in ["/reader//api/0/token", "///reader/api///0/token"] {
        app.get(path).reader(&auth).await.assert_ok();
        assert_unauthorized(&app.get(path).await, path);
    }
    app.get("/reader/api/0//tag/list")
        .reader(&auth)
        .await
        .assert_ok()
        .assert_header("content-type", "application/json; charset=UTF-8")
        .assert_header("content-security-policy", POLICY);
    let folder = create!(Folder {
        user: &user,
        name: "A//B"
    })
    .await?;
    let feed = Feed::factory().create().await?;
    create!(Subscription {
        user: &user,
        feed: &feed,
        folder: &folder
    })
    .await?;
    entries(&feed, 2).await;
    let ids = app
        .get("/reader/api/0//stream/items/ids?s=user/-/label/A//B")
        .reader(&auth)
        .await;
    assert_eq!(item_refs(&ids).len(), 2, "the query keeps its slashes");

    Ok(())
}

fn assert_unauthorized(response: &laravel::testing::TestResponse, request: &str) {
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{request}");
    response
        .assert_header("content-type", "text/plain; charset=UTF-8")
        .assert_header("content-security-policy", POLICY)
        .assert_header("google-bad-token", "true")
        .assert_header("x-reader-google-bad-token", "true");
    assert_eq!(response.text(), "Unauthorized!", "{request}");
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
