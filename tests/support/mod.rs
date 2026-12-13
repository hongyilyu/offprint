#![allow(dead_code)]

use app::actions::app_passwords;
use app::models::User;
use laravel::testing::TestRequest;
use laravel::testing::prelude::*;

pub const FORM: &str = "application/x-www-form-urlencoded";

/// Sign a native client in for the user through ClientLogin, returning the `Auth` token.
pub async fn sign_in(app: &Application, user: &User) -> String {
    let (_, secret) = app_passwords::issue(user, &format!("client {}", laravel::str::random(8)))
        .await
        .unwrap();

    let response = app
        .post("/accounts/ClientLogin")
        .header("content-type", FORM)
        .body(format!("Email={}&Passwd={secret}", user.email))
        .await;
    response.assert_ok();

    let body = response.text();
    body.lines()
        .find_map(|line| line.strip_prefix("Auth="))
        .unwrap()
        .to_owned()
}

/// Fetch the write token `T` for an auth token.
pub async fn action_token(app: &Application, auth: &str) -> String {
    let response = app
        .get("/reader/api/0/token")
        .header("authorization", google_login(auth))
        .await;
    response.assert_ok();

    response.text().trim_end_matches('\n').to_owned()
}

pub fn google_login(auth: &str) -> String {
    format!("GoogleLogin auth={auth}")
}

pub trait ReaderRequest: Sized {
    fn reader(self, auth: &str) -> Self;
    fn form_body(self, body: impl Into<String>) -> Self;
}

impl ReaderRequest for TestRequest {
    fn reader(self, auth: &str) -> Self {
        self.header("authorization", google_login(auth))
    }

    fn form_body(self, body: impl Into<String>) -> Self {
        self.header("content-type", FORM).body(body.into())
    }
}
