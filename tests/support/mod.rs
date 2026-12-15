#![allow(dead_code)]

use app::actions::app_passwords;
use app::actions::feeds::parse::{ParsedFeed, parse};
use app::actions::feeds::{self, child};
use app::models::{Entry, Feed, Folder, Subscription, User};
use laravel::db;
use laravel::model::create;
use laravel::process::{self, Invocation, ProcessFake};
use laravel::testing::prelude::*;
use laravel::testing::{TestRequest, TestResponse};
use laravel::time::Timestamp;
use serde_json::Value;
use url::Url;

pub const FORM: &str = "application/x-www-form-urlencoded";
pub const READING_LIST: &str = "user/-/state/com.google/reading-list";
pub const READ: &str = "user/-/state/com.google/read";
pub const STARRED: &str = "user/-/state/com.google/starred";

/// A feed body from tests/fixtures/feeds.
pub fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/feeds/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// The parser's clock in the parse tests.
pub fn now() -> Timestamp {
    "2026-12-13T12:00:00Z".parse().unwrap()
}

/// A fixture feed as the parse child would read it from `url`.
pub fn parsed(name: &str, url: &str) -> ParsedFeed {
    parsed_body(&fixture(name), url)
}

pub fn parsed_body(body: &str, url: &str) -> ParsedFeed {
    let url = Url::parse(url).unwrap();

    parse(body.as_bytes(), None, &url, &url, now()).unwrap()
}

/// Assert the exact `OK` text body Newsboat needs.
pub fn assert_ok_body(response: &TestResponse) {
    response
        .assert_ok()
        .assert_header("content-type", "text/plain; charset=UTF-8");
    assert_eq!(response.text().as_bytes(), b"OK");
}

/// Assert the Reader API's 400, naming the request that got another answer.
pub fn assert_bad_request(response: &TestResponse, request: &str) {
    assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{request}");
}

/// Sign a native client in for the user through ClientLogin with a new app password, returning the `Auth` token.
pub async fn sign_in(app: &Application, user: &User) -> String {
    let secret = app_passwords::issue(user, &format!("client {}", laravel::str::random(8)))
        .await
        .unwrap();

    client_login(app, format!("Email={}&Passwd={secret}", user.email)).await
}

/// Post a ClientLogin form body, returning the `Auth` token from the exact success body.
pub async fn client_login(app: &Application, body: impl Into<String>) -> String {
    let response = app
        .post("/accounts/ClientLogin")
        .header("content-type", FORM)
        .body(body.into())
        .await;

    auth_of(&response)
}

/// The `Auth` token of a successful ClientLogin, whose body must be exactly `Auth=<a>\n`.
pub fn auth_of(response: &TestResponse) -> String {
    response.assert_ok();
    let body = response.text();

    body.strip_prefix("Auth=")
        .unwrap()
        .strip_suffix('\n')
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

#[derive(Debug, PartialEq, Eq, db::FromRow)]
pub struct State {
    pub is_read: bool,
    pub is_starred: bool,
}

/// The read and starred state stored for the account's entry, if any.
pub async fn state(user: &User, entry: &Entry) -> Option<State> {
    db::query!("SELECT is_read, is_starred FROM entry_states WHERE user_id = {user.id} AND entry_id = {entry.id}")
        .select_one_as()
        .await
        .unwrap()
}

/// Alice reads "Example Blog" in folder Tech, with items 1-5
/// crawled at the same instant, item 3 read and item 5 starred, plus an empty folder; Bob has a
/// feed of his own with three items.
pub struct Library {
    pub alice: User,
    pub bob: User,
    pub blog: Feed,
    pub items: Vec<Entry>,
    pub bob_feed: Feed,
    pub bob_items: Vec<Entry>,
}

pub async fn library() -> Library {
    let alice = create!(User::factory() { name: "Alice", email: "alice@example.org" })
        .await
        .unwrap();
    let bob = create!(User::factory() { name: "Bob", email: "bob@example.org" })
        .await
        .unwrap();
    let tech = create!(Folder {
        user: &alice,
        name: "Tech"
    })
    .await
    .unwrap();
    create!(Folder {
        user: &alice,
        name: "Empty"
    })
    .await
    .unwrap();
    let blog = create!(Feed::factory() {
        url: "https://example.org/feed.xml",
        title: "Example Blog",
        site_url: "https://example.org/",
    })
    .await
    .unwrap();
    create!(Subscription {
        user: &alice,
        feed: &blog,
        folder: &tech
    })
    .await
    .unwrap();
    let items = entries(&blog, 5).await;
    set_state(&alice, &items[2], Some(true), None).await;
    set_state(&alice, &items[4], None, Some(true)).await;

    let bob_feed = Feed::factory().create().await.unwrap();
    create!(Subscription {
        user: &bob,
        feed: &bob_feed
    })
    .await
    .unwrap();
    let bob_items = entries(&bob_feed, 3).await;

    Library {
        alice,
        bob,
        blog,
        items,
        bob_feed,
        bob_items,
    }
}

/// Entries of a feed that all arrived at the same instant, oldest id first.
pub async fn entries(feed: &Feed, count: usize) -> Vec<Entry> {
    let now = laravel::now();

    Entry::factory()
        .for_(Entry::feed, feed)
        .count(count)
        .sequence(move |entry, _, index| {
            entry
                .first_seen_at(now.clone())
                .title(format!("Item {}", index + 1))
                .url(format!("https://example.org/posts/{}", index + 1))
        })
        .create()
        .await
        .unwrap()
}

/// Write an account's state for an entry directly, leaving a field unchanged when it's `None`.
pub async fn set_state(user: &User, entry: &Entry, read: Option<bool>, starred: Option<bool>) {
    let now = laravel::now().timestamp();

    db::query!(
        "INSERT INTO entry_states (user_id, entry_id, is_read, is_starred, updated_at)
         VALUES ({user.id}, {entry.id}, COALESCE({read}::boolean, false), COALESCE({starred}::boolean, false), {now})
         ON CONFLICT (user_id, entry_id) DO UPDATE SET
             is_read = COALESCE({read}::boolean, entry_states.is_read),
             is_starred = COALESCE({starred}::boolean, entry_states.is_starred),
             updated_at = {now}"
    )
    .insert()
    .await
    .unwrap();
}

pub fn ids<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Vec<String> {
    entries.into_iter().map(|entry| entry.id.to_string()).collect()
}

pub fn long_id(id: i64) -> String {
    format!("tag:google.com,2005:reader/item/{id:016x}")
}

/// The ids of a stream/contents or items/contents `items` array, in order.
pub fn item_ids(items: &Value) -> Vec<String> {
    items
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect()
}

pub fn item_refs(response: &TestResponse) -> Vec<String> {
    response.json()["itemRefs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect()
}

/// A signed-in native client that sends its write token `T` with every write.
pub struct Client<'a> {
    app: &'a Application,
    pub auth: String,
    t: String,
}

impl<'a> Client<'a> {
    pub async fn new(app: &'a Application, user: &User) -> Self {
        let auth = sign_in(app, user).await;
        let t = action_token(app, &auth).await;

        Self { app, auth, t }
    }

    pub async fn post(&self, path: &str, body: impl AsRef<str>) -> TestResponse {
        self.app
            .post(format!("/reader/api/0/{path}"))
            .reader(&self.auth)
            .form_body(format!("T={}&{}", self.t, body.as_ref()))
            .await
    }

    pub async fn quickadd(&self, encoded_url: &str) -> Value {
        let response = self
            .post("subscription/quickadd", format!("quickadd={encoded_url}"))
            .await;
        response.assert_ok().assert_header("content-type", "application/json");

        response.json()
    }

    pub async fn subscriptions(&self) -> Value {
        let response = self
            .app
            .get("/reader/api/0/subscription/list?output=json")
            .reader(&self.auth)
            .await;
        response.assert_ok();

        response.json()["subscriptions"].clone()
    }

    pub async fn folders(&self) -> Vec<String> {
        let response = self
            .app
            .get("/reader/api/0/tag/list?output=json")
            .reader(&self.auth)
            .await;

        response.json()["tags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tag| tag["id"].as_str().unwrap().to_owned())
            .collect()
    }

    pub async fn subscription(&self, stream: &str) -> Option<Value> {
        self.subscriptions()
            .await
            .as_array()
            .unwrap()
            .iter()
            .find(|subscription| subscription["id"] == stream)
            .cloned()
    }
}

/// Fake the feed parser child with the answer it would give, worked out in this process from the
/// input the poller sent it.
pub fn parser() -> ProcessFake {
    process::fake().with("* feeds:parse", |child: &Invocation| {
        match child::answer(child.input().unwrap_or_default()) {
            Ok(json) => process::result().output(json),
            Err(reason) => process::result().error_output(reason).exit_code(1),
        }
    })
}

/// An RSS 2.0 body with one item per `(guid, title)`.
pub fn rss(items: &[(&str, &str)]) -> String {
    let items: String = items
        .iter()
        .map(|(guid, title)| {
            format!("<item><guid>{guid}</guid><title>{title}</title><description>{title}</description></item>")
        })
        .collect();

    format!(
        r#"<rss version="2.0"><channel><title>Fixture</title><link>https://blog.example.org/</link>{items}</channel></rss>"#
    )
}

/// A feed that was due an hour ago, and its one subscriber.
pub async fn due_feed(url: &str) -> (Feed, User) {
    let feed = create!(Feed::factory() {
        url: url,
        next_fetch_at: laravel::now().timestamp() - 1.hour(),
    })
    .await
    .unwrap();
    let user = User::factory().create().await.unwrap();
    create!(Subscription {
        user: &user,
        feed: &feed
    })
    .await
    .unwrap();

    (feed, user)
}

/// A feed's stored entries, lowest id first.
pub async fn entries_of(feed: &Feed) -> Vec<Entry> {
    Entry::query()
        .filter(Entry::feed_id.eq(feed.id))
        .order_by(Entry::id)
        .get()
        .await
        .unwrap()
}

pub async fn reload(feed: &Feed) -> Feed {
    Feed::find(feed.id).await.unwrap().unwrap()
}

/// Poll once: how many feeds the poll refreshed, or `None` when another poller holds the lock.
pub async fn refresh() -> Option<usize> {
    feeds::refresh_due_feeds()
        .await
        .unwrap()
        .map(|refreshed| refreshed.len())
}

/// Sign the browser in on the sign-in page, returning the response whose cookies carry the session.
pub async fn browser_sign_in(app: &Application, email: &str, password: &str) -> TestResponse {
    let response = inertia_form(app.post("/app/login"), json!({ "email": email, "password": password })).await;
    response.assert_redirect_to("/app");

    response
}

/// A form's submission as Inertia's client sends it: JSON, from a page that takes HTML or a page object.
pub fn inertia_form(request: TestRequest, body: Value) -> TestRequest {
    request
        .json(body)
        .header("accept", "text/html, application/xhtml+xml")
        .header("x-requested-with", "XMLHttpRequest")
        .header("x-inertia", "true")
}

/// A visit as Inertia's client makes it, from a page of the build `version`.
pub fn visit(app: &Application, path: &str, version: &str) -> TestRequest {
    app.get(path)
        .header("x-inertia", "true")
        .header("x-inertia-version", version)
        .header("x-requested-with", "XMLHttpRequest")
}

/// Assert the reader's write was refused back to its page, with `message` beside `field`.
pub fn assert_refused(response: &TestResponse, field: &str, message: &str) {
    response
        .assert_redirect_back_with_errors(&[field])
        .assert_invalid_messages(&[(field, message)]);
}

/// The `X-XSRF-TOKEN` value for the session a response belongs to: its `XSRF-TOKEN` cookie, percent-decoded,
/// as Inertia reads it.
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
