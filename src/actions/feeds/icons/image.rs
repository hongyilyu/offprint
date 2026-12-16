//! Re-encoding a fetched image as offprint's own small PNG, so no publisher byte is ever stored or
//! served. This decodes untrusted images, so it runs only in the `feeds:icon` child.

use std::io::Cursor;

use image::codecs::png::PngEncoder;
use image::imageops::{self, FilterType};
use image::{DynamicImage, ExtendedColorType, ImageEncoder, ImageFormat, ImageReader, Limits, RgbaImage};
use serde::{Deserialize, Serialize};

use super::TARGET_PX;

/// The shortest side a source may have.
pub const MIN_SOURCE_PX: u32 = 16;
/// The most a stored PNG may hold. A 64 px RGBA image can't reach 17 KB even when incompressible, so
/// this never refuses a real icon.
pub const MAX_PNG_BYTES: usize = 32 * 1024;
const MAX_SOURCE_PX: u32 = 3072;
const MAX_DECODE_BYTES: u64 = 64 * 1024 * 1024;
/// A source longer than this is first box-filtered down to `THUMBNAIL_PX`, which keeps the final
/// filter's work small whatever the source's size.
const THUMBNAIL_ABOVE_PX: u32 = 256;
const THUMBNAIL_PX: u32 = 128;

/// An image re-encoded as offprint's own PNG: square, RGBA, `min(64, the source's long side)` px on a
/// side, and the size the source decoded to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Icon {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Why a fetched image gives no icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    /// Its first bytes aren't a PNG, ICO, JPEG or WebP image.
    NotAnImage,
    /// It doesn't decode, or not within the size and memory a decode may take.
    Undecodable,
    /// Its short side is under 16 px.
    TooSmall,
    /// Its long side is over 1.5 times its short side, as a banner's is.
    NotSquare,
    /// Every pixel is fully transparent.
    Transparent,
    /// The icon reader gave no answer, because it couldn't start, hit one of its limits or ran past its
    /// wait.
    NoAnswer,
    /// The icon reader answered with something other than offprint's own PNG.
    BadAnswer,
}

/// The format of an image from its first bytes, whatever its Content-Type says, when it's one offprint
/// decodes. GIF, SVG, AVIF, BMP, TIFF and HTML are none, so no decoder ever sees them.
fn sniff(body: &[u8]) -> Option<ImageFormat> {
    if body.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if body.starts_with(&[0, 0, 1, 0]) {
        Some(ImageFormat::Ico)
    } else if body.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(ImageFormat::Jpeg)
    } else if body.len() >= 12 && body.starts_with(b"RIFF") && &body[8..12] == b"WEBP" {
        Some(ImageFormat::WebP)
    } else {
        None
    }
}

/// Decode a fetched image and re-encode it as offprint's own PNG, or say why it gives no icon.
///
/// A source at or under 64 px isn't resampled. A larger one is filtered on premultiplied alpha, so a
/// transparent edge keeps its colour rather than darkening towards the transparent black around it.
pub fn normalize(body: &[u8]) -> Result<Icon, Refusal> {
    let format = sniff(body).ok_or(Refusal::NotAnImage)?;
    let mut reader = ImageReader::with_format(Cursor::new(body), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_PX);
    limits.max_image_height = Some(MAX_SOURCE_PX);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|_| Refusal::Undecodable)?;

    let (width, height) = (decoded.width(), decoded.height());
    let (short, long) = (width.min(height), width.max(height));
    if short < MIN_SOURCE_PX {
        return Err(Refusal::TooSmall);
    }
    if long * 2 > short * 3 {
        return Err(Refusal::NotSquare);
    }
    let mut pixels = decoded.into_rgba8();
    if pixels.pixels().all(|pixel| pixel[3] == 0) {
        return Err(Refusal::Transparent);
    }

    let side = long.min(TARGET_PX);
    if long > TARGET_PX {
        premultiply(&mut pixels);
        let mut scaled = DynamicImage::ImageRgba8(pixels);
        if long > THUMBNAIL_ABOVE_PX {
            scaled = scaled.thumbnail(THUMBNAIL_PX, THUMBNAIL_PX);
        }
        pixels = scaled.resize(side, side, FilterType::CatmullRom).into_rgba8();
        unpremultiply(&mut pixels);
    }
    let mut canvas = RgbaImage::new(side, side);
    imageops::replace(
        &mut canvas,
        &pixels,
        i64::from((side - pixels.width()) / 2),
        i64::from((side - pixels.height()) / 2),
    );

    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(canvas.as_raw(), side, side, ExtendedColorType::Rgba8)
        .expect("an RGBA image encodes as a PNG in memory");

    Ok(Icon { png, width, height })
}

fn premultiply(pixels: &mut RgbaImage) {
    for pixel in pixels.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
}

fn unpremultiply(pixels: &mut RgbaImage) {
    for pixel in pixels.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = match alpha {
                0 => 0,
                _ => ((u16::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8,
            };
        }
    }
}
