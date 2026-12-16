#![allow(dead_code)]

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use app::actions::app_passwords;
use app::actions::feeds::icons::image::Icon;
use app::actions::feeds::parse::{ParsedFeed, parse};
use app::actions::feeds::{self, child};
use app::models::{Entry, Feed, Folder, Subscription, User};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, ImageFormat, Rgba, RgbaImage};
use laravel::db;
use laravel::model::create;
use laravel::process::{self, FakeResult, Invocation, ProcessFake};
use laravel::testing::prelude::*;
use laravel::testing::{TestRequest, TestResponse};
use laravel::time::Timestamp;
use serde_json::Value;
use url::Url;

pub const READING_LIST: &str = "user/-/state/com.google/reading-list";
pub const READ: &str = "user/-/state/com.google/read";
pub const STARRED: &str = "user/-/state/com.google/starred";

/// The log lines at `level` or above written on this thread while this lives.
pub struct Logged {
    written: Arc<Mutex<Vec<u8>>>,
    _second: tracing::Dispatch,
    _logging: tracing::subscriber::DefaultGuard,
}

impl Logged {
    pub fn text(&self) -> String {
        String::from_utf8(self.written.lock().unwrap().clone()).unwrap()
    }
}

pub fn logged(level: tracing::Level) -> Logged {
    let written = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&written);
    let logger = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(level)
        .with_writer(move || Sink(Arc::clone(&sink)))
        .finish();

    Logged {
        written,
        // While one subscriber exists, tracing caches a log line's interest from the subscriber of the
        // thread that reaches it first, so a test beside this one would turn the line off here too. A
        // second one makes tracing ask every subscriber.
        _second: tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()),
        _logging: tracing::subscriber::set_default(logger),
    }
}

struct Sink(Arc<Mutex<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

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

    parse(body.as_bytes(), &url, now()).unwrap()
}

/// Assert the exact `OK` body Newsboat needs.
pub fn assert_ok_body(response: &TestResponse) {
    response.assert_ok();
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
    let response = app.post("/accounts/ClientLogin").form_body(body).await;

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
    let response = app.get("/reader/api/0/token").reader(auth).await;
    response.assert_ok();

    response.text().trim_end_matches('\n').to_owned()
}

pub trait ReaderRequest: Sized {
    fn reader(self, auth: &str) -> Self;
    fn form_body(self, body: impl Into<String>) -> Self;
}

impl ReaderRequest for TestRequest {
    fn reader(self, auth: &str) -> Self {
        self.header("authorization", format!("GoogleLogin auth={auth}"))
    }

    fn form_body(self, body: impl Into<String>) -> Self {
        self.header("content-type", "application/x-www-form-urlencoded")
            .body(body.into())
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
    let alice = create!(User::factory() { email: "alice@example.org" }).await.unwrap();
    let bob = create!(User::factory() { email: "bob@example.org" }).await.unwrap();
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
    db::query!(
        "INSERT INTO entry_states (user_id, entry_id, is_read, is_starred)
         VALUES ({user.id}, {entry.id}, COALESCE({read}::boolean, false), COALESCE({starred}::boolean, false))
         ON CONFLICT (user_id, entry_id) DO UPDATE SET
             is_read = COALESCE({read}::boolean, entry_states.is_read),
             is_starred = COALESCE({starred}::boolean, entry_states.is_starred)"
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

/// Fake the icon reader child with the answer it would give, worked out in this process from the
/// input the icon tick sent it.
pub fn icon_reader() -> ProcessFake {
    process::fake().with("* feeds:icon", icon_reader_answer)
}

/// What the icon reader child would answer to the input `child` was sent.
pub fn icon_reader_answer(child: &Invocation) -> FakeResult {
    match child::icon_answer(child.input().unwrap_or_default()) {
        Ok(answer) => process::result().output(answer),
        Err(reason) => process::result().error_output(reason).exit_code(1),
    }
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

/// Store `png` as the feed's icon, as an icon check does.
pub async fn store_icon(feed: &Feed, png: &[u8]) {
    db::query!("INSERT INTO feed_icons (feed_id, png) VALUES ({feed.id}, {png})")
        .insert()
        .await
        .unwrap();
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

/// Assert a form submission was refused back to its page, with `message` beside `field`.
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

/// A size `/proc/<pid>/status` lists in kB, such as `VmData`, in bytes.
fn status_bytes(pid: u32, field: &str) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let kib = status
        .lines()
        .find_map(|line| line.strip_prefix(field)?.strip_prefix(':'))?;

    Some(kib.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()? * 1024)
}

/// The highest `VmHWM` a process reports before its memory is gone, polled every half millisecond.
pub fn peak_rss(pid: u32) -> u64 {
    let mut peak = 0;
    while let Some(rss) = status_bytes(pid, "VmHWM") {
        peak = peak.max(rss);
        std::thread::sleep(Duration::from_micros(500));
    }

    peak
}

/// A soft and hard limit as `/proc/<pid>/limits` lists them, such as `["10", "11"]` for `Max cpu time`.
pub fn limit(limits: &str, name: &str) -> Vec<String> {
    limits
        .lines()
        .find_map(|line| line.strip_prefix(name))
        .map_or_else(Vec::new, |values| {
            values.split_whitespace().take(2).map(str::to_owned).collect()
        })
}

pub fn stop(mut child: Child) {
    let _ = child.kill();
    child.wait().unwrap();
}

/// The environment the server gives a child, and nothing else.
pub const CHILD_ENV: [(&str, &str); 1] = [("LOG_LEVEL", "off")];
/// How long a run of the real binary may go on before the test kills it and fails: far past either
/// child's CPU limit, so only a child that waits without spending CPU gets there.
const RUN_DEADLINE: Duration = Duration::from_secs(60);

/// How one run of the real binary's hidden command went.
#[derive(Debug)]
pub struct ChildRun {
    pub input: Vec<u8>,
    pub status: ExitStatus,
    pub output: Vec<u8>,
    pub errors: Vec<u8>,
    pub elapsed: Duration,
    /// The child's own peak RSS, from its `VmHWM`. `wait4`'s maximum RSS can't stand in: a forked
    /// child's starts at its parent's RSS.
    pub peak_rss_bytes: u64,
}

/// Run `command` of `program`, a build of offprint, from `/` with only `CHILD_ENV`, writing `input` to
/// it. A child still running after `RUN_DEADLINE` is killed and reaped, and the test fails.
pub fn run_child(program: impl AsRef<OsStr>, command: &str, input: Vec<u8>) -> ChildRun {
    let started = Instant::now();
    let mut child = Command::new(program)
        .arg(command)
        .current_dir("/")
        .env_clear()
        .envs(CHILD_ENV)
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
    let output = read_all(child.stdout.take().unwrap());
    let errors = read_all(child.stderr.take().unwrap());
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > RUN_DEADLINE {
            stop(child);
            panic!("{command} ran for more than {RUN_DEADLINE:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let elapsed = started.elapsed();
    writer.join().unwrap();

    ChildRun {
        input,
        status,
        output: output.join().unwrap(),
        errors: errors.join().unwrap(),
        elapsed,
        peak_rss_bytes: sampler.join().unwrap(),
    }
}

fn read_all(mut pipe: impl Read + Send + 'static) -> JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes).unwrap();
        bytes
    })
}

/// A run as the server would have seen it, with a signal as a shell reports it, 128 plus its number.
pub fn faked(run: &ChildRun) -> FakeResult {
    let code = run
        .status
        .code()
        .unwrap_or_else(|| 128 + run.status.signal().expect("a run with no exit code ended by a signal"));

    process::result()
        .output(run.output.clone())
        .error_output(run.errors.clone())
        .exit_code(code)
}

/// The real binary's `command`, started as the server starts it, waiting for its input.
pub fn waiting_child(command: &str) -> Child {
    Command::new(env!("CARGO_BIN_EXE_offprint"))
        .arg(command)
        .current_dir("/")
        .env_clear()
        .envs(CHILD_ENV)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

/// Asserts that the real binary's `command`, waiting for its input, lists every `expected` soft and hard
/// limit within 10 s, and that its data limit then lets it map `budget` bytes more than it maps, within
/// 1 MiB. What a child maps at its start grows with the host's CPUs, so only that difference says what
/// budget it gave itself.
pub fn assert_limits(command: &str, expected: &[(&str, [&str; 2])], budget: u64) {
    let child = waiting_child(command);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut limits = String::new();
    while Instant::now() < deadline && !expected.iter().all(|(name, values)| limit(&limits, name) == values) {
        limits = std::fs::read_to_string(format!("/proc/{}/limits", child.id())).unwrap_or_default();
        std::thread::sleep(Duration::from_millis(10));
    }
    let mapped = status_bytes(child.id(), "VmData");
    stop(child);

    for (name, values) in expected {
        assert_eq!(limit(&limits, name), values, "{limits}");
    }
    let data = limit(&limits, "Max data size");
    let (Some(mapped), [soft, hard]) = (mapped, data.as_slice()) else {
        panic!("{command} lists no data limit or no VmData: {limits}");
    };
    assert_eq!(soft, hard, "{limits}");
    let Ok(allowed) = soft.parse::<u64>() else {
        panic!("{command} set no data limit: {limits}");
    };
    let more = allowed.saturating_sub(mapped);
    assert!(
        more.abs_diff(budget) <= 1 << 20,
        "{command} may map {more} bytes more than it maps once started, not {budget}: {limits}"
    );
}

/// An opaque image whose every pixel differs from its neighbours, so a resampled copy can't pass for it.
pub fn opaque(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        Rgba([(x * 7) as u8, (y * 11) as u8, ((x + y) * 5) as u8, 255])
    })
}

/// An image as an 8-bit RGBA PNG.
pub fn png(image: &RgbaImage) -> Vec<u8> {
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(image.as_raw(), image.width(), image.height(), ExtendedColorType::Rgba8)
        .unwrap();

    png
}

/// An image as a JPEG, which drops its alpha.
pub fn jpeg(image: &RgbaImage) -> Vec<u8> {
    let mut jpeg = Vec::new();
    JpegEncoder::new(&mut jpeg)
        .encode_image(&DynamicImage::ImageRgba8(image.clone()).to_rgb8())
        .unwrap();

    jpeg
}

/// An icon's PNG, decoded, asserting it's 8-bit RGBA.
pub fn pixels(icon: &Icon) -> RgbaImage {
    match image::load_from_memory_with_format(&icon.png, ImageFormat::Png).unwrap() {
        DynamicImage::ImageRgba8(pixels) => pixels,
        other => panic!("the icon is {:?}, not 8-bit RGBA", other.color()),
    }
}

/// An image as the classic `favicon.ico` holds one: a 32-bit bitmap, bottom row first, and an empty
/// AND mask.
pub fn bmp_ico(image: &RgbaImage) -> Vec<u8> {
    let (width, height) = image.dimensions();
    let mut bitmap = Vec::new();
    for value in [40, width, 2 * height] {
        bitmap.extend(value.to_le_bytes());
    }
    bitmap.extend([1, 0, 32, 0]);
    bitmap.extend([0; 24]);
    for y in (0..height).rev() {
        for x in 0..width {
            let [red, green, blue, alpha] = image.get_pixel(x, y).0;
            bitmap.extend([blue, green, red, alpha]);
        }
    }
    bitmap.resize(bitmap.len() + (width.div_ceil(32) * 4 * height) as usize, 0);

    ico_of(width, height, &bitmap)
}

/// An ICO file of one `width` by `height` entry holding `image`, a bitmap or a PNG.
pub fn ico_of(width: u32, height: u32, image: &[u8]) -> Vec<u8> {
    let mut ico = vec![0, 0, 1, 0, 1, 0, width as u8, height as u8, 0, 0, 1, 0, 32, 0];
    ico.extend((image.len() as u32).to_le_bytes());
    ico.extend(22_u32.to_le_bytes());
    ico.extend(image);

    ico
}

/// A PNG chunk of type `kind` holding `data`.
pub fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
    chunk.extend(kind);
    chunk.extend(data);
    let mut crc = !0_u32;
    for &byte in &chunk[4..] {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    chunk.extend((!crc).to_be_bytes());

    chunk
}

/// A PNG whose header declares an RGBA image `side` px square, with `idat` as its compressed pixels.
pub fn png_declaring(side: u32, idat: &[u8]) -> Vec<u8> {
    let mut header = [side.to_be_bytes(), side.to_be_bytes()].concat();
    header.extend([8, 6, 0, 0, 0]);

    [
        b"\x89PNG\r\n\x1a\n".to_vec(),
        png_chunk(b"IHDR", &header),
        png_chunk(b"IDAT", idat),
        png_chunk(b"IEND", &[]),
    ]
    .concat()
}

/// A PNG of a fully transparent RGBA image `side` px square, as runs of zeros.
pub fn blank_png(side: u32) -> Vec<u8> {
    let side_bytes = side as usize;

    png_declaring(side, &zlib_zeros((1 + side_bytes * 4) * side_bytes))
}

/// A zlib stream of `len` zero bytes, compressed about 160 to 1 with deflate's fixed codes: a zero,
/// then copies of the 258 bytes before it, 13 bits each.
pub fn zlib_zeros(len: usize) -> Vec<u8> {
    let mut bytes = vec![0x78, 0x01];
    let (mut bits, mut count) = (0_u64, 0);
    // Huffman codes go most significant bit first, so each is reversed into deflate's low-bit-first stream.
    let mut code = |value: u32, width: u32| {
        bits |= u64::from(value.reverse_bits() >> (32 - width)) << count;
        count += width;
        while count >= 8 {
            bytes.push(bits as u8);
            bits >>= 8;
            count -= 8;
        }
    };
    // The last block, with fixed codes: BFINAL 1, then BTYPE 01 low bit first.
    code(0b110, 3);
    let (copies, zeros) = ((len - 1) / 258, (len - 1) % 258);
    code(0b0011_0000, 8);
    for _ in 0..copies {
        code(0b1100_0101, 8); // length 258
        code(0b00000, 5); // distance 1
    }
    for _ in 0..zeros {
        code(0b0011_0000, 8);
    }
    code(0, 7); // the end of the block
    if count > 0 {
        bytes.push(bits as u8);
    }
    let adler = ((len % 65_521) as u32) << 16 | 1;
    bytes.extend(adler.to_be_bytes());

    bytes
}
