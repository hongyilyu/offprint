mod support;

use std::ffi::OsStr;
use std::io::{self, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app::actions::feeds::parse::ParsedEntry;
use app::actions::feeds::{backoff, child, parse};
use app::models::{Entry, FailureKind, Feed};
use laravel::http::client::{self, HttpFake};
use laravel::process::{self, FakeResult, Invocation, ProcessFake};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use support::{due_feed, entries_of, fixture, parser, refresh, reload, rss};
use url::Url;

/// The input the poller gives a parser child for `body`, fetched from the feed's own URL at the
/// test's frozen time.
fn parser_input(feed: &Feed, body: &[u8]) -> Vec<u8> {
    let url = Url::parse(&feed.url).unwrap();

    child::request(body, &url, laravel::now().timestamp())
}

/// Fake each feed's URL answering with its body, and the parser child with runs of the real binary on
/// the inputs the poller will send it.
fn served_through_the_real_child(bodies: &[(Feed, impl AsRef<[u8]>)]) -> (HttpFake, ProcessFake, Arc<Vec<ParserRun>>) {
    let mut http = client::fake();
    for (feed, body) in bodies {
        http = http.with(
            &format!("{}*", feed.url),
            client::response().body(body.as_ref().to_vec()),
        );
    }
    let (parser, runs) = binary_parser(bodies.iter().map(|(feed, body)| parser_input(feed, body.as_ref())));

    (http, parser, runs)
}

/// Assert the poller stored every parsed entry as it was parsed, in the same order.
fn assert_stored_as_parsed(stored: &[Entry], parsed: &[ParsedEntry]) {
    assert_eq!(stored.len(), parsed.len());
    for (stored, parsed) in stored.iter().zip(parsed) {
        assert_eq!(
            (
                &stored.source_item_key,
                &stored.url,
                &stored.title,
                &stored.author,
                &stored.content_html,
                stored.published_at,
                &stored.enclosures[..]
            ),
            (
                &parsed.source_item_key,
                &parsed.url,
                &parsed.title,
                &parsed.author,
                &parsed.content_html,
                parsed.published_at,
                &parsed.enclosures[..]
            )
        );
    }
}

/// How one run of the real `offprint feeds:parse` went.
#[derive(Debug)]
struct ParserRun {
    input: Vec<u8>,
    status: ExitStatus,
    output: Vec<u8>,
    errors: Vec<u8>,
    /// The child's own peak RSS, from its `VmHWM`. `wait4`'s maximum RSS can't stand in: a forked
    /// child's starts at its parent's RSS.
    peak_rss_bytes: u64,
}

impl ParserRun {
    /// The answering URL, the first line of the input.
    fn feed_url(&self) -> String {
        let line = self.input.split(|byte| *byte == b'\n').next().unwrap_or_default();

        String::from_utf8_lossy(line).into_owned()
    }
}

/// The environment the poller gives a parser child, and nothing else.
const PARSER_ENV: [(&str, &str); 1] = [("LOG_LEVEL", "off")];

/// Fake the feed parser child with runs of the real `offprint` binary, made by `run_parser` on each
/// input before the poll: a run can take seconds, longer than the test database's one connection lets
/// a query wait (5 s), so it can't happen inside the poll. The fake answers the poller with the run
/// made on exactly the input it sent, to a child started as the runs were. At most
/// `child::MAX_CHILDREN` runs go at once, as in production.
fn binary_parser(inputs: impl IntoIterator<Item = Vec<u8>>) -> (ProcessFake, Arc<Vec<ParserRun>>) {
    let queue = Mutex::new(inputs.into_iter().collect::<Vec<_>>().into_iter());
    let runs = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..child::MAX_CHILDREN {
            scope.spawn(|| {
                loop {
                    let next = queue.lock().unwrap().next();
                    let Some(input) = next else { break };
                    let run = run_parser(env!("CARGO_BIN_EXE_offprint"), input);
                    runs.lock().unwrap().push(run);
                }
            });
        }
    });
    let runs = Arc::new(runs.into_inner().unwrap());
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

/// Run `feeds:parse` of `program`, a build of offprint, from `/` with only `PARSER_ENV`, writing `input`
/// to it.
fn run_parser(program: impl AsRef<OsStr>, input: Vec<u8>) -> ParserRun {
    let mut child = Command::new(program)
        .arg("feeds:parse")
        .current_dir("/")
        .env_clear()
        .envs(PARSER_ENV)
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
        .unwrap_or_else(|| 128 + run.status.signal().expect("a run with no exit code ended by a signal"));

    process::result()
        .output(run.output.clone())
        .error_output(run.errors.clone())
        .exit_code(code)
}

#[laravel::test]
async fn a_feed_the_parser_chokes_on_backs_off_without_stopping_the_batch(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (nul_version, _) = due_feed("https://nul.example.org/feed.json").await;
    let (overflowing, _) = due_feed("https://podcast.example.org/feed.xml").await;
    let (healthy, _) = due_feed("https://healthy.example.org/feed.xml").await;
    let version = format!("\\u0000{}", "v".repeat(5_000));
    let bodies = [
        (
            nul_version.clone(),
            format!(r#"{{"version":"{version}","title":"x","items":[]}}"#),
        ),
        (
            overflowing.clone(),
            r#"<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"><channel><title>p</title>
            <item><guid>1</guid><title>t</title><itunes:duration>99999999999999999999</itunes:duration></item></channel></rss>"#
                .to_owned(),
        ),
        (healthy.clone(), rss(&[("a", "A")])),
    ];
    let (_http, _parser, _) = served_through_the_real_child(&bodies);

    assert_eq!(refresh().await, Some(3));

    assert_eq!(entries_of(&healthy).await.len(), 1);
    assert_eq!(reload(&healthy).await.failure_count, 0);
    let now = laravel::now().timestamp();
    for (feed, reason) in [
        (nul_version, "the response isn't a feed"),
        (overflowing, "the feed parser stopped without answering"),
    ] {
        let feed = reload(&feed).await;
        assert_eq!(feed.failure_count, 1, "{}", feed.url);
        assert_eq!(feed.next_fetch_at, now + backoff(1), "{}", feed.url);
        let error = feed.last_error.unwrap();
        assert!(error.starts_with(reason), "{error}");
        assert!(!error.contains('\0') && error.chars().count() <= 500, "{error}");
    }

    Ok(())
}

/// The most a parser child may hold: the 256 MiB it may map beyond what it starts with, and the start.
const CHILD_PEAK_BOUND: u64 = (256 + 64) * 1024 * 1024;

/// One RSS item linking to `link` whose description is `html`.
fn rss_item(link: &str, html: &str) -> String {
    format!(
        r#"<rss version="2.0"><channel><title>t</title><link>https://poison.example.org/</link><item><guid>1</guid><title>t</title><link>{link}</link><description><![CDATA[{html}]]></description></item></channel></rss>"#
    )
}

/// `depth` nested `<itunes:category>`, which feed-rs reads by recursing once per level.
fn nested_categories(depth: usize) -> String {
    format!(
        r#"<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"><channel><title>t</title>{}{}</channel></rss>"#,
        r#"<itunes:category text="a">"#.repeat(depth),
        "</itunes:category>".repeat(depth)
    )
}

/// Bodies that each cost a parser far more than their size when parsing ran inside the server.
fn hostile_bodies() -> Vec<(&'static str, String)> {
    let post = "https://poison.example.org/post";
    // 3,000 distinct <b> that html5ever rebuilds after each of 3,000 <p>; 2.0 GB in process...
    let opened: String = (0..3_000).map(|i| format!("<b id={i}>")).collect();
    let rebuilt = format!("<p>{opened}{}", "<p>x".repeat(3_000));
    // 200 rebuilt <b> carrying 20 KB titles each; 805 MB of HTML from 4 MB...
    let fill = "A".repeat(20_000);
    let titled: String = (0..200).map(|i| format!(r#"<b title="{i}{fill}">"#)).collect();
    let titled = format!("<p>{titled}{}", "<p>x".repeat(200));
    // A 100 KB link that ammonia joins to each of 2,000 relative images; 200 MB of HTML...
    let images: String = (0..2_000).map(|i| format!("<img src={i}>")).collect();
    let long_link = format!("https://poison.example.org/{}/", "a".repeat(100_000));
    // 1.65 million prefixed names, each looked up through 31,250 namespace bindings; 87 s...
    let mut namespaces =
        String::from(r#"<rss version="2.0"><channel><title>t</title><item><guid>1</guid><title>a</title></item>"#);
    for level in 0..125 {
        namespaces.push_str("<x");
        for i in 0..250 {
            namespaces.push_str(&if level == 0 && i == 0 {
                r#" xmlns:a="u""#.to_owned()
            } else {
                format!(r#" xmlns:b{level}_{i}="u""#)
            });
        }
        namespaces.push('>');
    }
    namespaces.push_str(&"<a:y/>".repeat(1_650_000));
    namespaces.push_str(&"</x>".repeat(125));
    namespaces.push_str("</channel></rss>");

    vec![
        ("rebuilt", rss_item(post, &rebuilt)),
        ("titled", rss_item(post, &titled)),
        ("long-link", rss_item(&long_link, &images)),
        ("namespaces", namespaces),
        // Levels deep enough to overflow any thread's stack...
        ("nested", nested_categories(20_000)),
    ]
}

#[laravel::test]
async fn hostile_feeds_end_only_their_parser_child_and_back_off(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let mut bodies = Vec::new();
    let mut hostile = Vec::new();
    for (name, body) in hostile_bodies() {
        let (feed, _) = due_feed(&format!("https://{name}.example.org/feed.xml")).await;
        hostile.push(feed.clone());
        bodies.push((feed, body));
    }
    let (healthy, _) = due_feed("https://healthy.example.org/feed.xml").await;
    let (shallow, _) = due_feed("https://shallow.example.org/feed.xml").await;
    bodies.push((healthy.clone(), rss(&[("a", "A")])));
    bodies.push((shallow.clone(), nested_categories(1_000)));
    let (_http, _parser, runs) = served_through_the_real_child(&bodies);

    assert_eq!(refresh().await, Some(7));

    assert_eq!(entries_of(&healthy).await.len(), 1);
    assert_eq!(reload(&healthy).await.failure_count, 0);
    let now = laravel::now().timestamp();
    for feed in hostile {
        let feed = reload(&feed).await;
        assert_eq!(
            (feed.failure_count, feed.next_fetch_at),
            (1, now + backoff(1)),
            "{}",
            feed.url
        );
        let error = feed.last_error.as_deref().unwrap();
        assert_eq!(error, "the feed parser stopped without answering", "{}", feed.url);
        assert!(entries_of(&feed).await.is_empty(), "{}", feed.url);
    }
    assert_eq!(
        reload(&shallow).await.failure_count,
        0,
        "1,000 levels fit the child's main-thread stack"
    );

    for run in runs.iter() {
        let peak = run.peak_rss_bytes;
        assert!(
            peak < CHILD_PEAK_BOUND,
            "{} peaked at {} MiB",
            run.feed_url(),
            peak >> 20
        );
        assert!(
            run.output.len() < 4 * 1024,
            "{} answered {} bytes",
            run.feed_url(),
            run.output.len()
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_parser_child_that_cant_start_answers_too_much_runs_too_long_or_stops_backs_its_feed_off(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let (unstartable, _) = due_feed("https://unstartable.example.org/feed.xml").await;
    let (verbose, _) = due_feed("https://verbose.example.org/feed.xml").await;
    let (slow, _) = due_feed("https://slow.example.org/feed.xml").await;
    let (stopped, _) = due_feed("https://stopped.example.org/feed.xml").await;
    let (healthy, _) = due_feed("https://healthy.example.org/feed.xml").await;
    let _http = client::fake().with("*", rss(&[("a", "A")]));
    let _parser = process::fake().with("* feeds:parse", |child: &Invocation| {
        let input = child.input().unwrap_or_default();
        if input.starts_with(b"https://unstartable.") {
            process::result().failed_to_start(io::ErrorKind::NotFound)
        } else if input.starts_with(b"https://verbose.") {
            process::result().output(vec![b' '; 20 * 1024 * 1024 + 1])
        } else if input.starts_with(b"https://slow.") {
            process::result().timed_out()
        } else if input.starts_with(b"https://stopped.") {
            process::result()
                .error_output("memory allocation of 136 bytes failed\n")
                .exit_code(134)
        } else {
            process::result()
                .output(child::answer(input).unwrap())
                .error_output("a line the poller drops\n")
        }
    });

    assert_eq!(refresh().await, Some(5));

    assert_eq!(entries_of(&healthy).await.len(), 1);
    for (feed, reason) in [
        (
            unstartable,
            "the feed parser couldn't start; it needs Linux's /proc/self/exe",
        ),
        (verbose, "the parsed feed is larger than 20 MiB"),
        (slow, "the feed took more than 10 seconds to parse"),
        (stopped, "the feed parser stopped without answering"),
    ] {
        let feed = reload(&feed).await;
        assert_eq!(feed.failure_count, 1, "{}", feed.url);
        assert_eq!(feed.last_error.as_deref(), Some(reason));
        assert_eq!(feed.failure_kind, Some(FailureKind::ParseFailed), "{}", feed.url);
        assert!(entries_of(&feed).await.is_empty(), "{}", feed.url);
    }

    Ok(())
}

#[laravel::test]
async fn the_parser_child_gets_the_body_on_stdin_and_none_of_the_servers_environment(
    _app: Application,
) -> laravel::Result<()> {
    due_feed("https://blog.example.org/feed.xml").await;
    let _http = client::fake().with("blog.example.org/*", fixture("rss2.xml"));
    let parser = parser();

    assert_eq!(refresh().await, Some(1));

    parser.assert_ran_where(|child| {
        child.program() == "/proc/self/exe"
            && child.arguments() == ["feeds:parse"]
            && child.path() == Path::new("/")
            && !child.inherits_env()
            && PARSER_ENV
                .iter()
                .all(|(name, value)| child.env(name) == Some(OsStr::new(value)))
            && child.env("DATABASE_URL").is_none()
            && child.env("APP_KEY").is_none()
            && child.timeout() == Some(10.seconds().into())
            && child.input().is_some_and(|input| {
                input.starts_with(b"https://blog.example.org/feed.xml\n")
                    && input.ends_with(fixture("rss2.xml").as_bytes())
            })
    });

    Ok(())
}

/// A soft and hard limit as `/proc/<pid>/limits` lists them, such as `["10", "11"]` for `Max cpu time`.
fn limit(limits: &str, name: &str) -> Vec<String> {
    limits
        .lines()
        .find_map(|line| line.strip_prefix(name))
        .map_or_else(Vec::new, |values| {
            values.split_whitespace().take(2).map(str::to_owned).collect()
        })
}

/// The real binary's `feeds:parse`, started as the poller starts it, waiting for its input.
fn waiting_parser() -> Child {
    Command::new(env!("CARGO_BIN_EXE_offprint"))
        .arg("feeds:parse")
        .current_dir("/")
        .env_clear()
        .envs(PARSER_ENV)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

fn stop(mut child: Child) {
    drop(child.stdin.take());
    let _ = child.kill();
    child.wait().unwrap();
}

#[test]
fn the_parser_child_limits_its_cpu_time_memory_and_descriptors_and_dumps_no_core_before_it_reads_a_body() {
    let child = waiting_parser();
    let expected = [
        ("Max cpu time", ["10", "11"]),
        ("Max core file size", ["0", "0"]),
        ("Max open files", ["0", "0"]),
    ];
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut limits = String::new();
    while Instant::now() < deadline && !expected.iter().all(|(name, values)| limit(&limits, name) == values) {
        limits = std::fs::read_to_string(format!("/proc/{}/limits", child.id())).unwrap_or_default();
        std::thread::sleep(Duration::from_millis(10));
    }
    stop(child);

    for (name, values) in expected {
        assert_eq!(limit(&limits, name), values, "{limits}");
    }
    let data = limit(&limits, "Max data size");
    let bytes: u64 = data[0].parse().unwrap();
    assert!(
        data[0] == data[1] && (256 << 20..512 << 20).contains(&bytes),
        "a child maps what it maps once started plus 256 MiB: {limits}"
    );
}

#[test]
fn another_process_of_its_user_cant_read_a_parser_childs_environment_or_descriptors() {
    // Root may read any process's /proc entries.
    if rustix::process::geteuid().is_root() {
        return;
    }
    let mut child = waiting_parser();
    let environ = format!("/proc/{}/environ", child.id());
    let denied =
        |read: &io::Result<Vec<u8>>| matches!(read, Err(error) if error.kind() == io::ErrorKind::PermissionDenied);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut read = std::fs::read(&environ);
    while Instant::now() < deadline && !denied(&read) {
        std::thread::sleep(Duration::from_millis(10));
        read = std::fs::read(&environ);
    }
    let descriptor = std::fs::read_link(format!("/proc/{}/fd/0", child.id()));
    // A dead child's /proc entries deny both reads as well, so only a running child proves the flag.
    assert_eq!(child.try_wait().unwrap(), None, "the parser child stopped");
    stop(child);

    assert_eq!(
        read.err().map(|error| error.kind()),
        Some(io::ErrorKind::PermissionDenied)
    );
    assert_eq!(
        descriptor.err().map(|error| error.kind()),
        Some(io::ErrorKind::PermissionDenied)
    );
}

#[laravel::test]
async fn a_parser_child_writes_nothing_to_standard_error_for_html_that_html5ever_warns_about(
    _app: Application,
) -> laravel::Result<()> {
    let (feed, _) = due_feed("https://blog.example.org/feed.xml").await;
    let body = rss_item("https://blog.example.org/post", "<table><i>x</i></table>");

    let run = run_parser(env!("CARGO_BIN_EXE_offprint"), parser_input(&feed, body.as_bytes()));

    assert_eq!(String::from_utf8_lossy(&run.errors), "");
    assert!(run.status.success(), "{}", run.status);

    Ok(())
}

#[test]
fn a_parser_child_started_from_a_binary_its_user_can_execute_but_not_read_answers_as_usual() {
    // Root reads past the mode.
    if rustix::process::geteuid().is_root() {
        return;
    }
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("execute-only-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let binary = dir.join("offprint");
    // `install` writes the copy in a process of its own. Had this process written it, a child that another
    // test forked meanwhile would hold it open for writing until that child execs, and running the copy then
    // would fail with ETXTBSY.
    let installed = Command::new("install")
        .args(["-m", "0111", env!("CARGO_BIN_EXE_offprint")])
        .arg(&binary)
        .status()
        .unwrap();
    assert!(installed.success(), "{installed}");
    let opened = std::fs::File::open(&binary).err().map(|error| error.kind());
    let url = Url::parse("https://blog.example.org/feed.xml").unwrap();
    let input = child::request(rss(&[("a", "A")]).as_bytes(), &url, Timestamp::UNIX_EPOCH);

    let run = run_parser(&binary, input.clone());
    std::fs::remove_file(&binary).unwrap();
    std::fs::remove_dir(&dir).unwrap();

    assert_eq!(
        opened,
        Some(io::ErrorKind::PermissionDenied),
        "this user can read the copy"
    );
    assert!(
        run.status.success(),
        "{}: {}",
        run.status,
        String::from_utf8_lossy(&run.errors)
    );
    assert_eq!(run.output, child::answer(&input).unwrap());
}

/// A feed as large as the biggest real ones, with the markup real entries hold.
fn large_feed() -> String {
    let items: String = (0..2_000)
        .map(|n| {
            format!(
                r#"<item><title>Post {n}: caf&#233; &amp; more</title><link>/posts/{n}</link><pubDate>Tue, 10 Nov 2026 10:{:02}:00 GMT</pubDate>
                <description><![CDATA[<h2>Part {n}</h2><p>Some <em>text</em> with <a href="related/{n}">a link</a>, <code>code &lt;T&gt;</code>
                and an image <img src="/images/{n}.png" alt="Ünïcode {n}"></p><blockquote><p>Quoted — “typographic” text.</p></blockquote>
                <pre>fn main() {{ println!("{n}"); }}</pre><ul><li>one</li><li>two</li></ul>{}]]></description></item>"#,
                n % 60,
                "<p>Filler paragraph with enough words to look like an article body.</p>".repeat(32)
            )
        })
        .collect();

    format!(
        r#"<rss version="2.0"><channel><title>Large</title><link>https://large.example.org/</link>{items}</channel></rss>"#
    )
}

#[laravel::test]
async fn an_ordinary_large_feed_parses_through_the_real_child_unchanged(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (feed, _) = due_feed("https://large.example.org/feed.xml").await;
    let body = large_feed();
    assert!(body.len() > 5_000_000, "{}", body.len());
    let (_http, _parser, runs) = served_through_the_real_child(&[(feed.clone(), body.as_bytes())]);

    assert_eq!(refresh().await, Some(1));

    let url = Url::parse(&feed.url).unwrap();
    let parsed = parse::parse(body.as_bytes(), &url, laravel::now().timestamp()).unwrap();
    let stored = entries_of(&feed).await;
    assert_eq!(stored.len(), 2_000);
    assert_stored_as_parsed(&stored, &parsed.entries);
    assert!(
        runs[0].status.success(),
        "{:?}",
        String::from_utf8_lossy(&runs[0].errors)
    );
    let peak = runs[0].peak_rss_bytes;
    assert!(
        (1..CHILD_PEAK_BOUND).contains(&peak),
        "peaked at {peak} bytes, where 0 means its status couldn't be read"
    );

    Ok(())
}
