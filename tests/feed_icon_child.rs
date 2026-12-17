mod support;

use std::ffi::OsStr;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use app::actions::feeds::child;
use app::actions::feeds::icons::image::Refusal;
use app::actions::feeds::icons::links;
use app::models::Feed;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use laravel::process::{self, Invocation};
use laravel::testing::prelude::*;
use support::{
    CHILD_ENV, ChildRun, assert_limits, blank_png, bmp_ico, faked, ico_of, jpeg, opaque, pixels, png, png_chunk,
    png_declaring, run_child, zlib_zeros,
};
use url::Url;

/// How long the server waits for the icon reader.
const WAIT: Duration = Duration::from_secs(10);
/// The most an icon reader may hold: the 128 MiB it may map beyond what it starts with, and the start.
const CHILD_PEAK_BOUND: u64 = (128 + 64) * 1024 * 1024;
/// The site page the page tests read, as the URL that answered its fetch.
const PAGE: &str = "https://blog.example.org/about/";

/// Fake the icon reader with `runs` of the real binary, each answering the input it was made on.
fn replaying(runs: &Arc<Vec<ChildRun>>) -> process::ProcessFake {
    let runs = Arc::clone(runs);

    process::fake().with("* feeds:icon", move |child: &Invocation| {
        let input = child.input().unwrap_or_default();
        let run = runs
            .iter()
            .find(|run| run.input == input)
            .expect("the server sent the icon reader an input no run was made for");

        faked(run)
    })
}

/// Run each body's `request` through the real icon reader, then make the server's `call` on each body,
/// answered by the run made on its request.
async fn through_the_real_child<T>(
    bodies: &[&[u8]],
    request: impl Fn(&[u8]) -> Vec<u8>,
    call: impl AsyncFn(&[u8]) -> T,
) -> Vec<(ChildRun, T)> {
    let runs = Arc::new(
        bodies
            .iter()
            .map(|&body| run_child(env!("CARGO_BIN_EXE_offprint"), "feeds:icon", request(body)))
            .collect::<Vec<_>>(),
    );
    let fake = replaying(&runs);
    let mut answers = Vec::new();
    for &body in bodies {
        answers.push(call(body).await);
    }
    drop(fake);

    Arc::into_inner(runs).unwrap().into_iter().zip(answers).collect()
}

/// The real icon reader's run on `page`, fetched from `PAGE`, and the icons offprint reads from its answer.
async fn page_through_the_real_child(page: &[u8]) -> (ChildRun, Option<Vec<Url>>) {
    let url = Url::parse(PAGE).unwrap();
    let request = |page: &[u8]| child::page_request(page, &url);
    let answers = through_the_real_child(&[page], request, async |page| child::page_icons(page, &url).await).await;

    answers.into_iter().next().unwrap()
}

fn assert_bounded(name: &str, run: &ChildRun) {
    assert!(run.elapsed < WAIT, "{name} ran for {:?}", run.elapsed);
    assert!(
        (1..CHILD_PEAK_BOUND).contains(&run.peak_rss_bytes),
        "{name} peaked at {} bytes, where 0 means its status couldn't be read",
        run.peak_rss_bytes
    );
}

#[laravel::test]
async fn the_icon_reader_answers_offprints_own_png_for_real_images(_app: Application) -> laravel::Result<()> {
    let large = png(&opaque(512, 512));
    let photo = jpeg(&opaque(300, 240));
    let favicon = bmp_ico(&opaque(16, 16));

    let results = through_the_real_child(&[&large, &photo, &favicon], child::image_request, child::icon).await;

    for ((name, size, icon_side), (run, icon)) in [
        ("a 512 px PNG", (512, 512), 64),
        ("a 300x240 JPEG", (300, 240), 64),
        ("a 16 px ICO", (16, 16), 16),
    ]
    .into_iter()
    .zip(results)
    {
        assert!(run.status.success(), "{name}: {}", String::from_utf8_lossy(&run.errors));
        assert_bounded(name, &run);
        let icon = icon.unwrap_or_else(|refusal| panic!("{name} was refused: {refusal:?}"));
        assert_eq!((icon.width, icon.height), size, "{name}");
        assert_eq!(pixels(&icon).dimensions(), (icon_side, icon_side), "{name}");
    }

    Ok(())
}

/// A 16 px ICO whose PNG carries an ICC profile that inflates to `profile_len` bytes. The ICO decoder
/// reads an embedded PNG with no limits, so only the child's own limits bound the profile.
fn ico_with_inflating_profile(profile_len: usize) -> Vec<u8> {
    let small = png(&opaque(16, 16));
    let (header, rest) = small.split_at(8 + 25);
    let profile = [b"icc\0\0".as_slice(), &zlib_zeros(profile_len)].concat();
    let embedded = [header, &png_chunk(b"iCCP", &profile), rest].concat();

    ico_of(16, 16, &embedded)
}

#[laravel::test]
async fn an_ico_whose_png_inflates_an_oversized_profile_is_refused_within_the_icon_readers_limits(
    _app: Application,
) -> laravel::Result<()> {
    let ico = ico_with_inflating_profile(240 * 1024 * 1024);
    assert!(ico.len() < 2 * 1024 * 1024, "{}", ico.len());

    let [(run, icon)] =
        <[_; 1]>::try_from(through_the_real_child(&[&ico], child::image_request, child::icon).await).unwrap();

    assert_bounded("the ICO", &run);
    assert!(icon.is_err(), "the ICO gave an icon");

    Ok(())
}

#[laravel::test]
async fn hostile_images_are_refused_or_end_the_icon_reader_within_its_wait(_app: Application) -> laravel::Result<()> {
    let declared = png_declaring(100_000, &zlib_zeros(1));
    let mut webp = b"RIFF\x15\x00\x00\x00WEBPVP8L\x09\x00\x00\x00\x2f".to_vec();
    webp.extend((16_382_u32 | 16_382 << 14).to_le_bytes());
    webp.extend([0; 4]);
    let entries = [0, 0, 1, 0, 0xff, 0xff].to_vec();
    let mut noise = b"\x89PNG\r\n\x1a\n".to_vec();
    noise.extend((0..100_000_u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8));
    let blank = blank_png(3072);
    let bodies: [(&str, &[u8]); 5] = [
        ("a PNG declaring 100000 px", &declared),
        ("a WebP declaring 16383 px", &webp),
        ("an ICO of 65535 missing entries", &entries),
        ("noise after a PNG signature", &noise),
        ("a blank 3072 px PNG", &blank),
    ];
    let results = through_the_real_child(&bodies.map(|(_, body)| body), child::image_request, child::icon).await;

    for ((name, _), (run, icon)) in bodies.into_iter().zip(results) {
        assert_bounded(name, &run);
        assert!(icon.is_err(), "{name} gave an icon");
    }

    Ok(())
}

#[test]
fn the_icon_reader_limits_its_cpu_time_memory_and_descriptors_and_dumps_no_core_before_it_reads_a_body() {
    let expected = [
        ("Max cpu time", ["2", "3"]),
        ("Max core file size", ["0", "0"]),
        ("Max open files", ["0", "0"]),
    ];

    assert_limits("feeds:icon", &expected, 128 << 20);
}

#[laravel::test]
async fn the_icon_reader_gets_the_image_on_stdin_and_none_of_the_servers_environment(
    _app: Application,
) -> laravel::Result<()> {
    let body = png(&opaque(64, 64));
    let expected = [b"image\n".as_slice(), &body].concat();
    let reader = process::fake().with("* feeds:icon", |child: &Invocation| {
        process::result().output(child::icon_answer(child.input().unwrap_or_default()).unwrap())
    });

    let icon = child::icon(&body).await.unwrap();

    assert_eq!((icon.width, icon.height), (64, 64));
    reader.assert_ran_where(|child| {
        child.program() == "/proc/self/exe"
            && child.arguments() == ["feeds:icon"]
            && child.path() == Path::new("/")
            && !child.inherits_env()
            && CHILD_ENV
                .iter()
                .all(|(name, value)| child.env(name) == Some(OsStr::new(value)))
            && child.env("DATABASE_URL").is_none()
            && child.env("APP_KEY").is_none()
            && child.timeout() == Some(10.seconds().into())
            && child.input() == Some(expected.as_slice())
    });

    Ok(())
}

/// A `side` px square image in `colour` as a PNG.
fn png_as(side: u32, colour: ExtendedColorType) -> Vec<u8> {
    let bytes = vec![200; side as usize * side as usize * colour.bits_per_pixel() as usize / 8];
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&bytes, side, side, colour)
        .unwrap();

    png
}

/// An answer the icon reader could give: a header line, then `png`.
fn answer(header: &str, png: &[u8]) -> Vec<u8> {
    [header.as_bytes(), b"\n", png].concat()
}

#[laravel::test]
async fn an_icon_reader_answer_that_isnt_offprints_own_png_is_refused(_app: Application) -> laravel::Result<()> {
    let icon = png(&opaque(64, 64));
    let mut interlaced = icon.clone();
    interlaced[28] = 1;
    let mut padded = icon.clone();
    padded.resize(32 * 1024 + 1, 0);
    let sized = r#"{"Ok":[128,128]}"#;
    let answers = [
        ("a 65 px PNG", answer(sized, &png(&opaque(65, 65)))),
        ("a 15 px PNG", answer(sized, &png(&opaque(15, 15)))),
        ("a 64x32 PNG", answer(sized, &png(&opaque(64, 32)))),
        ("an RGB PNG", answer(sized, &png_as(64, ExtendedColorType::Rgb8))),
        ("a 16-bit PNG", answer(sized, &png_as(64, ExtendedColorType::Rgba16))),
        ("an interlaced PNG", answer(sized, &interlaced)),
        ("a PNG over 32 KiB", answer(sized, &padded)),
        ("a JPEG", answer(sized, &jpeg(&opaque(64, 64)))),
        ("a PNG with no header", icon.clone()),
        ("a header that isn't JSON", answer("128 128", &icon)),
        ("nothing", Vec::new()),
    ];
    let replies = Arc::new(answers.clone());
    let reader = process::fake().with("* feeds:icon", move |child: &Invocation| {
        let input = child.input().unwrap_or_default();
        let (_, reply) = replies
            .iter()
            .find(|(name, _)| input == child::image_request(name.as_bytes()))
            .unwrap();
        process::result().output(reply.clone())
    });

    for (name, _) in &answers {
        assert_eq!(child::icon(name.as_bytes()).await, Err(Refusal::BadAnswer), "{name}");
    }
    drop(reader);

    let _reader = process::fake().with("* feeds:icon", move |child: &Invocation| {
        process::result().output(match child.input().unwrap_or_default() {
            b"image\nwell-formed" => answer(sized, &icon),
            _ => answer(r#"{"Err":"TooSmall"}"#, &[]),
        })
    });
    let accepted = child::icon(b"well-formed").await.unwrap();
    assert_eq!(
        (accepted.width, accepted.height, accepted.png),
        (128, 128, png(&opaque(64, 64)))
    );
    assert_eq!(child::icon(b"tiny").await, Err(Refusal::TooSmall));

    Ok(())
}

#[laravel::test]
async fn an_icon_reader_that_cant_start_answers_too_much_runs_too_long_or_stops_gives_no_answer(
    _app: Application,
) -> laravel::Result<()> {
    let _reader = process::fake().with("* feeds:icon", |child: &Invocation| {
        // Each output is a page's valid answer, an empty list, so only the failure can make a page `None`.
        let mut verbose = b"[]".to_vec();
        verbose.resize(32 * 1024 + 65, b' ');
        // What follows the request's last line break: an image's body, or a page.
        match child.input().unwrap_or_default().rsplit(|byte| *byte == b'\n').next() {
            Some(b"unstartable") => process::result().failed_to_start(io::ErrorKind::NotFound),
            Some(b"verbose") => process::result().output(verbose),
            Some(b"slow") => process::result().output("[]").timed_out(),
            _ => process::result()
                .output("[]")
                .error_output("memory allocation of 136 bytes failed\n")
                .exit_code(134),
        }
    });
    let page = Url::parse(PAGE).unwrap();

    for body in ["unstartable", "verbose", "slow", "stopped"] {
        assert_eq!(child::icon(body.as_bytes()).await, Err(Refusal::NoAnswer), "{body}");
        assert_eq!(child::page_icons(body.as_bytes(), &page).await, None, "{body}");
    }

    Ok(())
}

/// An http(s) URL of `bytes` bytes on the page's host.
fn url_of(bytes: usize) -> String {
    let prefix = "https://blog.example.org/";
    format!("{prefix}{}", "a".repeat(bytes - prefix.len()))
}

#[laravel::test]
async fn the_icon_reader_answers_a_page_with_the_links_page_icons_gives_even_three_at_the_url_length_cap(
    _app: Application,
) -> laravel::Result<()> {
    let page = Url::parse(PAGE).unwrap();
    // A backslash stays as it is in a query, and JSON writes it as two bytes.
    let longest = |n: u32| {
        let start = format!("https://blog.example.org/{n}.png?");
        format!("{start}{}", "\\".repeat(Feed::MAX_URL_BYTES - start.len()))
    };
    let linked = format!(
        r#"<link rel="icon" href="{}" sizes="192x192"><link rel="apple-touch-icon" href="{}"><link rel="icon" href="{}">"#,
        longest(1),
        longest(2),
        longest(3)
    );
    let unlinked = "<p>No icon here.</p>";
    let reader = process::fake().with("* feeds:icon", |child: &Invocation| {
        process::result().output(child::icon_answer(child.input().unwrap_or_default()).unwrap())
    });

    let icons = child::page_icons(linked.as_bytes(), &page).await;

    let expected = links::page_icons(&linked, &page);
    assert_eq!(
        expected.iter().map(Url::as_str).collect::<Vec<_>>(),
        [longest(1), longest(2), longest(3)]
    );
    assert_eq!(icons, Some(expected));
    let written = child::icon_answer(&child::page_request(linked.as_bytes(), &page)).unwrap();
    assert!(written.len() > 2 * 3 * 2_000, "{}", written.len());
    let request = [b"page\nhttps://blog.example.org/about/\n".as_slice(), linked.as_bytes()].concat();
    reader.assert_ran_where(|child| child.arguments() == ["feeds:icon"] && child.input() == Some(request.as_slice()));
    assert_eq!(child::page_icons(unlinked.as_bytes(), &page).await, Some(Vec::new()));

    Ok(())
}

#[laravel::test]
async fn an_icon_reader_answer_to_a_page_that_isnt_a_list_of_at_most_three_web_urls_is_refused(
    _app: Application,
) -> laravel::Result<()> {
    let page = Url::parse(PAGE).unwrap();
    let list = |urls: &[&str]| serde_json::to_vec(urls).unwrap();
    let four = ["/1.png", "/2.png", "/3.png", "/4.png"].map(|path| format!("https://blog.example.org{path}"));
    let answers = [
        ("four URLs", serde_json::to_vec(&four).unwrap()),
        ("a relative URL", list(&["/favicon.png"])),
        ("a javascript: URL", list(&["javascript:alert(1)"])),
        ("a data: URL", list(&["data:image/png;base64,iVBORw0KGgo="])),
        ("an FTP URL", list(&["ftp://blog.example.org/favicon.png"])),
        ("a URL over 2048 bytes", list(&[&url_of(2_049)])),
        ("a list of numbers", b"[1, 2]".to_vec()),
        ("an object", br#"{"icons": []}"#.to_vec()),
        ("a bare URL", b"https://blog.example.org/favicon.png".to_vec()),
        ("an image's answer", answer(r#"{"Ok":[64,64]}"#, &png(&opaque(64, 64)))),
        ("nothing", Vec::new()),
    ];

    for (name, reply) in answers {
        let _reader = process::fake().with("* feeds:icon", process::result().output(reply));
        assert_eq!(child::page_icons(b"<p>A page.</p>", &page).await, None, "{name}");
    }

    let three = [
        url_of(2_048),
        "http://blog.example.org/a.ico".to_owned(),
        four[0].clone(),
    ];
    for (reply, icons) in [
        (
            serde_json::to_vec(&three).unwrap(),
            three.iter().map(|url| Url::parse(url).unwrap()).collect(),
        ),
        (b"[]".to_vec(), Vec::new()),
    ] {
        let _reader = process::fake().with("* feeds:icon", process::result().output(reply));
        assert_eq!(child::page_icons(b"<p>A page.</p>", &page).await, Some(icons));
    }

    Ok(())
}

/// A site's home page cut where a fetch cuts it, at 512 KiB, mid-markup: a head with a windows-1252 byte
/// and its icon links, one relative to the page's directory, then articles.
fn ordinary_page() -> Vec<u8> {
    let mut page = [
        r#"<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><title>"#.as_bytes(),
        b"Caf\xe9",
        r#" &#8211; Journal</title>
<link rel="stylesheet" href="/style.css"><link rel="alternate" type="application/rss+xml" href="/feed/">
<link rel="icon" href="icons/site.png" sizes="32x32"><link rel="icon" href="/favicon-192.png" sizes="192x192">
<link rel="apple-touch-icon" href="/apple-touch-icon.png"><script>window.config = {"a": "<b>"};</script>
</head><body class="home"><div class="site"><main>"#
            .as_bytes(),
    ]
    .concat();
    for n in 0.. {
        if page.len() > 512 * 1024 {
            break;
        }
        page.extend_from_slice(format!(
            r#"<article class="post" id="post-{n}"><header><h2><a href="/posts/{n}/">Post {n}: café &amp; more</a></h2>
<time datetime="2026-12-{:02}">December</time></header><div class="content"><p>Some <em>text</em> with <a href="related/{n}">a
link</a>, <code>code &lt;T&gt;</code> and <img src="/images/{n}.png" alt="Ünïcode {n}"></p><ul><li>one</li><li>two</li></ul>
<blockquote><p>Quoted “typographic” text.</p></blockquote></div></article>"#,
            n % 28 + 1
        ).as_bytes());
    }
    page.truncate(512 * 1024);

    page
}

#[laravel::test]
async fn the_icon_reader_answers_the_icon_links_of_an_ordinary_page_as_large_as_a_fetch_keeps(
    _app: Application,
) -> laravel::Result<()> {
    let (run, icons) = page_through_the_real_child(&ordinary_page()).await;

    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.errors));
    assert_bounded("the page", &run);
    assert_eq!(
        icons.unwrap().iter().map(Url::as_str).collect::<Vec<_>>(),
        [
            "https://blog.example.org/favicon-192.png",
            "https://blog.example.org/apple-touch-icon.png",
            "https://blog.example.org/about/icons/site.png",
        ]
    );

    Ok(())
}

#[laravel::test]
async fn a_page_whose_tree_blows_up_ends_the_icon_reader_and_reads_as_a_page_it_couldnt_read(
    _app: Application,
) -> laravel::Result<()> {
    // 3,000 distinct <b> that html5ever rebuilds after each of 3,000 <p>: 44 KB that cost 1.65 GiB and
    // 3.4 s when the server built its tree itself.
    let opened: String = (0..3_000).map(|i| format!("<b id={i}>")).collect();
    let page = format!(
        r#"<link rel="icon" href="/favicon.png"><p>{opened}{}"#,
        "<p>x".repeat(3_000)
    );
    assert!(page.len() < 48 * 1024, "{}", page.len());

    let (run, icons) = page_through_the_real_child(page.as_bytes()).await;

    assert!(run.status.signal().is_some(), "{}", run.status);
    assert_bounded("the page", &run);
    assert_eq!(icons, None);

    Ok(())
}
