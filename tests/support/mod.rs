#![allow(dead_code)]

use app::actions::app_passwords;
use app::models::{Entry, Feed, Folder, Subscription, User};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::testing::{TestRequest, TestResponse};
use serde_json::Value;

pub const FORM: &str = "application/x-www-form-urlencoded";
pub const READING_LIST: &str = "user/-/state/com.google/reading-list";
pub const READ: &str = "user/-/state/com.google/read";
pub const STARRED: &str = "user/-/state/com.google/starred";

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

/// The `Auth` token of a successful ClientLogin, whose body must be exactly `SID=<a>\nLSID=null\nAuth=<a>\n`.
pub fn auth_of(response: &TestResponse) -> String {
    response.assert_ok();
    let body = response.text();
    let auth = body
        .strip_prefix("SID=")
        .unwrap()
        .split('\n')
        .next()
        .unwrap()
        .to_owned();
    assert_eq!(body, format!("SID={auth}\nLSID=null\nAuth={auth}\n"));

    auth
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
