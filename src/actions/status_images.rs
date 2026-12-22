//! The pictures of a status page. An upload itself is never kept or given out: its pixels go into a
//! new PNG, so descriptions, places, scripts and anything else in the file stay behind.

use std::io::Cursor;

use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::imageops::{self, FilterType};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, Rgba, RgbaImage};
use laravel::task;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use crate::actions::status_colour::{self as colour, Colour};
use crate::models::ImageKind;

/// A small file can claim a huge picture, so these are checked before any pixel is read.
const MAX_SIDE: u32 = 4_096;
const MAX_PIXELS: u64 = 8_000_000;
const MAX_MEMORY: u64 = 64 * 1024 * 1024;

/// Twice the size on the page, for sharp screens.
const LOGO: (u32, u32) = (880, 160);
const ICON: u32 = 192;

/// One picture at a time for the whole panel, because each can take [`MAX_MEMORY`].
static TURN: Semaphore = Semaphore::const_new(1);

#[derive(Debug)]
pub struct Cleaned {
    pub bytes: Vec<u8>,
    pub version: String,
    pub width: u32,
    pub height: u32,
    pub clear_on_light: bool,
    pub clear_on_dark: bool,
}

/// Why a file is no good, for the person who chose it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("Choose a PNG, JPEG or WebP picture.")]
    Format,
    #[error("Choose a picture of at most 4,096 pixels a side and 8 megapixels in all.")]
    TooLarge,
    #[error("This picture is damaged. Save it again as PNG and try once more.")]
    Damaged,
    #[error("This picture is empty: every pixel is transparent.")]
    Empty,
}

pub async fn clean(kind: ImageKind, bytes: Vec<u8>) -> laravel::Result<Result<Cleaned, Refused>> {
    let turn = TURN.acquire().await?;
    Ok(task::spawn_blocking(move || {
        // Held here, so a visitor who leaves does not let a second picture start beside this one.
        let _turn = turn;
        redraw(kind, &bytes)
    })
    .await?)
}

fn redraw(kind: ImageKind, bytes: &[u8]) -> Result<Cleaned, Refused> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| Refused::Format)?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)
    ) {
        return Err(Refused::Format);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_MEMORY);
    reader.limits(limits);
    let refused = |error: image::ImageError| match error {
        image::ImageError::Limits(_) => Refused::TooLarge,
        _ => Refused::Damaged,
    };
    let mut decoder = reader.into_decoder().map_err(refused)?;
    let (width, height) = decoder.dimensions();
    if width > MAX_SIDE || height > MAX_SIDE || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(Refused::TooLarge);
    }
    let orientation = decoder.orientation().map_err(refused)?;
    let picture = DynamicImage::from_decoder(decoder).map_err(refused)?.into_rgba8();

    let on_its_side = matches!(
        orientation,
        Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH
    );
    let (wide, high) = match kind {
        ImageKind::Icon => (ICON, ICON),
        ImageKind::Logo | ImageKind::LogoDark if on_its_side => (LOGO.1, LOGO.0),
        ImageKind::Logo | ImageKind::LogoDark => LOGO,
    };
    let mut picture = DynamicImage::ImageRgba8(fit(picture, wide, high));
    picture.apply_orientation(orientation);
    let mut picture = picture.into_rgba8();
    if kind == ImageKind::Icon {
        picture = square(&picture);
    }

    let (clear_on_light, clear_on_dark) = clear_on(&picture).ok_or(Refused::Empty)?;
    let (width, height) = picture.dimensions();
    let mut png = Vec::new();
    picture
        .write_with_encoder(PngEncoder::new_with_quality(
            &mut png,
            CompressionType::Best,
            PngFilter::Adaptive,
        ))
        .map_err(refused)?;
    Ok(Cleaned {
        version: hex::encode(&Sha256::digest(&png)[..8]),
        bytes: png,
        width,
        height,
        clear_on_light,
        clear_on_dark,
    })
}

/// Makes a picture smaller to fit, never larger.
fn fit(mut picture: RgbaImage, wide: u32, high: u32) -> RgbaImage {
    let (width, height) = picture.dimensions();
    let scale = (f64::from(wide) / f64::from(width)).min(f64::from(high) / f64::from(height));
    if scale >= 1.0 {
        return picture;
    }
    // Without this, the hidden colour of transparent pixels makes a line around the shape.
    for pixel in picture.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = (u16::from(*channel) * alpha / 255) as u8;
        }
    }
    let to = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
    let mut small = imageops::resize(&picture, to(width), to(height), FilterType::Lanczos3);
    for pixel in small.pixels_mut() {
        let alpha = u16::from(pixel[3]).max(1);
        for channel in &mut pixel.0[..3] {
            *channel = (u16::from(*channel) * 255 / alpha).min(255) as u8;
        }
    }
    small
}

/// Puts a picture in the middle of a square, so a browser does not stretch it.
fn square(picture: &RgbaImage) -> RgbaImage {
    let (width, height) = picture.dimensions();
    let side = width.max(height);
    let mut square = RgbaImage::from_pixel(side, side, Rgba([0; 4]));
    imageops::replace(
        &mut square,
        picture,
        i64::from((side - width) / 2),
        i64::from((side - height) / 2),
    );
    square
}

/// Whether most of what is visible stands out from a light and from a dark page.
fn clear_on(picture: &RgbaImage) -> Option<(bool, bool)> {
    let (light, dark) = (colour::LIGHT.canvas.luminance(), colour::DARK.canvas.luminance());
    let (mut visible, mut lost_on_light, mut lost_on_dark) = (0.0, 0.0, 0.0);
    for &Rgba([red, green, blue, alpha]) in picture.pixels() {
        if alpha == 0 {
            continue;
        }
        let alpha = f64::from(alpha);
        let luminance = Colour(red, green, blue).luminance();
        visible += alpha;
        if colour::ratio(luminance, light) < 3.0 {
            lost_on_light += alpha;
        }
        if colour::ratio(luminance, dark) < 3.0 {
            lost_on_dark += alpha;
        }
    }
    (visible > 0.0).then_some((lost_on_light < visible * 0.4, lost_on_dark < visible * 0.4))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(width: u32, height: u32, pixel: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(width, height, Rgba(pixel))
    }

    fn encoded(picture: &RgbaImage, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        match format {
            ImageFormat::Jpeg => DynamicImage::from(picture.clone())
                .into_rgb8()
                .write_to(&mut bytes, format),
            _ => picture.write_to(&mut bytes, format),
        }
        .expect("an encoded picture");
        bytes.into_inner()
    }

    fn png(picture: &RgbaImage) -> Vec<u8> {
        encoded(picture, ImageFormat::Png)
    }

    /// A part of a PNG file, with its length and checksum.
    fn chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let named = [name.as_slice(), data].concat();
        let checksum = !named.iter().fold(u32::MAX, |mut crc, byte| {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
            }
            crc
        });
        let length = u32::try_from(data.len()).expect("a short chunk");
        [
            length.to_be_bytes().as_slice(),
            &named,
            checksum.to_be_bytes().as_slice(),
        ]
        .concat()
    }

    /// The header is the first chunk, right behind the 8 bytes every PNG starts with.
    const HEADER: std::ops::Range<usize> = 8..33;

    /// A tiny PNG with another size in its header.
    fn claiming(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = png(&picture(4, 4, [9, 9, 9, 255]));
        let rest = bytes[24..29].to_vec();
        let header = [width.to_be_bytes().as_slice(), &height.to_be_bytes(), &rest].concat();
        bytes.splice(HEADER, chunk(b"IHDR", &header));
        bytes
    }

    #[test]
    fn a_small_file_that_claims_a_huge_picture_is_refused_from_its_header() {
        for (width, height) in [(60_000, 60_000), (4_097, 10), (10, 4_097), (4_000, 4_000)] {
            let refused = redraw(ImageKind::Logo, &claiming(width, height));
            assert_eq!(refused.err(), Some(Refused::TooLarge), "{width} x {height}");
        }
    }

    #[test]
    fn only_whole_png_jpeg_and_webp_files_pass() {
        let logo = picture(60, 20, [11, 83, 148, 255]);
        for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP] {
            let cleaned = redraw(ImageKind::Logo, &encoded(&logo, format)).expect("a clean picture");
            assert_eq!((cleaned.width, cleaned.height), (60, 20));
            assert!(cleaned.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        }
        for (file, expected) in [
            (
                b"<svg xmlns='http://www.w3.org/2000/svg'><script>x</script></svg>".to_vec(),
                Refused::Format,
            ),
            (b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".to_vec(), Refused::Format),
            (b"BM000000000000".to_vec(), Refused::Format),
            (Vec::new(), Refused::Format),
            (png(&logo)[..60].to_vec(), Refused::Damaged),
            (png(&picture(9, 9, [255, 255, 255, 0])), Refused::Empty),
        ] {
            assert_eq!(redraw(ImageKind::Logo, &file).err(), Some(expected));
        }
    }

    #[test]
    fn nothing_but_the_pixels_is_kept() {
        let mut file = png(&picture(8, 8, [200, 30, 30, 255]));
        file.splice(HEADER.end..HEADER.end, chunk(b"tEXt", b"Comment\0secret"));
        file.extend_from_slice(b"<script>alert(1)</script>");
        let cleaned = redraw(ImageKind::Logo, &file).expect("a clean picture");
        for left in [b"secret".as_slice(), b"<script>", b"tEXt"] {
            assert!(!cleaned.bytes.windows(left.len()).any(|part| part == left));
        }
    }

    #[test]
    fn a_photo_is_turned_the_way_the_camera_says() {
        let mut jpeg = encoded(&picture(40, 20, [200, 30, 30, 255]), ImageFormat::Jpeg);
        // Exif with one field: orientation 6, a quarter turn.
        let exif = b"\xff\xe1\x00\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        jpeg.splice(2..2, exif.iter().copied());
        let cleaned = redraw(ImageKind::Logo, &jpeg).expect("a clean picture");
        assert_eq!((cleaned.width, cleaned.height), (20, 40));
        assert!(!cleaned.bytes.windows(4).any(|part| part == b"Exif"));
    }

    #[test]
    fn large_pictures_get_smaller_and_icons_become_square() {
        let size = |kind, width, height| {
            let cleaned = redraw(kind, &png(&picture(width, height, [9, 9, 9, 255]))).expect("a clean picture");
            (cleaned.width, cleaned.height)
        };
        assert_eq!(size(ImageKind::Logo, 1_760, 200), (880, 100));
        assert_eq!(size(ImageKind::Logo, 1_000, 1_000), (160, 160));
        assert_eq!(size(ImageKind::Logo, 40, 10), (40, 10));
        assert_eq!(size(ImageKind::Icon, 400, 200), (192, 192));
        assert_eq!(size(ImageKind::Icon, 32, 32), (32, 32));
        assert_eq!(size(ImageKind::Logo, 4_000, 1), (880, 1));
    }

    #[test]
    fn it_knows_where_a_logo_cannot_be_seen() {
        let clear = |pixel| clear_on(&picture(4, 4, pixel)).expect("something visible");
        assert_eq!(clear([0, 0, 0, 255]), (true, false));
        assert_eq!(clear([255, 255, 255, 255]), (false, true));
        assert_eq!(clear([200, 80, 40, 255]), (true, true));

        // Black words beside a yellow sign: the words are lost on a dark page.
        let mut mixed = picture(10, 1, [0, 0, 0, 255]);
        for x in 0..5 {
            mixed.put_pixel(x, 0, Rgba([255, 210, 0, 255]));
        }
        assert_eq!(clear_on(&mixed), Some((false, false)));
    }
}
