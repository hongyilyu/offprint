mod support;

use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use app::actions::feeds::child;
use app::actions::feeds::icons::image::{Icon, Refusal};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use laravel::process::{self, Invocation};
use laravel::testing::prelude::*;
use support::{
    CHILD_ENV, ChildRun, bmp_ico, faked, ico_of, jpeg, limit, limits_of, opaque, pixels, png, png_chunk, png_declaring,
    run_child, zlib_zeros,
};

/// How long the server waits for the icon reader.
const WAIT: Duration = Duration::from_secs(10);
/// The most an icon reader may hold: the 128 MiB it may map beyond what it starts with, and the start.
const CHILD_PEAK_BOUND: u64 = (128 + 64) * 1024 * 1024;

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

/// Run each body through the real icon reader, then ask the server's side for each body's icon from
/// the run made on it.
async fn through_the_real_child(bodies: &[&[u8]]) -> Vec<(ChildRun, Result<Icon, Refusal>)> {
    let runs = Arc::new(
        bodies
            .iter()
            .map(|body| run_child(env!("CARGO_BIN_EXE_offprint"), "feeds:icon", child::image_request(body)))
            .collect::<Vec<_>>(),
    );
    let fake = replaying(&runs);
    let mut icons = Vec::new();
    for body in bodies {
        icons.push(child::icon(body).await);
    }
    drop(fake);

    Arc::into_inner(runs).unwrap().into_iter().zip(icons).collect()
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

    let results = through_the_real_child(&[&large, &photo, &favicon]).await;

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

    let [(run, icon)] = <[_; 1]>::try_from(through_the_real_child(&[&ico]).await).unwrap();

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
    let blank = png_declaring(3072, &zlib_zeros((1 + 3072 * 4) * 3072));
    let bodies: [(&str, &[u8]); 5] = [
        ("a PNG declaring 100000 px", &declared),
        ("a WebP declaring 16383 px", &webp),
        ("an ICO of 65535 missing entries", &entries),
        ("noise after a PNG signature", &noise),
        ("a blank 3072 px PNG", &blank),
    ];
    let results = through_the_real_child(&bodies.map(|(_, body)| body)).await;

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
    let (limits, budget) = limits_of("feeds:icon", &expected);

    for (name, values) in expected {
        assert_eq!(limit(&limits, name), values, "{limits}");
    }
    assert!(
        budget.abs_diff(128 << 20) <= 1 << 20,
        "the icon reader may map {budget} bytes more than it maps once started, not 128 MiB: {limits}"
    );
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
        match child.input().unwrap_or_default() {
            b"image\nunstartable" => process::result().failed_to_start(io::ErrorKind::NotFound),
            b"image\nverbose" => process::result().output(vec![b' '; 32 * 1024 + 65]),
            b"image\nslow" => process::result().timed_out(),
            _ => process::result()
                .error_output("memory allocation of 136 bytes failed\n")
                .exit_code(134),
        }
    });

    for body in ["unstartable", "verbose", "slow", "stopped"] {
        assert_eq!(child::icon(body.as_bytes()).await, Err(Refusal::NoAnswer), "{body}");
    }

    Ok(())
}
