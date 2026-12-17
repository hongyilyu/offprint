//! Reading a fetched body in a short-lived child process of this same executable, which limits its own
//! memory, CPU time and descriptors before it reads the body: the hidden `feeds:parse` command parses a
//! feed, and the hidden `feeds:icon` command re-encodes an icon or reads a site page's icon links.
//!
//! Every parser a body passes through has been measured spending memory or time out of all proportion
//! to the body: feed-rs's recursion, quick-xml's namespace lookups, html5ever's rebuilt elements and
//! ammonia's rewritten URLs. Image decoders are no safer, and the ICO decoder reads an embedded PNG
//! with no limits at all. A timeout can't stop work on a thread, and a check in front of a parser
//! bounds only what it models. The operating system bounds a process whatever runs in it, so a body
//! that goes past the child's limits ends the child. Its feed then backs off like any failure, or its
//! icon or page is a miss.
//!
//! A body that took over a child could open no new descriptor once the child has limited itself, so no
//! file or socket. It would keep those the child already holds, its standard streams and its runtime's
//! own among them. What such a body could still do is in the README's Security section.
//!
//! The child needs Linux, as the production image is: it starts as `/proc/self/exe`, reads its own
//! `/proc/self/status` and counts every mapping against `RLIMIT_DATA`, which Linux does since 4.7.
//! Starting `/proc/self/exe` runs this process's own executable even after a rebuild replaces the
//! file, where the path `std::env::current_exe()` returns would run the new build or nothing.

use std::io::{self, Read, Write};

use laravel::prelude::*;
use laravel::process::{OutputKind, Process, ProcessTimedOut};
use laravel::stream::StreamExt;
use laravel::time::Timestamp;
use rustix::process::{Resource, Rlimit, setrlimit};
use tokio::sync::Semaphore;
use url::Url;

use super::Failure;
use super::icons::TARGET_PX;
use super::icons::image::{self, Icon, MAX_PNG_BYTES, MIN_SOURCE_PX, Refusal};
use super::icons::links::{self, MOST_LINKS};
use super::outbound::MAX_BODY_BYTES;
use super::parse::{self, NotAFeed, ParsedFeed};
use crate::models::{FailureKind, Feed};

/// How long a body may take to parse: CPU seconds in the child, and wall-clock seconds the poller waits.
const PARSE_SECONDS: u64 = 10;
/// How many children parse at once, so parsing holds at most two children's limits. A real feed
/// parses in about 30 ms, so a batch rarely waits for a slot.
pub const MAX_CHILDREN: usize = 2;

/// A kind of child: the hidden command it runs and the bounds it runs within.
pub struct Kind {
    command: &'static str,
    /// What its own error messages call it.
    name: &'static str,
    /// Its answer to a request, worked out in the child.
    answer: fn(&[u8]) -> Result<Vec<u8>, String>,
    cpu_seconds: u64,
    /// How long the server waits for it. Wall-clock time runs ahead of CPU time on a busy host, so this
    /// can be well over `cpu_seconds`.
    wait_seconds: u64,
    /// How much more memory than it maps once started it may map. The limit is relative because what
    /// a child maps at start varies by build and machine.
    memory_budget_bytes: u64,
    max_output_bytes: usize,
    /// How many of this kind run at once, apart from any other kind.
    slots: Semaphore,
}

/// The feed parser. Of 41 real feeds, the biggest child peaks at 68 MiB, and the biggest real feed on
/// record answers with 6 MB of JSON, under twice the biggest body a fetch keeps.
pub static PARSER: Kind = Kind {
    command: "feeds:parse",
    name: "the feed parser",
    answer,
    cpu_seconds: PARSE_SECONDS,
    wait_seconds: PARSE_SECONDS,
    memory_budget_bytes: 256 * 1024 * 1024,
    max_output_bytes: 2 * MAX_BODY_BYTES,
    slots: Semaphore::const_new(MAX_CHILDREN),
};

/// The icon reader, one at a time, so a hostile icon or page can slow only other icons and pages and
/// never feed parsing. Its answer to an image is a line of at most 32 bytes, then offprint's own PNG.
/// Its answer to a page lists at most three URLs of at most 2,048 bytes, so at most 12,298 bytes of
/// JSON. A serialized URL is printable ASCII, of which JSON escapes only `"` and `\`, each to two bytes.
pub static ICON_READER: Kind = Kind {
    command: "feeds:icon",
    name: "the icon reader",
    answer: icon_answer,
    cpu_seconds: 2,
    wait_seconds: 10,
    memory_budget_bytes: 128 * 1024 * 1024,
    max_output_bytes: MAX_PNG_BYTES + 64,
    slots: Semaphore::const_new(1),
};

/// Why a child gave no answer.
enum Unanswered {
    CouldntStart,
    TooLong,
    TimedOut,
    Stopped,
    Failed,
}

impl Kind {
    /// Run this kind of child on the request `input` builds, and give what `read` makes of its answer. A
    /// slot is taken before the request is built and held until `read` returns, so the slots bound the
    /// copies of bodies and the answers in memory, not only the children running.
    ///
    /// The child's own environment holds no secret: it gets none of this process's environment, so not
    /// `DATABASE_URL` or `APP_KEY`, and it runs from `/`, so it reads no `.env`. It runs as the same user
    /// as the server, and the server is non-dumpable, so without `CAP_SYS_PTRACE` the child can't read the
    /// server's environment or memory.
    ///
    /// Its one variable turns its logging off: html5ever logs a warning for each piece of content it finds
    /// misplaced in a table, and writing those would spend the child's CPU seconds on lines the server drops.
    ///
    /// Dropping the future, as a caller's deadline does, frees the slot and kills the child.
    async fn ask<T>(&self, input: impl FnOnce() -> Vec<u8>, read: impl FnOnce(&[u8]) -> T) -> Result<T, Unanswered> {
        let _slot = self.slots.acquire().await.expect("a child's semaphore is never closed");
        let mut child = Process::new(["/proc/self/exe", self.command])
            .path("/")
            .without_inheriting_env()
            .env("LOG_LEVEL", "off")
            .input(input())
            .timeout((self.wait_seconds as i64).seconds())
            .quietly()
            .start()
            .map_err(|error| {
                laravel::report(error);
                Unanswered::CouldntStart
            })?;

        let mut output = Vec::new();
        let mut chunks = child.chunks();
        while let Some(chunk) = chunks.next().await {
            if chunk.kind() != OutputKind::Stdout {
                continue;
            }
            if output.len() + chunk.bytes().len() > self.max_output_bytes {
                return Err(Unanswered::TooLong);
            }
            output.extend_from_slice(chunk.bytes());
        }

        match child.wait().await {
            Ok(finished) if finished.successful() => Ok(read(&output)),
            Ok(_) => Err(Unanswered::Stopped),
            Err(error) if error.is::<ProcessTimedOut>() => Err(Unanswered::TimedOut),
            Err(error) => {
                laravel::report(error);
                Err(Unanswered::Failed)
            }
        }
    }

    /// In the child: limit this process, read a request on standard input, and write its answer on
    /// standard output.
    pub fn serve(&self) -> Result<(), String> {
        self.limit_self()?;

        let mut input = Vec::new();
        io::stdin()
            .read_to_end(&mut input)
            .map_err(|error| format!("{} couldn't read its input: {error}", self.name))?;
        let output = (self.answer)(&input)?;

        let mut stdout = io::stdout().lock();
        stdout
            .write_all(&output)
            .and_then(|()| stdout.flush())
            .map_err(|error| format!("{} couldn't write its answer: {error}", self.name))
    }

    /// Let this process map at most `memory_budget_bytes` more than it maps now, run for at most
    /// `cpu_seconds` of CPU time, dump no core, which would hold its memory for as long as writing the
    /// dump takes, and open no new descriptor.
    fn limit_self(&self) -> Result<(), String> {
        let mapped = mapped_data().ok_or_else(|| format!("{} can't read how much memory it maps", self.name))?;
        let data = mapped + self.memory_budget_bytes;
        let limits = [
            (Resource::Data, data, data),
            (Resource::Cpu, self.cpu_seconds, self.cpu_seconds + 1),
            (Resource::Core, 0, 0),
            (Resource::Nofile, 0, 0),
        ];
        for (resource, soft, hard) in limits {
            setrlimit(
                resource,
                Rlimit {
                    current: Some(soft),
                    maximum: Some(hard),
                },
            )
            .map_err(|error| format!("{} couldn't limit itself: {error}", self.name))?;
        }

        Ok(())
    }
}

/// Parse a body fetched from `fetched_from`, the URL that answered after redirects, in a child process.
pub async fn parse(body: &[u8], fetched_from: &Url, now: Timestamp) -> Result<ParsedFeed, Failure> {
    let read = |output: &[u8]| match serde_json::from_slice::<Result<ParsedFeed, NotAFeed>>(output) {
        Ok(parsed) => parsed.map_err(|NotAFeed(reason)| Failure {
            kind: FailureKind::NotAFeed,
            reason,
        }),
        Err(error) => {
            laravel::report(error);
            Err(no_answer("the feed parser's answer isn't JSON"))
        }
    };

    PARSER
        .ask(|| request(body, fetched_from, now), read)
        .await
        .unwrap_or_else(|unanswered| {
            Err(no_answer(&match unanswered {
                Unanswered::CouldntStart => {
                    "the feed parser couldn't start; it needs Linux's /proc/self/exe".to_owned()
                }
                Unanswered::TooLong => format!("the parsed feed is larger than {} MiB", PARSER.max_output_bytes >> 20),
                Unanswered::TimedOut => format!("the feed took more than {} seconds to parse", PARSER.wait_seconds),
                Unanswered::Stopped => "the feed parser stopped without answering".to_owned(),
                Unanswered::Failed => "the feed parser failed".to_owned(),
            }))
        })
}

/// A child that gave no answer, for `reason`.
fn no_answer(reason: &str) -> Failure {
    Failure {
        kind: FailureKind::ParseFailed,
        reason: reason.to_owned(),
    }
}

/// The answer to a request: the parsed feed, or why the body isn't a feed, as JSON. `Err` says why
/// there's no answer: the input isn't a request. The poller alone bounds how much of an answer it
/// reads, so an answer too large to read has one `last_error`.
pub fn answer(input: &[u8]) -> Result<Vec<u8>, String> {
    let request = read_request(input).ok_or_else(|| "the feed parser's input isn't a request".to_owned())?;

    let parsed = parse::parse(request.body, &request.fetched_from, request.now);

    Ok(serde_json::to_vec(&parsed).expect("a parsed feed serializes to JSON"))
}

/// A request as the child reads it: the answering URL and the time in microseconds, a line each, then
/// the body. A serialized URL holds no line break.
pub fn request(body: &[u8], fetched_from: &Url, now: Timestamp) -> Vec<u8> {
    let mut request = format!("{fetched_from}\n{}\n", now.as_microsecond()).into_bytes();
    request.extend_from_slice(body);

    request
}

struct Request<'a> {
    body: &'a [u8],
    fetched_from: Url,
    now: Timestamp,
}

fn read_request(input: &[u8]) -> Option<Request<'_>> {
    let mut parts = input.splitn(3, |byte| *byte == b'\n');
    let mut line = || std::str::from_utf8(parts.next()?).ok();

    let fetched_from = Url::parse(line()?).ok()?;
    let now = Timestamp::from_microsecond(line()?.parse().ok()?).ok()?;

    Some(Request {
        body: parts.next()?,
        fetched_from,
        now,
    })
}

/// Re-encode a fetched image as offprint's own PNG in a child process. A body that ends the child is a
/// refusal like any other, and so is an answer that isn't a square 16 to 64 px RGBA PNG.
pub async fn icon(body: &[u8]) -> Result<Icon, Refusal> {
    ICON_READER
        .ask(|| image_request(body), answered_icon)
        .await
        .unwrap_or(Err(Refusal::NoAnswer))
}

/// The icon links of a site page fetched from `fetched_from`, the URL that answered after redirects,
/// read in a child process. An empty list is a page that links to no icon. `None` is a page the child
/// couldn't read: it gave no answer, as when the page ended it, or one that isn't a list of at most
/// three http(s) URLs of at most `Feed::MAX_URL_BYTES`.
pub async fn page_icons(page: &[u8], fetched_from: &Url) -> Option<Vec<Url>> {
    ICON_READER
        .ask(|| page_request(page, fetched_from), read_page_icons)
        .await
        .ok()
        .flatten()
}

/// The icon reader's request for an image: the kind, `image`, on a line, then the body.
pub fn image_request(body: &[u8]) -> Vec<u8> {
    [b"image\n", body].concat()
}

/// The icon reader's request for a site page: the kind, `page`, and the URL that answered, a line each,
/// then the page.
pub fn page_request(page: &[u8], fetched_from: &Url) -> Vec<u8> {
    [format!("page\n{fetched_from}\n").as_bytes(), page].concat()
}

/// The icon reader's answer to a request, by the kind on its first line. To an image: a line of JSON
/// with the source's width and height or why it gives no icon, then the PNG. To a page: a JSON list of
/// the icon links it declares. `Err` says why there's no answer: the input isn't a request.
pub fn icon_answer(input: &[u8]) -> Result<Vec<u8>, String> {
    let answer = match first_line(input) {
        Some((b"image", body)) => Some(image_answer(body)),
        Some((b"page", request)) => page_answer(request),
        _ => None,
    };

    answer.ok_or_else(|| "the icon reader's input isn't a request".to_owned())
}

fn image_answer(body: &[u8]) -> Vec<u8> {
    let (header, png) = match image::normalize(body) {
        Ok(Icon { png, width, height }) => (Ok((width, height)), png),
        Err(refusal) => (Err(refusal), Vec::new()),
    };
    let mut answer = serde_json::to_vec(&header).expect("an icon's header serializes to JSON");
    answer.push(b'\n');
    answer.extend(png);

    answer
}

/// A page's icon links as JSON. The page is read as UTF-8 whatever its charset, which reads a `<link>`
/// to an ASCII URL as written in any charset built on ASCII.
fn page_answer(request: &[u8]) -> Option<Vec<u8>> {
    let (line, page) = first_line(request)?;
    let base = Url::parse(std::str::from_utf8(line).ok()?).ok()?;
    let icons: Vec<String> = links::page_icons(&String::from_utf8_lossy(page), &base)
        .into_iter()
        .map(String::from)
        .collect();

    Some(serde_json::to_vec(&icons).expect("a list of URLs serializes to JSON"))
}

fn first_line(input: &[u8]) -> Option<(&[u8], &[u8])> {
    let line_end = input.iter().position(|byte| *byte == b'\n')?;

    Some((&input[..line_end], &input[line_end + 1..]))
}

fn answered_icon(output: &[u8]) -> Result<Icon, Refusal> {
    let (header, png) = first_line(output).ok_or(Refusal::BadAnswer)?;
    let (width, height) =
        serde_json::from_slice::<Result<(u32, u32), Refusal>>(header).map_err(|_| Refusal::BadAnswer)??;
    if !is_offprint_png(png) {
        return Err(Refusal::BadAnswer);
    }

    Ok(Icon {
        png: png.to_vec(),
        width,
        height,
    })
}

/// The icon links in the icon reader's answer to a page. A taken-over child could answer anything, so
/// only a list of at most three http(s) URLs within `Feed::MAX_URL_BYTES` counts.
fn read_page_icons(output: &[u8]) -> Option<Vec<Url>> {
    let icons = serde_json::from_slice::<Vec<String>>(output).ok()?;
    if icons.len() > MOST_LINKS {
        return None;
    }

    icons
        .iter()
        .map(|icon| {
            Url::parse(icon)
                .ok()
                .filter(|url| matches!(url.scheme(), "http" | "https") && url.as_str().len() <= Feed::MAX_URL_BYTES)
        })
        .collect()
}

/// Whether `png` starts as offprint's own icon does: the PNG signature, then a first `IHDR` chunk for a
/// square 8-bit RGBA image of 16 to 64 px that isn't interlaced, within the size a stored icon may have.
fn is_offprint_png(png: &[u8]) -> bool {
    let Some(ihdr) = png
        .strip_prefix(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR")
        .and_then(|rest| rest.get(..13))
    else {
        return false;
    };
    let width = u32::from_be_bytes([ihdr[0], ihdr[1], ihdr[2], ihdr[3]]);
    let height = u32::from_be_bytes([ihdr[4], ihdr[5], ihdr[6], ihdr[7]]);
    let (bit_depth, colour_type, interlace) = (ihdr[8], ihdr[9], ihdr[12]);

    png.len() <= MAX_PNG_BYTES
        && width == height
        && (MIN_SOURCE_PX..=TARGET_PX).contains(&width)
        && (bit_depth, colour_type, interlace) == (8, 6, 0)
}

/// The private writable memory this process maps, in bytes, which is what `RLIMIT_DATA` limits.
fn mapped_data() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let kib = status.lines().find_map(|line| line.strip_prefix("VmData:"))?;

    Some(kib.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()? * 1024)
}
