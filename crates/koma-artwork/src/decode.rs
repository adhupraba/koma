//! Header-first bounded artwork decoding and aspect-preserving resize buckets (ADR-0026).

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageError, ImageFormat, ImageReader, Limits};

use crate::ArtworkError;

/// Maximum accepted image width or height in pixels (ADR-0026).
pub const MAX_IMAGE_DIM: u32 = 8192;

/// Maximum accepted decoded RGBA8 buffer size in bytes (32 MiB, ADR-0026).
pub const MAX_DECODED_BYTES: usize = 32 * 1024 * 1024;

/// Physical display role controlling the resize target before caching.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SizeBucket {
    /// Horizontal home shelf card.
    Shelf,
    /// Library grid card.
    Grid,
    /// Hero or detail poster.
    Hero,
    /// Full-width backdrop image.
    Backdrop,
    /// Episode thumbnail still.
    Still,
    /// Cast or crew portrait.
    Profile,
}

impl SizeBucket {
    /// Logical bounding box `(width, height)` in pixels at scale `1.0`.
    #[must_use]
    pub const fn max_box_logical(self) -> (u32, u32) {
        match self {
            Self::Shelf => (200, 300),
            Self::Grid => (260, 390),
            Self::Hero => (640, 960),
            Self::Backdrop => (1920, 1080),
            Self::Still => (480, 270),
            Self::Profile => (180, 180),
        }
    }
}

/// Computes the physical target bounding box for `bucket` at `scale`, clamped to `[1.0, 4.0]` and
/// [`MAX_IMAGE_DIM`].
#[must_use]
pub fn target_pixels(bucket: SizeBucket, scale: f32) -> (u32, u32) {
    let factor = if scale.is_finite() {
        scale.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let (lw, lh) = bucket.max_box_logical();
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    // Guarded: `factor` is finite in `[1.0, 4.0]` and logical box values are small positive integers.
    let w = ((lw as f32 * factor).round() as u32).clamp(1, MAX_IMAGE_DIM);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    // Guarded: `factor` is finite in `[1.0, 4.0]` and logical box values are small positive integers.
    let h = ((lh as f32 * factor).round() as u32).clamp(1, MAX_IMAGE_DIM);
    (w, h)
}

/// Decoded RGBA8 image buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedImage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Packed `RGBA8` pixels (`width * height * 4` bytes).
    pub rgba: Vec<u8>,
}

/// Checks image dimensions against [`MAX_IMAGE_DIM`] and [`MAX_DECODED_BYTES`].
pub(crate) fn check_dimensions(width: u32, height: u32) -> Result<(), ArtworkError> {
    if width == 0 || height == 0 || width > MAX_IMAGE_DIM || height > MAX_IMAGE_DIM {
        return Err(ArtworkError::Limit);
    }
    let decoded = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(4);
    if decoded > MAX_DECODED_BYTES as u64 {
        return Err(ArtworkError::Limit);
    }
    Ok(())
}

fn strict_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIM);
    limits.max_image_height = Some(MAX_IMAGE_DIM);
    limits.max_alloc = Some(MAX_DECODED_BYTES as u64);
    limits
}

fn map_image_error(err: &ImageError) -> ArtworkError {
    match err {
        ImageError::Limits(_) => ArtworkError::Limit,
        _ => ArtworkError::InvalidImage,
    }
}

/// Decodes JPEG, PNG or WebP bytes, after their size was checked from the header (ADR-0026).
fn decode(bytes: &[u8]) -> Result<DynamicImage, ArtworkError> {
    let Some((mut reader, format)) = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.format().map(|f| (r, f)))
    else {
        return Err(ArtworkError::InvalidImage);
    };
    if !matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
    ) {
        return Err(ArtworkError::InvalidImage);
    }
    reader.limits(strict_limits());
    let (width, height) = reader
        .into_dimensions()
        .map_err(|err| map_image_error(&err))?;
    check_dimensions(width, height)?;

    let mut decoder = ImageReader::new(Cursor::new(bytes));
    decoder.set_format(format);
    decoder.limits(strict_limits());

    decoder.decode().map_err(|err| map_image_error(&err))
}

/// Decodes JPEG, PNG, or WebP bytes with header-first ADR-0026 limits and downscales to fit `bucket` at `scale`.
///
/// Never upscales smaller images.
///
/// # Errors
/// Returns [`ArtworkError::Limit`] when dimensions or decoded RGBA8 size exceed limits, and
/// [`ArtworkError::InvalidImage`] for unsupported formats or corrupt data.
pub fn decode_and_resize(
    bytes: &[u8],
    bucket: SizeBucket,
    scale: f32,
) -> Result<DecodedImage, ArtworkError> {
    let img = decode(bytes)?;
    let (tw, th) = target_pixels(bucket, scale);
    let resized = if img.width().saturating_sub(tw) != 0 || img.height().saturating_sub(th) != 0 {
        img.resize(tw, th, FilterType::Triangle)
    } else {
        img
    };
    let rgba = resized.to_rgba8();
    Ok(DecodedImage {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

/// A picture that is wider or higher than this is stored smaller.
const KEPT_DIM: u32 = 1920;

/// A picture of more bytes than this is written again.
const KEPT_BYTES: usize = 2 * 1024 * 1024;

/// The quality of a picture that is written again as JPEG.
const KEPT_QUALITY: u8 = 90;

/// A smaller copy of a picture that is too large to store as it is: `None` when it fits into 1920 x 1920 px and has at
/// most 2 MiB, or when the copy would not be shorter.
///
/// # Errors
/// As [`decode_and_resize`].
pub(crate) fn shrink(bytes: &[u8]) -> Result<Option<Vec<u8>>, ArtworkError> {
    let image = decode(bytes)?;
    let too_large = image.width() > KEPT_DIM || image.height() > KEPT_DIM;
    if !too_large && bytes.len() <= KEPT_BYTES {
        return Ok(None);
    }
    // `resize` would also make a small picture larger.
    let image = if too_large {
        image.resize(KEPT_DIM, KEPT_DIM, FilterType::Triangle)
    } else {
        image
    };
    Ok(write_small(&image).filter(|smaller| smaller.len() < bytes.len()))
}

/// The picture as JPEG, or as PNG when a pixel of it lets what is behind it shine through.
fn write_small(image: &DynamicImage) -> Option<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    let pixels = image.to_rgba8();
    let written = if pixels.pixels().any(|pixel| pixel.0[3] < u8::MAX) {
        pixels.write_to(&mut out, ImageFormat::Png)
    } else {
        image
            .to_rgb8()
            .write_with_encoder(JpegEncoder::new_with_quality(&mut out, KEPT_QUALITY))
    };
    written.ok().map(|()| out.into_inner())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb, Rgba};

    /// `bytes` with zeros behind them up to `len`, which decoders do not read.
    pub(crate) fn padded(mut bytes: Vec<u8>, len: usize) -> Vec<u8> {
        assert!(bytes.len() <= len);
        bytes.resize(len, 0);
        bytes
    }

    const MIB_2: usize = 2 * 1024 * 1024;

    fn shrunk(bytes: &[u8]) -> (ImageFormat, image::DynamicImage) {
        let smaller = shrink(bytes).unwrap().expect("a smaller copy");
        assert!(smaller.len() < bytes.len());
        (
            image::guess_format(&smaller).unwrap(),
            image::load_from_memory(&smaller).unwrap(),
        )
    }

    #[test]
    fn a_picture_larger_than_1920_px_is_made_to_fit() {
        for (width, height) in [(1920, 16), (16, 1920)] {
            let bytes = padded(make_png(width, height, [9, 9, 9, 255]), 20_000);
            assert_eq!(shrink(&bytes), Ok(None), "{width} x {height}");
        }
        for (size, fitted) in [
            ((1921, 16), (1920, 16)),
            ((16, 1921), (16, 1920)),
            ((3840, 32), (1920, 16)),
        ] {
            let bytes = padded(make_png(size.0, size.1, [9, 9, 9, 255]), 20_000);
            let (format, image) = shrunk(&bytes);
            assert_eq!(format, ImageFormat::Jpeg);
            assert_eq!((image.width(), image.height()), fitted, "{size:?}");
        }
        // The longest and thinnest that is accepted.
        let thin = padded(make_png(8192, 1, [9, 9, 9, 255]), 20_000);
        assert_eq!(shrunk(&thin).1.width(), 1920);
    }

    #[test]
    fn a_picture_of_more_than_2_mib_is_written_again_in_its_size() {
        let small = make_png(64, 32, [200, 100, 50, 255]);
        assert_eq!(shrink(&padded(small.clone(), MIB_2)), Ok(None));
        let bytes = padded(small, MIB_2 + 1);
        let pixels = image::load_from_memory(&bytes).unwrap().to_rgb8();
        let mut expected = Vec::new();
        pixels
            .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut expected,
                90,
            ))
            .unwrap();
        assert_eq!(shrink(&bytes), Ok(Some(expected)));
    }

    #[test]
    fn a_transparent_picture_stays_transparent() {
        // The right half lets the room shine through, and a picture that only could is written as JPEG.
        for (alpha, format) in [(254, ImageFormat::Png), (255, ImageFormat::Jpeg)] {
            let pixels = ImageBuffer::from_fn(1921, 16, |x, _| {
                Rgba([200u8, 100, 50, if x < 960 { 255 } else { alpha }])
            });
            let mut bytes = Cursor::new(Vec::new());
            pixels.write_to(&mut bytes, ImageFormat::Png).unwrap();
            let (written, image) = shrunk(&padded(bytes.into_inner(), 100_000));
            assert_eq!(written, format);
            assert_eq!(image.to_rgba8().get_pixel(1900, 8).0[3], alpha);
        }
    }

    #[test]
    fn a_smaller_copy_that_is_longer_is_not_used() {
        // A few hundred bytes as PNG, more as JPEG.
        let bytes = make_png(4000, 1, [9, 9, 9, 255]);
        assert!(bytes.len() < 300);
        assert_eq!(shrink(&bytes), Ok(None));
    }

    #[test]
    fn a_copy_that_is_as_long_as_the_picture_is_not_used() {
        let large = make_png(1921, 16, [9, 9, 9, 255]);
        let copy = shrink(&padded(large.clone(), 20_000)).unwrap().unwrap();
        assert_eq!(shrink(&padded(large.clone(), copy.len())), Ok(None));
        assert_eq!(shrink(&padded(large, copy.len() + 1)), Ok(Some(copy)));
    }

    #[test]
    fn what_cannot_be_decoded_is_not_shrunk() {
        let mut jpeg = Cursor::new(Vec::new());
        ImageBuffer::from_pixel(16, 16, Rgb([30u8, 60, 90]))
            .write_to(&mut jpeg, ImageFormat::Jpeg)
            .unwrap();
        assert_eq!(shrink(&jpeg.into_inner()), Ok(None));
        assert_eq!(shrink(b"not a picture"), Err(ArtworkError::InvalidImage));
        assert_eq!(
            shrink(&make_png(8193, 1, [9, 9, 9, 255])),
            Err(ArtworkError::Limit)
        );
    }

    pub(crate) fn make_png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        let img = ImageBuffer::from_pixel(width, height, Rgba(color));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_picture_that_would_need_more_than_32_mib_is_refused() {
        // One byte a pixel as it is read from the file, four when it is shown.
        let mut bytes = Cursor::new(Vec::new());
        image::GrayImage::new(3600, 2600)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        let bytes = bytes.into_inner();
        assert_eq!(shrink(&bytes).err(), Some(ArtworkError::Limit));
        let shown = decode_and_resize(&bytes, SizeBucket::Shelf, 1.0);
        assert_eq!(shown.err(), Some(ArtworkError::Limit));
    }

    #[test]
    fn target_pixels_clamps_scale_and_covers_buckets() {
        assert_eq!(target_pixels(SizeBucket::Shelf, 1.0), (200, 300));
        assert_eq!(target_pixels(SizeBucket::Grid, 2.0), (520, 780));
        assert_eq!(target_pixels(SizeBucket::Hero, 0.5), (640, 960));
        assert_eq!(target_pixels(SizeBucket::Backdrop, 10.0), (7680, 4320));
        assert_eq!(target_pixels(SizeBucket::Still, f32::NAN), (480, 270));
        assert_eq!(target_pixels(SizeBucket::Still, f32::INFINITY), (480, 270));
        assert_eq!(target_pixels(SizeBucket::Profile, -1.0), (180, 180));
        assert_eq!(target_pixels(SizeBucket::Shelf, 0.0), (200, 300));
    }

    #[test]
    fn decodes_resizes_and_rejects_limits_and_bad_formats() {
        let small = make_png(64, 32, [20, 40, 80, 255]);
        let decoded = decode_and_resize(&small, SizeBucket::Shelf, 1.0).unwrap();
        assert_eq!((decoded.width, decoded.height), (64, 32));
        assert_eq!(decoded.rgba.len(), 64 * 32 * 4);

        let large = make_png(400, 600, [100, 120, 140, 255]);
        let downscaled = decode_and_resize(&large, SizeBucket::Shelf, 1.0).unwrap();
        assert_eq!((downscaled.width, downscaled.height), (200, 300));

        let wide = make_png(600, 200, [10, 20, 30, 255]);
        let down_wide = decode_and_resize(&wide, SizeBucket::Profile, 1.0).unwrap();
        assert_eq!(down_wide.width, 180);
        assert!(down_wide.height < 180);

        // BMP magic header is guessed as ImageFormat::Bmp and rejected before full decode.
        let bmp = b"BM\x3a\x00\x00\x00\x00\x00\x00\x00\x36\x00\x00\x00";
        assert_eq!(
            decode_and_resize(bmp, SizeBucket::Shelf, 1.0),
            Err(ArtworkError::InvalidImage)
        );
        assert_eq!(
            decode_and_resize(b"not an image", SizeBucket::Shelf, 1.0),
            Err(ArtworkError::InvalidImage)
        );
        assert_eq!(
            decode_and_resize(
                &[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'],
                SizeBucket::Shelf,
                1.0
            ),
            Err(ArtworkError::InvalidImage)
        );

        // Craft a valid PNG IHDR + empty IDAT chunk claiming 4000x4000 RGBA8 (64 MiB > 32 MiB limit).
        let crc32 = |data: &[u8]| {
            let mut crc = u32::MAX;
            for &byte in data {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ (0xedb8_8320 & (0u32.wrapping_sub(crc & 1)));
                }
            }
            (!crc).to_be_bytes()
        };
        let mut ihdr = Vec::from(&b"IHDR"[..]);
        ihdr.extend_from_slice(&4000u32.to_be_bytes());
        ihdr.extend_from_slice(&4000u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // bit depth, RGBA, comp, filter, interlace
        let mut bomb = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
        bomb.extend_from_slice(&13u32.to_be_bytes());
        bomb.extend_from_slice(&ihdr);
        bomb.extend_from_slice(&crc32(&ihdr));
        bomb.extend_from_slice(&0u32.to_be_bytes());
        bomb.extend_from_slice(b"IDAT");
        bomb.extend_from_slice(&crc32(b"IDAT"));
        assert_eq!(
            decode_and_resize(&bomb, SizeBucket::Shelf, 1.0),
            Err(ArtworkError::Limit)
        );
        // Valid-dimension PNG header with empty IDAT fails inside `decode()`.
        let mut bad_body_ihdr = Vec::from(&b"IHDR"[..]);
        bad_body_ihdr.extend_from_slice(&4u32.to_be_bytes());
        bad_body_ihdr.extend_from_slice(&4u32.to_be_bytes());
        bad_body_ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut bad_body = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
        bad_body.extend_from_slice(&13u32.to_be_bytes());
        bad_body.extend_from_slice(&bad_body_ihdr);
        bad_body.extend_from_slice(&crc32(&bad_body_ihdr));
        bad_body.extend_from_slice(&0u32.to_be_bytes());
        bad_body.extend_from_slice(b"IDAT");
        bad_body.extend_from_slice(&crc32(b"IDAT"));
        assert_eq!(
            decode_and_resize(&bad_body, SizeBucket::Shelf, 1.0),
            Err(ArtworkError::InvalidImage)
        );
    }

    #[test]
    fn decodes_jpeg_webp_exact_and_limit_edges() {
        let crc32 = |data: &[u8]| {
            let mut crc = u32::MAX;
            for &byte in data {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ (0xedb8_8320 & (0u32.wrapping_sub(crc & 1)));
                }
            }
            (!crc).to_be_bytes()
        };
        let exact = make_png(200, 300, [10, 20, 30, 255]);
        let kept = decode_and_resize(&exact, SizeBucket::Shelf, 1.0).unwrap();
        assert_eq!((kept.width, kept.height), (200, 300));

        let too_wide = make_png(201, 100, [10, 20, 30, 255]);
        let fit_wide = decode_and_resize(&too_wide, SizeBucket::Shelf, 1.0).unwrap();
        assert_eq!(fit_wide.width, 200);

        let too_tall = make_png(100, 301, [10, 20, 30, 255]);
        let fit_tall = decode_and_resize(&too_tall, SizeBucket::Shelf, 1.0).unwrap();
        assert_eq!(fit_tall.height, 300);

        // Valid-dimension 16-bit RGBA PNG (4096x2048 -> 64 MiB > 32 MiB limit) maps Limits error to ArtworkError::Limit.
        let mut rgba16_ihdr = Vec::from(&b"IHDR"[..]);
        rgba16_ihdr.extend_from_slice(&4096u32.to_be_bytes());
        rgba16_ihdr.extend_from_slice(&2048u32.to_be_bytes());
        rgba16_ihdr.extend_from_slice(&[16, 6, 0, 0, 0]);
        let mut rgba16 = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
        rgba16.extend_from_slice(&13u32.to_be_bytes());
        rgba16.extend_from_slice(&rgba16_ihdr);
        rgba16.extend_from_slice(&crc32(&rgba16_ihdr));
        rgba16.extend_from_slice(&0u32.to_be_bytes());
        rgba16.extend_from_slice(b"IDAT");
        rgba16.extend_from_slice(&crc32(b"IDAT"));
        assert_eq!(
            decode_and_resize(&rgba16, SizeBucket::Backdrop, 1.0),
            Err(ArtworkError::Limit)
        );

        // JPEG and WebP codecs both decode cleanly within limits.
        let mut jpeg = Cursor::new(Vec::new());
        ImageBuffer::from_pixel(16, 16, image::Rgb([30u8, 60, 90]))
            .write_to(&mut jpeg, ImageFormat::Jpeg)
            .unwrap();
        let jpeg_img = decode_and_resize(&jpeg.into_inner(), SizeBucket::Shelf, 1.0).unwrap();
        assert_eq!((jpeg_img.width, jpeg_img.height), (16, 16));

        let mut webp = Cursor::new(Vec::new());
        ImageBuffer::from_pixel(16, 16, Rgba([30u8, 60, 90, 255]))
            .write_to(&mut webp, ImageFormat::WebP)
            .unwrap();
        let webp_img = decode_and_resize(&webp.into_inner(), SizeBucket::Shelf, 1.0).unwrap();
        assert_eq!((webp_img.width, webp_img.height), (16, 16));

        assert_eq!(check_dimensions(0, 10), Err(ArtworkError::Limit));
        assert_eq!(check_dimensions(10, 0), Err(ArtworkError::Limit));
        assert_eq!(check_dimensions(MAX_IMAGE_DIM, 1), Ok(()));
        assert_eq!(check_dimensions(1, MAX_IMAGE_DIM), Ok(()));
        assert_eq!(
            check_dimensions(MAX_IMAGE_DIM + 1, 1),
            Err(ArtworkError::Limit)
        );
        assert_eq!(
            check_dimensions(1, MAX_IMAGE_DIM + 1),
            Err(ArtworkError::Limit)
        );
        assert_eq!(check_dimensions(4096, 2048), Ok(()));
        assert_eq!(check_dimensions(4096, 2049), Err(ArtworkError::Limit));
    }
}
