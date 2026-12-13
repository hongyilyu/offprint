//! Parsing a fetched body in a short-lived child process of this same executable, the hidden
//! `feeds:parse` command, which limits its own memory and CPU time before it reads the body.
//!
//! Every parser a body passes through has been measured spending memory or time out of all proportion
//! to the body: feed-rs's recursion, quick-xml's namespace lookups, html5ever's rebuilt elements and
//! ammonia's rewritten URLs. A timeout can't stop work on a thread, and a check in front of a parser
//! bounds only what it models. The operating system bounds a process whatever runs in it, so a body
//! that goes past the child's limits ends the child, and its feed backs off like any failure.

use std::io::{self, Read, Write};

use laravel::prelude::*;
use laravel::process::{OutputKind, Process, ProcessTimedOut};
use laravel::stream::StreamExt;
use laravel::time::Timestamp;
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use tokio::sync::Semaphore;
use url::Url;

use super::outbound::MAX_BODY_BYTES;
use super::parse::{self, ParsedFeed};

/// How long a body may take to parse: CPU seconds in the child, and wall-clock seconds the poller waits.
const PARSE_SECONDS: u64 = 10;
/// How much more memory than it maps once started a child may map. A child starts at about 20 MiB,
/// and the biggest real feed on record, danluu.com's 6.7 MB, peaks at 53 MiB.
const MEMORY_BUDGET_BYTES: u64 = 256 * 1024 * 1024;
/// The most JSON a child may answer with: twice the biggest body a fetch keeps. The biggest real
/// feed on record answers with 6 MB.
const MAX_OUTPUT_BYTES: usize = 2 * MAX_BODY_BYTES;
/// How much of a child's error output the poller keeps.
const MAX_ERROR_BYTES: usize = 4 * 1024;

/// How many children parse at once. A child at its limit holds about 280 MiB, so two keep the worst
/// case near 560 MiB, and a real feed parses in about 30 ms, so a batch rarely waits for a slot.
static PARSING: Semaphore = Semaphore::const_new(2);

/// Parse a body fetched for the feed stored as `feed_url` from `fetched_from`, the URL that answered,
/// in a child process.
///
/// The child gets none of this process's environment, so `DATABASE_URL`, `APP_KEY` and every other
/// secret stay here, and it runs from `/` so it can't read them from `.env` either. It gets two
/// variables: mimalloc's arena reserve of 0, since mimalloc otherwise reserves a GiB up front that a
/// limit relative to what the child maps once started would let it fill, and no logging, so its
/// standard error holds only why it stopped.
pub async fn parse(feed_url: &Url, fetched_from: &Url, body: &[u8], now: Timestamp) -> Result<ParsedFeed, String> {
    let _slot = PARSING.acquire().await.expect("the parse semaphore is never closed");
    let mut child = Process::new(["/proc/self/exe", "feeds:parse"])
        .path("/")
        .without_inheriting_env()
        .env("MIMALLOC_ARENA_RESERVE", "0")
        .env("LOG_LEVEL", "off")
        .input(request(feed_url, fetched_from, now, body))
        .timeout((PARSE_SECONDS as i64).seconds())
        .quietly()
        .start()
        .map_err(|error| {
            laravel::report(error);
            "the feed parser couldn't start".to_owned()
        })?;

    let (mut output, mut errors) = (Vec::new(), Vec::new());
    let mut chunks = child.chunks();
    while let Some(chunk) = chunks.next().await {
        let bytes = chunk.bytes();
        match chunk.kind() {
            OutputKind::Stdout if output.len() + bytes.len() > MAX_OUTPUT_BYTES => return Err(too_large()),
            OutputKind::Stdout => output.extend_from_slice(bytes),
            OutputKind::Stderr => {
                let room = MAX_ERROR_BYTES.saturating_sub(errors.len()).min(bytes.len());
                errors.extend_from_slice(&bytes[..room]);
            }
        }
    }

    match child.wait().await {
        Ok(finished) if finished.successful() => serde_json::from_slice(&output).unwrap_or_else(|error| {
            laravel::report(laravel::Error::from(error));
            Err("the feed parser's answer isn't JSON".to_owned())
        }),
        Ok(_) => Err(stopped(&errors)),
        Err(error) if error.is::<ProcessTimedOut>() => {
            Err(format!("the feed took more than {PARSE_SECONDS} seconds to parse"))
        }
        Err(error) => {
            laravel::report(error);
            Err("the feed parser failed".to_owned())
        }
    }
}

/// Limit this process, read a request on standard input, and write its answer on standard output.
/// `feeds:parse` runs this.
pub fn run() -> Result<(), String> {
    limit_self()?;

    let mut input = Vec::new();
    io::stdin()
        .read_to_end(&mut input)
        .map_err(|error| format!("the feed parser couldn't read its input: {error}"))?;
    let output = answer(&input)?;

    let mut stdout = io::stdout().lock();
    stdout
        .write_all(&output)
        .and_then(|()| stdout.flush())
        .map_err(|error| format!("the feed parser couldn't write its answer: {error}"))
}

/// The answer to a request: the parsed feed, or why the body isn't a feed, as JSON. `Err` says why
/// there's no answer, such as one longer than the poller reads.
pub fn answer(input: &[u8]) -> Result<Vec<u8>, String> {
    let (feed_url, fetched_from, now, body) =
        read_request(input).ok_or_else(|| "the feed parser's input isn't a request".to_owned())?;

    let parsed = parse::parse(body, &feed_url, &fetched_from, now);
    let output =
        serde_json::to_vec(&parsed).map_err(|error| format!("the feed parser couldn't write JSON: {error}"))?;
    if output.len() > MAX_OUTPUT_BYTES {
        return Err(too_large());
    }

    Ok(output)
}

/// A request as the child reads it: the stored URL, the answering URL and the time in microseconds,
/// a line each, then the body. A serialized URL never holds a line break.
pub fn request(feed_url: &Url, fetched_from: &Url, now: Timestamp, body: &[u8]) -> Vec<u8> {
    let mut request = format!("{feed_url}\n{fetched_from}\n{}\n", now.as_microsecond()).into_bytes();
    request.extend_from_slice(body);

    request
}

fn read_request(input: &[u8]) -> Option<(Url, Url, Timestamp, &[u8])> {
    let mut parts = input.splitn(4, |byte| *byte == b'\n');
    let mut line = || std::str::from_utf8(parts.next()?).ok();

    let feed_url = Url::parse(line()?).ok()?;
    let fetched_from = Url::parse(line()?).ok()?;
    let now = Timestamp::from_microsecond(line()?.parse().ok()?).ok()?;

    Some((feed_url, fetched_from, now, parts.next()?))
}

/// Let this process map at most `MEMORY_BUDGET_BYTES` more than it maps now and run for at most
/// `PARSE_SECONDS` of CPU time, dump no core, which would hold its memory for as long as writing the
/// dump takes, and be the first process the kernel's out-of-memory killer picks.
fn limit_self() -> Result<(), String> {
    let mapped = mapped_data().ok_or_else(|| "the feed parser can't read how much memory it maps".to_owned())?;
    let limits = [
        (
            Resource::Data,
            mapped + MEMORY_BUDGET_BYTES,
            mapped + MEMORY_BUDGET_BYTES,
        ),
        (Resource::Cpu, PARSE_SECONDS, PARSE_SECONDS + 1),
        (Resource::Core, 0, 0),
    ];
    for (resource, soft, hard) in limits {
        lower(resource, soft, hard).map_err(|error| format!("the feed parser couldn't limit itself: {error}"))?;
    }
    // Raising its own score needs no privilege. A child that can't is still bounded by its limits.
    let _ = std::fs::write("/proc/self/oom_score_adj", "1000");

    Ok(())
}

/// Lower a limit, never past the hard limit the process already has, which it couldn't raise.
fn lower(resource: Resource, soft: u64, hard: u64) -> io::Result<()> {
    let cap = getrlimit(resource).maximum.unwrap_or(u64::MAX);

    Ok(setrlimit(
        resource,
        Rlimit {
            current: Some(soft.min(cap)),
            maximum: Some(hard.min(cap)),
        },
    )?)
}

/// The private writable memory this process maps, in bytes, which is what `RLIMIT_DATA` limits.
fn mapped_data() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let kib = status.lines().find_map(|line| line.strip_prefix("VmData:"))?;

    Some(kib.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()? * 1024)
}

fn too_large() -> String {
    format!("the parsed feed is larger than {} MiB", MAX_OUTPUT_BYTES / 1024 / 1024)
}

/// Why a child stopped without answering: the last line it wrote to standard error, such as Rust's
/// `memory allocation of 136 bytes failed`, or its limits when it wrote nothing, as when the kernel
/// stops it for its CPU time. Rust's hint about backtraces is skipped.
fn stopped(errors: &[u8]) -> String {
    let errors = String::from_utf8_lossy(errors);
    let mut lines = errors.lines().map(str::trim);

    match lines.rfind(|line| !line.is_empty() && !line.starts_with("note: ")) {
        Some(line) => format!("the feed parser stopped: {line}"),
        None => "the feed parser stopped at its memory or CPU time limit".to_owned(),
    }
}
