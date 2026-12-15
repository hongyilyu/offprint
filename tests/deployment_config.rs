mod support;

use laravel::testing::prelude::*;

fn failed_login(app: &Application, peer: [u8; 4], client: &str) -> laravel::testing::TestRequest {
    app.post("/app/login")
        .with_ip(peer)
        .header("x-forwarded-for", client)
        .json(json!({ "email": "alice@example.org", "password": "wrong" }))
}

/// Whether the sign-in form said the attempt was over the limit, rather than that the password was wrong.
fn limited(response: &laravel::testing::TestResponse) -> bool {
    assert_eq!(
        response.status(),
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        response.text()
    );

    response.json()["errors"]["email"][0] == "Too Many Attempts."
}

async fn fail_to_sign_in_five_times(app: &Application) {
    for _ in 0..5 {
        assert!(!limited(&failed_login(app, [10, 0, 0, 1], "203.0.113.7").await));
    }
}

fn behind_a_trusted_proxy() -> Application {
    app::testing::configure().with_env("TRUSTED_PROXIES", "*").create()
}

#[laravel::test(app = behind_a_trusted_proxy)]
async fn behind_a_trusted_proxy_sign_in_attempts_count_against_the_forwarded_client(app: Application) {
    fail_to_sign_in_five_times(&app).await;

    let same_client = failed_login(&app, [10, 0, 0, 1], "203.0.113.7").await;
    let other_client = failed_login(&app, [10, 0, 0, 1], "203.0.113.8").await;

    assert!(limited(&same_client));
    assert!(!limited(&other_client));
}

fn behind_trusted_networks() -> Application {
    app::testing::configure()
        .with_env("TRUSTED_PROXIES", "10.0.0.0/8, 192.0.2.1")
        .create()
}

#[laravel::test(app = behind_trusted_networks)]
async fn only_the_listed_proxies_say_which_client_signs_in(app: Application) {
    fail_to_sign_in_five_times(&app).await;

    assert!(!limited(&failed_login(&app, [10, 0, 0, 1], "203.0.113.8").await));
    assert!(limited(&failed_login(&app, [192, 0, 2, 1], "203.0.113.7").await));
    assert!(!limited(&failed_login(&app, [198, 51, 100, 1], "203.0.113.7").await));
}

#[laravel::test]
async fn without_trusted_proxies_a_forwarded_address_cannot_dodge_the_limit(app: Application) {
    fail_to_sign_in_five_times(&app).await;

    let spoofed = failed_login(&app, [10, 0, 0, 1], "203.0.113.8").await;

    assert!(limited(&spoofed));
}
