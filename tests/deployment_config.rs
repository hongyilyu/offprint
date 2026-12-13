mod support;

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use laravel::testing::prelude::*;
use support::ReaderRequest;

fn on_a_platform_port() -> Application {
    app::testing::configure()
        .with_envs([("PORT", "18123"), ("SERVER_PORT", "")])
        .create()
}

#[laravel::test(app = on_a_platform_port)]
async fn the_server_listens_on_the_port_the_platform_injects(app: Application) {
    assert_eq!(app.config().server.port, 18123);
}

fn on_a_platform_port_with_server_port() -> Application {
    app::testing::configure()
        .with_envs([("PORT", "18123"), ("SERVER_PORT", "18124")])
        .create()
}

#[laravel::test(app = on_a_platform_port_with_server_port)]
async fn server_port_wins_over_the_platform_port(app: Application) {
    assert_eq!(app.config().server.port, 18124);
}

fn on_a_platform_port_that_isnt_a_port() -> Application {
    app::testing::configure()
        .with_envs([("PORT", "http"), ("SERVER_PORT", "")])
        .create()
}

#[laravel::test(app = on_a_platform_port_that_isnt_a_port)]
async fn a_platform_port_that_isnt_a_port_keeps_the_default(app: Application) {
    assert_eq!(app.config().server.port, 8000);
}

/// Start the real binary from `/`, where there's no `.env`, with only `env` besides, as production unless
/// `env` sets `APP_ENV`, on a free port of 127.0.0.1 should it serve.
fn offprint(arguments: &[&str], env: &[(&str, &str)]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_offprint"))
        .args(arguments)
        .current_dir("/")
        .env_clear()
        .envs([
            ("APP_ENV", "production"),
            ("LOG_LEVEL", "off"),
            ("SERVER_HOST", "127.0.0.1"),
            ("SERVER_PORT", "0"),
        ])
        .envs(env.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn errors_of(mut process: Child) -> String {
    let mut errors = String::new();
    process.stderr.take().unwrap().read_to_string(&mut errors).unwrap();

    errors
}

/// Wait for `process` to exit, or kill it after ten seconds, as a server that started would never exit.
fn exit_of(mut process: Child, arguments: &[&str]) -> (ExitStatus, String) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = process.try_wait().unwrap() {
            return (status, errors_of(process));
        }
        if Instant::now() > deadline {
            process.kill().unwrap();
            panic!("`offprint {arguments:?}` is still running after ten seconds");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A key, a URL and a database every server needs, except in `local` and `testing`; the database is
/// unreachable, which `/up` never notices.
const SETTINGS: [(&str, &str); 3] = [
    ("APP_KEY", "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="),
    ("APP_URL", "https://reader.example.org"),
    ("DATABASE_URL", "postgres://offprint@127.0.0.1:1/offprint"),
];

#[test]
fn a_production_server_refuses_to_start_without_a_key_a_url_or_a_database() {
    for arguments in [&[][..], &["serve"], &["-q"], &["-q", "serve"], &["--port", "18432"]] {
        let (status, errors) = exit_of(offprint(arguments, &[]), arguments);

        assert!(!status.success(), "{arguments:?}");
        for variable in ["APP_KEY", "APP_URL", "DATABASE_URL"] {
            assert!(
                errors.contains(&format!("`{variable}` is required, but isn't set")),
                "{arguments:?}: {errors}"
            );
        }
    }
}

#[test]
fn every_environment_but_local_and_testing_needs_the_settings_to_serve() {
    for environment in ["staging", "prod", "Production", "preview"] {
        let (status, errors) = exit_of(offprint(&["serve"], &[("APP_ENV", environment)]), &["serve"]);

        assert!(!status.success(), "{environment}");
        assert!(
            errors.contains("`APP_URL` is required, but isn't set"),
            "{environment}: {errors}"
        );
    }
}

/// The framework's own advice, `cargo run -- key:generate`, works in neither the image nor on Railway.
#[test]
fn a_server_refuses_a_key_it_could_not_encrypt_with_says_how_to_make_one_and_never_prints_it() {
    // `openssl rand -base64 32` without the `base64:` prefix is 44 bytes, not 32...
    for (key, problem) in [
        ("s3cret", "it is 6 bytes and AES-256-CBC needs 32"),
        (
            "s3cretAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            "it is 44 bytes and AES-256-CBC needs 32",
        ),
        ("base64:s3cret*", "what follows `base64:` isn't valid base64"),
    ] {
        let arguments = ["serve"];
        let server = offprint(&arguments, &[("APP_KEY", key), SETTINGS[1], SETTINGS[2]]);
        let (status, errors) = exit_of(server, &arguments);

        assert!(!status.success(), "{key}");
        assert!(
            errors.contains(&format!("`APP_KEY` isn't a usable key, because {problem}.")),
            "{key}: {errors}"
        );
        assert!(
            errors.contains(
                r#"as `/app/offprint key:generate --show` or `echo "base64:$(openssl rand -base64 32)"` prints"#
            ),
            "{key}: {errors}"
        );
        assert!(!errors.contains("cargo run"), "{key}: {errors}");
        assert!(!errors.contains("s3cret"), "{errors}");
    }
}

#[test]
fn production_commands_run_without_a_key_a_url_or_a_database() {
    for arguments in [&["list"][..], &["-q", "list"], &["-n", "list"], &["--help"]] {
        let (status, errors) = exit_of(offprint(arguments, &[]), arguments);

        assert!(status.success(), "{arguments:?}: {errors}");
    }
}

/// `PORT` belongs to the platform, so a value that isn't a port, such as one exported for another tool,
/// leaves the default rather than stopping every command.
#[test]
fn commands_run_with_a_platform_port_that_isnt_a_port() {
    for port in ["abc", "0"] {
        let (status, errors) = exit_of(offprint(&["list"], &[("PORT", port), ("SERVER_PORT", "")]), &["list"]);

        assert!(status.success(), "PORT={port}: {errors}");
    }
}

#[test]
fn a_mistyped_trusted_proxy_stops_startup_with_the_other_configuration_problems() {
    let arguments = ["serve"];
    let server = offprint(
        &arguments,
        &[
            SETTINGS[0],
            SETTINGS[1],
            SETTINGS[2],
            ("TRUSTED_PROXIES", "10.0.0.0/8, railway"),
        ],
    );
    let (status, errors) = exit_of(server, &arguments);

    assert!(!status.success());
    assert!(errors.contains("the environment is invalid"), "{errors}");
    assert!(
        errors.contains("`TRUSTED_PROXIES` is set to `10.0.0.0/8, railway`, which is invalid"),
        "{errors}"
    );
    assert!(!errors.contains("panicked"), "{errors}");
}

#[test]
fn a_server_starts_with_its_settings_and_a_local_one_without_them() {
    for (environment, settings) in [
        ("production", &SETTINGS[..]),
        ("staging", &SETTINGS[..]),
        ("local", &SETTINGS[2..]),
    ] {
        let mut env = vec![("APP_ENV", environment)];
        env.extend_from_slice(settings);
        let mut server = offprint(&[], &env);

        let answer = address_of(&mut server).and_then(|address| up(&address).map_err(|error| error.to_string()));
        let _ = server.kill();
        server.wait().unwrap();

        assert!(
            answer.as_ref().is_ok_and(|answer| answer.starts_with("HTTP/1.1 200")),
            "{environment}: {answer:?}"
        );
    }
}

/// The address `server` reports once it listens on the free port it picked, or all it printed once it
/// exits or ten seconds pass. A port found free here and handed over could still be listening in a child
/// another test forked meanwhile, whose exec then resets a connection made to it...
fn address_of(server: &mut Child) -> Result<String, String> {
    let errors = BufReader::new(server.stderr.take().unwrap());
    let (sender, lines) = mpsc::channel();
    std::thread::spawn(move || {
        errors
            .lines()
            .map_while(Result::ok)
            .try_for_each(|line| sender.send(line))
    });

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut printed = Vec::new();
    while let Ok(line) = lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        if let Some((address, _)) = line
            .split_once("Server running at `http://")
            .and_then(|(_, rest)| rest.split_once('`'))
        {
            return Ok(address.to_owned());
        }
        printed.push(line);
    }

    Err(printed.join("\n"))
}

/// `GET /up` on `address`. It returns its errors, so the caller still kills the server after one.
fn up(address: &str) -> io::Result<String> {
    let mut connection = TcpStream::connect(address)?;
    connection.write_all(b"GET /up HTTP/1.1\r\nHost: reader.example.org\r\nConnection: close\r\n\r\n")?;
    let mut answer = String::new();
    connection.read_to_string(&mut answer)?;

    Ok(answer)
}

const FAILED_LOGIN: &str = "Email=alice%40example.org&Passwd=wrong";

async fn fail_to_sign_in_ten_times(app: &Application) {
    for _ in 0..10 {
        let response = app
            .post("/accounts/ClientLogin")
            .with_ip([10, 0, 0, 1])
            .header("x-forwarded-for", "203.0.113.7")
            .form_body(FAILED_LOGIN)
            .await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
}

fn behind_a_trusted_proxy() -> Application {
    app::testing::configure().with_env("TRUSTED_PROXIES", "*").create()
}

#[laravel::test(app = behind_a_trusted_proxy)]
async fn behind_a_trusted_proxy_sign_in_attempts_count_against_the_forwarded_client(app: Application) {
    fail_to_sign_in_ten_times(&app).await;

    let same_client = app
        .post("/accounts/ClientLogin")
        .with_ip([10, 0, 0, 1])
        .header("x-forwarded-for", "203.0.113.7")
        .form_body(FAILED_LOGIN)
        .await;
    let other_client = app
        .post("/accounts/ClientLogin")
        .with_ip([10, 0, 0, 1])
        .header("x-forwarded-for", "203.0.113.8")
        .form_body(FAILED_LOGIN)
        .await;

    assert_eq!(same_client.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(other_client.status(), StatusCode::UNAUTHORIZED);
}

fn behind_trusted_networks() -> Application {
    app::testing::configure()
        .with_env("TRUSTED_PROXIES", "10.0.0.0/8, 192.0.2.1")
        .create()
}

#[laravel::test(app = behind_trusted_networks)]
async fn only_the_listed_proxies_say_which_client_signs_in(app: Application) {
    fail_to_sign_in_ten_times(&app).await;

    let sign_in = |peer: [u8; 4], client: &'static str| {
        app.post("/accounts/ClientLogin")
            .with_ip(peer)
            .header("x-forwarded-for", client)
            .form_body(FAILED_LOGIN)
    };

    assert_eq!(
        sign_in([10, 0, 0, 1], "203.0.113.8").await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        sign_in([192, 0, 2, 1], "203.0.113.7").await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        sign_in([198, 51, 100, 1], "203.0.113.7").await.status(),
        StatusCode::UNAUTHORIZED
    );
}

#[laravel::test]
async fn without_trusted_proxies_a_forwarded_address_cannot_dodge_the_limit(app: Application) {
    fail_to_sign_in_ten_times(&app).await;

    let spoofed = app
        .post("/accounts/ClientLogin")
        .with_ip([10, 0, 0, 1])
        .header("x-forwarded-for", "203.0.113.8")
        .form_body(FAILED_LOGIN)
        .await;

    assert_eq!(spoofed.status(), StatusCode::TOO_MANY_REQUESTS);
}
