mod support;

use app::actions::feeds::icons::image::{Refusal, normalize};
use image::codecs::ico::IcoEncoder;
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
use support::{bmp_ico, jpeg, opaque, pixels, png, png_declaring, zlib_zeros};

#[test]
fn a_512_px_png_gives_a_64_px_icon() {
    let icon = normalize(&png(&opaque(512, 512))).unwrap();

    assert_eq!((icon.width, icon.height), (512, 512));
    assert_eq!(pixels(&icon).dimensions(), (64, 64));
}

#[test]
fn a_16_px_ico_gives_its_own_pixels() {
    let source = opaque(16, 16);
    let mut png_ico = Vec::new();
    IcoEncoder::new(&mut png_ico)
        .write_image(source.as_raw(), 16, 16, ExtendedColorType::Rgba8)
        .unwrap();

    for ico in [bmp_ico(&source), png_ico] {
        let icon = normalize(&ico).unwrap();

        assert_eq!((icon.width, icon.height), (16, 16));
        assert_eq!(pixels(&icon), source);
    }
}

#[test]
fn a_large_jpeg_gives_a_64_px_icon() {
    let icon = normalize(&jpeg(&opaque(1024, 1024))).unwrap();

    assert_eq!((icon.width, icon.height), (1024, 1024));
    let pixels = pixels(&icon);
    assert_eq!(pixels.dimensions(), (64, 64));
    assert!(pixels.pixels().all(|pixel| pixel[3] == 255));
}

#[test]
fn a_webp_gives_its_own_pixels() {
    let source = opaque(32, 32);
    let mut webp = Vec::new();
    WebPEncoder::new_lossless(&mut webp)
        .write_image(source.as_raw(), 32, 32, ExtendedColorType::Rgba8)
        .unwrap();

    let icon = normalize(&webp).unwrap();

    assert_eq!(pixels(&icon), source);
}

#[test]
fn a_40_by_30_source_is_centred_on_a_40_px_square() {
    let source = opaque(40, 30);

    let icon = normalize(&png(&source)).unwrap();

    assert_eq!((icon.width, icon.height), (40, 30));
    let pixels = pixels(&icon);
    assert_eq!(pixels.dimensions(), (40, 40));
    for (x, y, pixel) in pixels.enumerate_pixels() {
        match y {
            5..35 => assert_eq!(*pixel, *source.get_pixel(x, y - 5), "({x}, {y})"),
            _ => assert_eq!(pixel[3], 0, "({x}, {y})"),
        }
    }
}

#[test]
fn banners_tiny_or_blank_images_and_other_formats_give_no_icon() {
    let gif = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\xff\xff\x00\x00\x00!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";
    let svg =
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><circle cx="32" cy="32" r="32"/></svg>"#;
    let html = b"<!doctype html><html><head><title>Not found</title></head><body>Not found</body></html>";
    let mut bmp = b"BM\x3a\x00\x00\x00\x00\x00\x00\x00\x36\x00\x00\x00\x28\x00\x00\x00".to_vec();
    bmp.extend([1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 24, 0]);
    bmp.extend([0; 28]);
    let avif = b"\x00\x00\x00\x1cftypavif\x00\x00\x00\x00avifmif1miaf";

    for (name, body, refusal) in [
        ("a 600x144 banner", png(&opaque(600, 144)), Refusal::NotSquare),
        ("an 88x31 button", png(&opaque(88, 31)), Refusal::NotSquare),
        ("a 49x32 image", png(&opaque(49, 32)), Refusal::NotSquare),
        ("an 8x8 image", png(&opaque(8, 8)), Refusal::TooSmall),
        (
            "a transparent image",
            png(&RgbaImage::new(64, 64)),
            Refusal::Transparent,
        ),
        (
            "a transparent image of runs of zeros",
            png_declaring(64, &zlib_zeros((1 + 64 * 4) * 64)),
            Refusal::Transparent,
        ),
        ("a GIF", gif.to_vec(), Refusal::NotAnImage),
        ("an SVG", svg.to_vec(), Refusal::NotAnImage),
        ("an HTML page", html.to_vec(), Refusal::NotAnImage),
        ("a BMP", bmp, Refusal::NotAnImage),
        ("an AVIF", avif.to_vec(), Refusal::NotAnImage),
        ("an empty body", Vec::new(), Refusal::NotAnImage),
    ] {
        assert_eq!(normalize(&body), Err(refusal), "{name}");
    }
}

#[test]
fn an_image_at_1_5_to_1_gives_an_icon() {
    let icon = normalize(&png(&opaque(48, 32))).unwrap();

    assert_eq!((icon.width, icon.height), (48, 32));
}

#[test]
fn a_png_over_3072_px_a_side_is_refused_before_it_decodes_and_one_of_3072_px_is_read() {
    let blank = |side: u32| png_declaring(side, &zlib_zeros((1 + side as usize * 4) * side as usize));

    for (name, body) in [
        ("a PNG declaring 100000 px", png_declaring(100_000, &zlib_zeros(1))),
        ("a blank 3073 px PNG, which fits the memory limit", blank(3073)),
    ] {
        assert_eq!(normalize(&body), Err(Refusal::Undecodable), "{name}");
    }
    assert_eq!(normalize(&blank(3072)), Err(Refusal::Transparent));
}

#[test]
fn a_white_disc_on_transparency_keeps_no_dark_fringe_when_downscaled() {
    for size in [512, 200] {
        let radius = size as f32 / 2.0;
        let disc = RgbaImage::from_fn(size, size, |x, y| {
            let (dx, dy) = (x as f32 + 0.5 - radius, y as f32 + 0.5 - radius);
            if dx.hypot(dy) < radius - 4.0 {
                Rgba([255, 255, 255, 255])
            } else {
                Rgba([0, 0, 0, 0])
            }
        });

        let pixels = pixels(&normalize(&png(&disc)).unwrap());

        assert_eq!(pixels.dimensions(), (64, 64));
        assert!(
            pixels.pixels().any(|pixel| (1..255).contains(&pixel[3])),
            "{size} px: the edge is blended"
        );
        for (x, y, pixel) in pixels.enumerate_pixels().filter(|(_, _, pixel)| pixel[3] > 0) {
            assert!(
                pixel.0[..3].iter().all(|&channel| channel >= 250),
                "{size} px: ({x}, {y}) is {pixel:?}"
            );
        }
    }
}
