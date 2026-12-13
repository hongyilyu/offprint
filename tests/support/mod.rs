#![allow(dead_code)]

use std::ffi::OsStr;
use std::io::Write;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;

use app::actions::app_passwords;
use app::actions::feeds::child;
use app::models::{Entry, Feed, Folder, Subscription, User};
use laravel::db;
use laravel::model::create;
use laravel::process::{self, FakeResult, Invocation, ProcessFake};
use laravel::testing::prelude::*;
use laravel::testing::{TestRequest, TestResponse};
use serde_json::Value;

pub const FORM: &str = "application/x-www-form-urlencoded";
pub const READING_LIST: &str = "user/-/state/com.google/reading-list";
pub const READ: &str = "user/-/state/com.google/read";
pub const STARRED: &str = "user/-/state/com.google/starred";
/// The content security policy on every Reader API answer.
pub const POLICY: &str = "default-src 'none'; frame-ancestors 'none'; sandbox";

/// A feed body from tests/fixtures/feeds.
pub fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/feeds/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// Assert the exact `OK` text body Newsboat needs.
pub fn assert_ok_body(response: &TestResponse) {
    response
        .assert_ok()
        .assert_header("content-type", "text/plain; charset=UTF-8");
    assert_eq!(response.text().as_bytes(), b"OK");
}

/// Assert the Reader API's plain-text 400, with the policy every Reader API answer carries.
pub fn assert_bad_request(response: &TestResponse, request: &str) {
    assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{request}");
    response
        .assert_header("content-type", "text/plain; charset=UTF-8")
        .assert_header("content-security-policy", POLICY);
    assert_eq!(response.text(), "Bad Request!", "{request}");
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
        response
            .assert_ok()
            .assert_header("content-type", "application/json; charset=UTF-8");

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
            .filter(|tag| tag["type"] == "folder")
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

/// How one run of the real `offprint feeds:parse` went.
#[derive(Debug)]
pub struct ParserRun {
    pub input: Vec<u8>,
    pub status: ExitStatus,
    pub output: Vec<u8>,
    pub errors: Vec<u8>,
    /// The child's own peak RSS, from its `VmHWM`. `wait4`'s maximum RSS can't stand in: a forked
    /// child's starts at its parent's RSS.
    pub peak_rss_bytes: u64,
}

impl ParserRun {
    /// The stored feed URL, the first line of the input.
    pub fn feed_url(&self) -> String {
        let line = self.input.split(|byte| *byte == b'\n').next().unwrap_or_default();

        String::from_utf8_lossy(line).into_owned()
    }
}

/// The environment the poller gives a parser child, and nothing else.
pub const PARSER_ENV: [(&str, &str); 2] = [("MIMALLOC_ARENA_RESERVE", "0"), ("LOG_LEVEL", "off")];

/// Fake the feed parser child with runs of the real `offprint` binary, made from `/` with
/// `PARSER_ENV` on each input before the poll: a run can take seconds, longer than the test
/// database's one connection lets a query wait (5 s), so it can't happen inside the poll. The fake
/// answers the poller with the run made on exactly the input it sent, to a child started as the runs
/// were.
pub fn binary_parser(inputs: impl IntoIterator<Item = Vec<u8>>) -> (ProcessFake, Arc<Vec<ParserRun>>) {
    let inputs: Vec<Vec<u8>> = inputs.into_iter().collect();
    let runs: Arc<Vec<ParserRun>> = Arc::new(std::thread::scope(|scope| {
        let running: Vec<_> = inputs
            .into_iter()
            .map(|input| scope.spawn(|| run_parser(Path::new("/"), &PARSER_ENV, input)))
            .collect();
        running.into_iter().map(|run| run.join().unwrap()).collect()
    }));
    let answers = Arc::clone(&runs);
    let fake = process::fake().with("* feeds:parse", move |child: &Invocation| {
        assert!(
            !child.inherits_env(),
            "a parser child must not see the server's environment"
        );
        assert_eq!(child.path(), Path::new("/"));
        for (name, value) in PARSER_ENV {
            assert_eq!(child.env(name).and_then(OsStr::to_str), Some(value), "{name}");
        }
        let input = child.input().unwrap_or_default();
        let run = answers
            .iter()
            .find(|run| run.input == input)
            .expect("the poller sent a parser child an input no run was made for");

        faked(run)
    });

    (fake, runs)
}

/// Run the real binary's `feeds:parse` in `dir` with only `env`, writing `input` to it.
pub fn run_parser(dir: &Path, env: &[(&str, &str)], input: Vec<u8>) -> ParserRun {
    let mut child = Command::new(env!("CARGO_BIN_EXE_offprint"))
        .arg("feeds:parse")
        .current_dir(dir)
        .env_clear()
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let mut stdin = child.stdin.take().unwrap();
    let written = input.clone();

    let writer = std::thread::spawn(move || {
        // A child that dies at its limit stops reading, which isn't the test's failure.
        let _ = stdin.write_all(&written);
    });
    let sampler = std::thread::spawn(move || peak_rss(pid));
    let finished = child.wait_with_output().unwrap();
    writer.join().unwrap();

    ParserRun {
        input,
        status: finished.status,
        output: finished.stdout,
        errors: finished.stderr,
        peak_rss_bytes: sampler.join().unwrap(),
    }
}

/// The highest `VmHWM` a process reports before its memory is gone, polled every half millisecond.
fn peak_rss(pid: u32) -> u64 {
    let mut peak = 0;
    loop {
        let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) else {
            return peak;
        };
        let Some(kib) = status
            .lines()
            .find_map(|line| line.strip_prefix("VmHWM:"))
            .and_then(|kib| kib.trim().strip_suffix("kB")?.trim().parse::<u64>().ok())
        else {
            return peak;
        };
        peak = peak.max(kib * 1024);
        std::thread::sleep(Duration::from_micros(500));
    }
}

/// A run as the poller would have seen it, with a signal as a shell reports it, 128 plus its number.
fn faked(run: &ParserRun) -> FakeResult {
    let code = run
        .status
        .code()
        .unwrap_or_else(|| 128 + run.status.signal().unwrap_or_default());

    process::result()
        .output(run.output.clone())
        .error_output(run.errors.clone())
        .exit_code(code)
}
