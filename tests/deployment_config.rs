use laravel::config::Env;
use laravel::config::logging::LogFormat;
use laravel::testing::prelude::*;

fn app_with_env(vars: &[(&str, &str)]) -> Application {
    app::configure()
        .replace_env(Env::from_iter(vars.iter().copied()))
        .create()
}

#[test]
fn production_logs_default_to_json() {
    assert_eq!(app_with_env(&[]).config().logging.format, LogFormat::Json);
    assert_eq!(
        app_with_env(&[("APP_ENV", "production")]).config().logging.format,
        LogFormat::Json
    );
}

#[test]
fn local_logs_default_to_text() {
    assert_eq!(
        app_with_env(&[("APP_ENV", "local")]).config().logging.format,
        LogFormat::Text
    );
}

#[test]
fn explicit_log_format_overrides_the_default() {
    assert_eq!(
        app_with_env(&[("APP_ENV", "production"), ("LOG_FORMAT", "text")])
            .config()
            .logging
            .format,
        LogFormat::Text
    );
}

#[test]
fn the_server_listens_on_the_port_the_platform_injects() {
    assert_eq!(app_with_env(&[("PORT", "18123")]).config().server.port, 18123);
}

#[test]
fn server_port_wins_over_the_platform_port() {
    assert_eq!(
        app_with_env(&[("PORT", "18123"), ("SERVER_PORT", "18124")])
            .config()
            .server
            .port,
        18124
    );
}

#[test]
fn an_invalid_platform_port_keeps_the_default() {
    assert_eq!(app_with_env(&[("PORT", "http")]).config().server.port, 8000);
}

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
