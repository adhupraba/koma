//! Header-first bounded artwork decoding, and the sizes pictures are shown in (ADR-0026).

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, Limits};

use crate::ArtworkError;

/// Maximum accepted image width or height in pixels (ADR-0026).
pub const MAX_IMAGE_DIM: u32 = 8192;

/// Maximum accepted decoded RGBA8 buffer size in bytes (32 MiB, ADR-0026).
pub const MAX_DECODED_BYTES: usize = 32 * 1024 * 1024;

/// Where a picture is shown. The box of each is its size on the screen: Skia filters without mipmaps, so a picture
/// that is much larger than its box aliases.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SizeBucket {
    /// Poster of a list row.
    Row,
    /// Poster of a result in Fix match.
    Candidate,
    /// Cast or crew portrait.
    Profile,
    /// Still of Up next.
    UpNext,
    /// Poster of a home shelf.
    Shelf,
    /// Poster of the library grid.
    Grid,
    /// Still of an episode, also shown on the smaller episode cards, shelf tiles and genre signs.
    Still,
    /// Poster of a detail page.
    OneSheet,
    /// Full-width backdrop image.
    Backdrop,
}

impl SizeBucket {
    /// Logical box `(width, height)` in pixels at scale `1.0`.
    #[must_use]
    pub const fn max_box_logical(self) -> (u32, u32) {
        match self {
            Self::Row => (48, 72),
            Self::Candidate => (72, 108),
            Self::Profile => (72, 72),
            Self::UpNext => (150, 84),
            Self::Shelf => (150, 225),
            Self::Grid => (168, 252),
            Self::Still => (320, 180),
            Self::OneSheet => (380, 570),
            Self::Backdrop => (1920, 1080),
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

/// Decodes JPEG, PNG or WebP bytes, after their size was checked from the header (ADR-0026), and turns a JPEG or PNG
/// picture the way its EXIF orientation says. A WebP picture is shown as it is stored.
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
    let mut header = reader.into_decoder().map_err(|err| map_image_error(&err))?;
    let (width, height) = header.dimensions();
    check_dimensions(width, height)?;
    // Never read from a WebP: `image-webp` 0.2.5 allocates what its EXIF chunk declares, up to 4 GiB, without a check
    // or a limit, and an allocation that fails ends the process (ADR-0026). The tags of JPEG and PNG are copied from
    // bytes that are there, within their limits. A picture whose tag cannot be read is shown as it is stored.
    let orientation = if format == ImageFormat::WebP {
        Orientation::NoTransforms
    } else {
        header.orientation().unwrap_or(Orientation::NoTransforms)
    };

    let mut decoder = ImageReader::new(Cursor::new(bytes));
    decoder.set_format(format);
    decoder.limits(strict_limits());

    let mut image = decoder.decode().map_err(|err| map_image_error(&err))?;
    image.apply_orientation(orientation);
    Ok(image)
}

/// The middle `width` x `height` of a picture. The picture itself, and no copy, when that is all of it.
fn middle(image: DynamicImage, width: u32, height: u32) -> DynamicImage {
    if (image.width(), image.height()) == (width, height) {
        return image;
    }
    image.crop_imm(
        (image.width() - width) / 2,
        (image.height() - height) / 2,
        width,
        height,
    )
}

/// Decodes a picture to show in a box of physical pixels: cropped in the middle to the shape of the box, scaled down if
/// it is larger, never enlarged. A box without pixels counts as one of 1 px on that side.
///
/// # Errors
/// Returns [`ArtworkError::Limit`] when dimensions or decoded RGBA8 size exceed the ADR-0026 limits, and
/// [`ArtworkError::InvalidImage`] for unsupported formats or corrupt data.
pub fn decode_to(bytes: &[u8], size: (u32, u32)) -> Result<DecodedImage, ArtworkError> {
    let image = decode(bytes)?;
    let (width, height) = (image.width(), image.height());
    let (box_width, box_height) = (size.0.max(1), size.1.max(1));
    // One of the two is the whole side, as the cards' `image-fit: cover` shows it.
    let cut_width = cut(height, box_width, box_height, width);
    let cut_height = cut(width, box_height, box_width, height);
    // Cropped before it is scaled, so that the picture in between stays small; the decoded one is freed here.
    let cropped = middle(image, cut_width, cut_height);
    let too_large =
        cut_width.saturating_sub(box_width) != 0 || cut_height.saturating_sub(box_height) != 0;
    let shown = if too_large {
        cropped.resize_exact(box_width, box_height, FilterType::Triangle)
    } else {
        cropped
    };
    Ok(rgba_of(&shown))
}

/// `side * numerator / denominator`, rounded, at least 1 and at most `most`.
fn cut(side: u32, numerator: u32, denominator: u32, most: u32) -> u32 {
    let denominator = u64::from(denominator);
    let rounded = (u64::from(side) * u64::from(numerator) + denominator / 2) / denominator;
    u32::try_from(rounded).unwrap_or(most).clamp(1, most)
}

/// The box a whole picture is scaled into for its placeholder and colour.
const WHOLE_BOX: (u32, u32) = (200, 300);

/// Decodes the whole picture, scaled down to fit into 200 x 300: for the placeholder and the colour, which must not come
/// from what a card crops.
///
/// # Errors
/// As [`decode_to`].
pub fn decode_whole(bytes: &[u8]) -> Result<DecodedImage, ArtworkError> {
    let image = decode(bytes)?;
    let (tw, th) = WHOLE_BOX;
    // `resize` would also make a small picture larger.
    let fitted = if image.width().saturating_sub(tw) != 0 || image.height().saturating_sub(th) != 0
    {
        image.resize(tw, th, FilterType::Triangle)
    } else {
        image
    };
    Ok(rgba_of(&fitted))
}

fn rgba_of(image: &DynamicImage) -> DecodedImage {
    let rgba = image.to_rgba8();
    DecodedImage {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    }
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
/// As [`decode_whole`].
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

    /// A PNG whose pixel at (x, y) is `colour(x, y)`.
    fn png_of(width: u32, height: u32, colour: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let img = ImageBuffer::from_fn(width, height, |x, y| Rgba(colour(x, y)));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn pixel(image: &DecodedImage, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * image.width + x) * 4) as usize;
        image.rgba[at..at + 4].try_into().unwrap()
    }

    fn size_of(image: &DecodedImage) -> (u32, u32) {
        assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
        (image.width, image.height)
    }

    const RED: [u8; 4] = [200, 10, 20, 255];
    const GREEN: [u8; 4] = [30, 190, 40, 255];
    const BLUE: [u8; 4] = [50, 60, 180, 255];
    const GLASS: [u8; 4] = [210, 220, 70, 128];

    #[test]
    fn boxes_match_the_theme() {
        let theme = include_str!("../../koma-ui/ui/theme/size.slint");
        let token = |name: &str| -> u32 {
            let line = format!("out property <length> {name}: ");
            let (_, rest) = theme.split_once(&line).expect(name);
            rest.split_once("px;").expect(name).0.parse().expect(name)
        };
        let themed = |width: &str, height: &str| (token(width), token(height));
        assert_eq!(
            SizeBucket::Still.max_box_logical(),
            themed("still-width", "still-height")
        );
        assert_eq!(
            SizeBucket::Shelf.max_box_logical(),
            themed("poster-shelf-width", "poster-shelf-height")
        );
        assert_eq!(
            SizeBucket::Grid.max_box_logical(),
            themed("poster-grid-width", "poster-grid-height")
        );
        assert_eq!(
            SizeBucket::Profile.max_box_logical(),
            themed("cast-face", "cast-face")
        );
        assert_eq!(
            SizeBucket::OneSheet.max_box_logical(),
            themed("one-sheet-poster-width", "one-sheet-poster-height")
        );
        // No token yet: from the mock-up, and the full HD screen.
        assert_eq!(SizeBucket::Row.max_box_logical(), (48, 72));
        assert_eq!(SizeBucket::Candidate.max_box_logical(), (72, 108));
        assert_eq!(SizeBucket::UpNext.max_box_logical(), (150, 84));
        assert_eq!(SizeBucket::Backdrop.max_box_logical(), (1920, 1080));
    }

    #[test]
    fn a_large_picture_fills_the_box_exactly() {
        for (width, height) in [(900, 600), (300, 900)] {
            let bytes = make_png(width, height, GREEN);
            let shown = decode_to(&bytes, (150, 225)).unwrap();
            assert_eq!(size_of(&shown), (150, 225), "{width} x {height}");
            assert_eq!(pixel(&shown, 0, 0), GREEN);
            assert_eq!(pixel(&shown, 149, 224), GREEN);
        }
    }

    #[test]
    fn the_middle_is_kept() {
        // The left and right thirds, and then the top and bottom thirds, fall outside the box.
        let wide = png_of(63, 21, |x, _| [RED, GREEN, BLUE][(x / 21) as usize]);
        let tall = png_of(21, 63, |_, y| [RED, GREEN, BLUE][(y / 21) as usize]);
        for bytes in [wide, tall] {
            let shown = decode_to(&bytes, (21, 21)).unwrap();
            assert_eq!(size_of(&shown), (21, 21));
            assert!(shown.rgba.chunks_exact(4).all(|px| px == GREEN));
        }
    }

    #[test]
    fn an_odd_rest_is_cut_at_the_far_side() {
        // One pixel too many: the first column or row stays, the last one goes.
        let mark = |at: u32| match at {
            0 => RED,
            21 => BLUE,
            _ => GREEN,
        };
        let wide = png_of(22, 21, |x, _| mark(x));
        let shown = decode_to(&wide, (21, 21)).unwrap();
        assert_eq!(pixel(&shown, 0, 0), RED);
        assert_eq!(pixel(&shown, 20, 0), GREEN);
        let tall = png_of(21, 22, |_, y| mark(y));
        let shown = decode_to(&tall, (21, 21)).unwrap();
        assert_eq!(pixel(&shown, 0, 0), RED);
        assert_eq!(pixel(&shown, 0, 20), GREEN);
    }

    #[test]
    fn corners_keep_their_place() {
        let bytes = png_of(80, 120, |x, y| match (x < 40, y < 60) {
            (true, true) => RED,
            (false, true) => GREEN,
            (true, false) => BLUE,
            (false, false) => GLASS,
        });
        let shown = decode_to(&bytes, (40, 60)).unwrap();
        assert_eq!(size_of(&shown), (40, 60));
        assert_eq!(pixel(&shown, 0, 0), RED);
        assert_eq!(pixel(&shown, 39, 0), GREEN);
        assert_eq!(pixel(&shown, 0, 59), BLUE);
        assert_eq!(pixel(&shown, 39, 59), GLASS);
    }

    #[test]
    fn a_small_picture_is_cropped_and_not_enlarged() {
        let wide = make_png(800, 450, GREEN);
        assert_eq!(size_of(&decode_to(&wide, (336, 504)).unwrap()), (300, 450));
        // Too small on both sides: 40 x 336 / 504 = 26.7.
        let small = make_png(100, 40, GREEN);
        assert_eq!(size_of(&decode_to(&small, (336, 504)).unwrap()), (27, 40));
    }

    #[test]
    fn the_exact_size_is_unchanged() {
        let noise = |x: u32, y: u32| {
            let n = (x * 37 + y * 101) % 251;
            let byte = |v: u32| u8::try_from(v % 256).unwrap();
            [byte(n), byte(n * 3), byte(n * 7), 255]
        };
        let bytes = png_of(30, 45, noise);
        let shown = decode_to(&bytes, (30, 45)).unwrap();
        assert_eq!(size_of(&shown), (30, 45));
        let source = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert_eq!(shown.rgba, source.into_raw());
    }

    #[test]
    fn no_picture_is_larger_than_its_box() {
        for (picture, shape, shown) in [
            ((8192, 1), (150, 225), (1, 1)),
            ((1, 8192), (150, 225), (1, 2)),
            ((8192, 1), (1920, 1080), (2, 1)),
            ((1, 8192), (1920, 1080), (1, 1)),
            // Only one side of what is cropped is larger than the box.
            ((200, 104), (10, 100), (10, 100)),
            ((104, 200), (100, 10), (100, 10)),
            // A box without pixels counts as one.
            ((4, 6), (0, 0), (1, 1)),
        ] {
            let bytes = make_png(picture.0, picture.1, GREEN);
            let image = decode_to(&bytes, shape).unwrap();
            assert_eq!(size_of(&image), shown, "{picture:?} in {shape:?}");
        }
    }

    #[test]
    fn the_whole_picture_keeps_its_shape() {
        for (picture, shown) in [
            ((800, 450), (200, 113)),
            ((400, 900), (133, 300)),
            ((64, 32), (64, 32)),
        ] {
            let bytes = make_png(picture.0, picture.1, GREEN);
            assert_eq!(
                size_of(&decode_whole(&bytes).unwrap()),
                shown,
                "{picture:?}"
            );
        }
    }

    /// Black and white, one pixel each.
    fn checkerboard(x: u32, y: u32) -> [u8; 4] {
        let level = if (x + y).is_multiple_of(2) { 0 } else { 255 };
        [level, level, level, 255]
    }

    /// Scaling that only picks pixels leaves black and white, and no grey.
    fn assert_grey(rgba: &[u8], size: (u32, u32)) {
        let grey = |px: &[u8]| (100..=155).contains(&px[0]);
        assert!(rgba.chunks_exact(4).all(grey), "{size:?}");
    }

    #[test]
    fn a_scaled_picture_is_smoothed() {
        let shown = decode_to(&png_of(40, 60, checkerboard), (20, 30)).unwrap();
        assert_grey(&shown.rgba, size_of(&shown));
        let whole = decode_whole(&png_of(400, 600, checkerboard)).unwrap();
        assert_grey(&whole.rgba, size_of(&whole));
        let stored = padded(png_of(3840, 32, checkerboard), 200_000);
        let stored = shrunk(&stored).1.to_rgba8();
        assert_eq!(stored.dimensions(), (1920, 16));
        assert_grey(stored.as_raw(), (1920, 16));
    }

    #[test]
    fn a_cut_side_is_rounded() {
        // 4 x 20 / 30 = 2.7 px are kept of the long side.
        for (picture, shape, shown) in [
            ((100, 4), (20, 30), (3, 4)),
            ((4, 100), (30, 20), (4, 3)),
            // 1.3 px.
            ((100, 4), (10, 30), (1, 4)),
            ((4, 100), (30, 10), (4, 1)),
        ] {
            let bytes = make_png(picture.0, picture.1, GREEN);
            let image = decode_to(&bytes, shape).unwrap();
            assert_eq!(size_of(&image), shown, "{picture:?} in {shape:?}");
        }
    }

    /// The EXIF block of a camera: `turn` is how it was held.
    fn tiff(turn: u8) -> Vec<u8> {
        let mut tiff = b"II*\0".to_vec();
        tiff.extend_from_slice(&8u32.to_le_bytes());
        // One entry: tag 0x0112, a 16-bit number, one of it. No further directory.
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x0112u16.to_le_bytes());
        tiff.extend_from_slice(&3u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&u32::from(turn).to_le_bytes());
        tiff.extend_from_slice(&0u32.to_le_bytes());
        tiff
    }

    /// A picture with the colours `[top left, top right, bottom left, bottom right]`.
    fn quarters(width: u32, height: u32, corners: [[u8; 3]; 4]) -> image::RgbImage {
        ImageBuffer::from_fn(width, height, |x, y| {
            Rgb(corners[usize::from(x >= width / 2) + 2 * usize::from(y >= height / 2)])
        })
    }

    fn encoded(picture: &image::RgbImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        picture.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    /// The JPEG with an APP1 segment behind its start-of-image marker.
    fn with_app1(jpeg: &[u8], name: &[u8], data: &[u8]) -> Vec<u8> {
        let mut bytes = jpeg[..2].to_vec();
        bytes.extend_from_slice(&[0xff, 0xe1]);
        let length = u16::try_from(2 + name.len() + data.len()).unwrap();
        bytes.extend_from_slice(&length.to_be_bytes());
        bytes.extend_from_slice(name);
        bytes.extend_from_slice(data);
        bytes.extend_from_slice(&jpeg[2..]);
        bytes
    }

    fn jpeg_turned(width: u32, height: u32, turn: u8, corners: [[u8; 3]; 4]) -> Vec<u8> {
        let mut jpeg = Cursor::new(Vec::new());
        quarters(width, height, corners)
            .write_with_encoder(JpegEncoder::new_with_quality(&mut jpeg, 100))
            .unwrap();
        with_app1(&jpeg.into_inner(), b"Exif\0\0", &tiff(turn))
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = u32::MAX;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
            }
        }
        !crc
    }

    /// The PNG with a chunk behind its header, which says that it has `declared` bytes.
    fn with_chunk(png: &[u8], kind: [u8; 4], data: &[u8], declared: u32) -> Vec<u8> {
        // The signature and the header chunk.
        let (head, rest) = png.split_at(8 + 25);
        let mut bytes = head.to_vec();
        bytes.extend_from_slice(&declared.to_be_bytes());
        let body = [kind.as_slice(), data].concat();
        bytes.extend_from_slice(&body);
        bytes.extend_from_slice(&crc32(&body).to_be_bytes());
        bytes.extend_from_slice(rest);
        bytes
    }

    fn png_chunk(png: &[u8], kind: [u8; 4], data: &[u8]) -> Vec<u8> {
        with_chunk(png, kind, data, u32::try_from(data.len()).unwrap())
    }

    /// A WebP of the picture with an EXIF chunk that says that it has `declared` bytes.
    fn webp_with_exif(picture: &image::RgbImage, exif: &[u8], declared: u32) -> Vec<u8> {
        let simple = encoded(picture, ImageFormat::WebP);
        let mut body = b"WEBPVP8X".to_vec();
        body.extend_from_slice(&10u32.to_le_bytes());
        // The flag for EXIF, three bytes that are not used, and the two sides less one, in three bytes each.
        body.extend_from_slice(&[0b0000_1000, 0, 0, 0]);
        for side in [picture.width(), picture.height()] {
            body.extend_from_slice(&(side - 1).to_le_bytes()[..3]);
        }
        // The chunk of the pixels, as the simple file has it.
        body.extend_from_slice(&simple[12..]);
        body.extend_from_slice(b"EXIF");
        body.extend_from_slice(&declared.to_le_bytes());
        body.extend_from_slice(exif);
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
        bytes.extend_from_slice(&body);
        bytes
    }

    const CORNERS: [[u8; 3]; 4] = [[200, 20, 20], [20, 200, 20], [20, 20, 200], [230, 230, 230]];

    /// Shown as it is stored, 48 x 32 with [`CORNERS`].
    fn assert_as_stored(bytes: &[u8]) {
        let shown = decode_to(bytes, (48, 32)).unwrap();
        assert_eq!(size_of(&shown), (48, 32));
        assert_corners(&shown.rgba, (48, 32), CORNERS);
    }

    /// The colours of the corners, in the order of [`jpeg_turned`].
    fn assert_corners(rgba: &[u8], (width, height): (u32, u32), colours: [[u8; 3]; 4]) {
        let at = [
            (2, 2),
            (width - 3, 2),
            (2, height - 3),
            (width - 3, height - 3),
        ];
        for ((x, y), colour) in at.into_iter().zip(colours) {
            let from = ((y * width + x) * 4) as usize;
            let seen = &rgba[from..from + 3];
            let near = seen.iter().zip(colour).all(|(a, b)| a.abs_diff(b) < 30);
            assert!(
                near,
                "{seen:?} at {x},{y} of {width} x {height}, not {colour:?}"
            );
        }
    }

    #[test]
    fn a_turned_photo_is_shown_upright() {
        let [red, green, blue, white] = CORNERS;
        // 6: a quarter turn to the right brings it upright, so the bottom left goes to the top left.
        let upright = [blue, red, white, green];

        let small = jpeg_turned(48, 32, 6, CORNERS);
        let png = encoded(&quarters(48, 32, CORNERS), ImageFormat::Png);
        for small in [small, png_chunk(&png, *b"eXIf", &tiff(6))] {
            let shown = decode_to(&small, (32, 48)).unwrap();
            assert_eq!(size_of(&shown), (32, 48));
            assert_corners(&shown.rgba, (32, 48), upright);
            let whole = decode_whole(&small).unwrap();
            assert_eq!(size_of(&whole), (32, 48));
            assert_corners(&whole.rgba, (32, 48), upright);
        }

        // Stored again without the tag, so it has to be turned before.
        let large = jpeg_turned(2400, 1600, 6, CORNERS);
        let large = padded(large, MIB_2 + 1);
        let stored = shrunk(&large).1.to_rgba8();
        assert_eq!(stored.dimensions(), (1280, 1920));
        assert_corners(stored.as_raw(), (1280, 1920), upright);
    }

    #[test]
    fn a_webp_picture_is_shown_as_it_is_stored() {
        let exif = tiff(6);
        let declared = u32::try_from(exif.len()).unwrap();
        assert_as_stored(&webp_with_exif(&quarters(48, 32, CORNERS), &exif, declared));
    }

    /// Tags that declare more than the file has. `image-webp` would allocate what a WebP one declares, which ends the
    /// process where that much cannot be had; run under a memory limit to see it.
    #[test]
    fn a_tag_that_declares_4_gib_is_no_reason_to_allocate_it() {
        let picture = quarters(48, 32, CORNERS);
        assert_as_stored(&webp_with_exif(&picture, &tiff(6), u32::MAX - 15));

        // JPEG: a directory far behind the end, one with more entries than there are, and a second part of an XMP
        // that says it has 4 GiB.
        let jpeg = encoded(&picture, ImageFormat::Jpeg);
        let far = [b"II*\0".as_slice(), &u32::MAX.to_le_bytes()].concat();
        let mut many = tiff(6);
        many[8..10].copy_from_slice(&u16::MAX.to_le_bytes());
        many[10..12].copy_from_slice(&0x0100u16.to_le_bytes());
        for exif in [far.clone(), many.clone()] {
            assert_as_stored(&with_app1(&jpeg, b"Exif\0\0", &exif));
        }
        let mut part = [0x41; 32].to_vec();
        part.extend_from_slice(&u32::MAX.to_be_bytes());
        part.extend_from_slice(&0u32.to_be_bytes());
        part.extend_from_slice(b"<x/>");
        assert_as_stored(&with_app1(
            &jpeg,
            b"http://ns.adobe.com/xmp/extension/\0",
            &part,
        ));

        // PNG: the same directories, EXIF as the compressed text that some tools write, which is not read, and a chunk
        // that declares 2 GiB, which is more than the file has.
        let png = encoded(&picture, ImageFormat::Png);
        for exif in [far, many] {
            assert_as_stored(&png_chunk(&png, *b"eXIf", &exif));
        }
        // zlib with one stored block, which holds the EXIF block as it is.
        let exif = tiff(6);
        let length = u16::try_from(exif.len()).unwrap();
        let mut text = b"Raw profile type exif\0\0\x78\x01\x01".to_vec();
        text.extend_from_slice(&length.to_le_bytes());
        text.extend_from_slice(&(!length).to_le_bytes());
        text.extend_from_slice(&exif);
        assert_as_stored(&png_chunk(&png, *b"zTXt", &text));
        let huge = with_chunk(&png, *b"eXIf", &tiff(6), u32::MAX >> 1);
        assert_eq!(decode_to(&huge, (48, 32)), Err(ArtworkError::InvalidImage));
    }

    #[test]
    fn cutting_nothing_copies_nothing() {
        let image = DynamicImage::new_rgba8(30, 45);
        let pixels = image.as_bytes().as_ptr();
        let kept = middle(image, 30, 45);
        assert_eq!(kept.as_bytes().as_ptr(), pixels);
        let narrower = middle(kept, 20, 45);
        assert_eq!((narrower.width(), narrower.height()), (20, 45));
        let lower = middle(narrower, 20, 25);
        assert_eq!((lower.width(), lower.height()), (20, 25));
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
        let shown = decode_whole(&bytes);
        assert_eq!(shown.err(), Some(ArtworkError::Limit));
    }

    #[test]
    fn target_pixels_clamps_scale_and_covers_buckets() {
        assert_eq!(target_pixels(SizeBucket::Shelf, 1.0), (150, 225));
        assert_eq!(target_pixels(SizeBucket::Grid, 2.0), (336, 504));
        assert_eq!(target_pixels(SizeBucket::Row, 1.33), (64, 96));
        assert_eq!(target_pixels(SizeBucket::OneSheet, 0.5), (380, 570));
        assert_eq!(target_pixels(SizeBucket::Backdrop, 10.0), (7680, 4320));
        assert_eq!(target_pixels(SizeBucket::Still, f32::NAN), (320, 180));
        assert_eq!(target_pixels(SizeBucket::Still, f32::INFINITY), (320, 180));
        assert_eq!(target_pixels(SizeBucket::Profile, -1.0), (72, 72));
        assert_eq!(target_pixels(SizeBucket::Shelf, 0.0), (150, 225));
    }

    #[test]
    fn decodes_resizes_and_rejects_limits_and_bad_formats() {
        let small = make_png(64, 32, [20, 40, 80, 255]);
        let decoded = decode_whole(&small).unwrap();
        assert_eq!((decoded.width, decoded.height), (64, 32));
        assert_eq!(decoded.rgba.len(), 64 * 32 * 4);

        let large = make_png(400, 600, [100, 120, 140, 255]);
        let downscaled = decode_whole(&large).unwrap();
        assert_eq!((downscaled.width, downscaled.height), (200, 300));

        let wide = make_png(600, 200, [10, 20, 30, 255]);
        let down_wide = decode_whole(&wide).unwrap();
        assert_eq!((down_wide.width, down_wide.height), (200, 67));

        // BMP magic header is guessed as ImageFormat::Bmp and rejected before full decode.
        let bmp = b"BM\x3a\x00\x00\x00\x00\x00\x00\x00\x36\x00\x00\x00";
        assert_eq!(decode_whole(bmp), Err(ArtworkError::InvalidImage));
        assert_eq!(
            decode_whole(b"not an image"),
            Err(ArtworkError::InvalidImage)
        );
        assert_eq!(
            decode_whole(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n']),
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
        assert_eq!(decode_whole(&bomb), Err(ArtworkError::Limit));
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
        assert_eq!(decode_whole(&bad_body), Err(ArtworkError::InvalidImage));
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
        let kept = decode_whole(&exact).unwrap();
        assert_eq!((kept.width, kept.height), (200, 300));

        let too_wide = make_png(201, 100, [10, 20, 30, 255]);
        let fit_wide = decode_whole(&too_wide).unwrap();
        assert_eq!(fit_wide.width, 200);

        let too_tall = make_png(100, 301, [10, 20, 30, 255]);
        let fit_tall = decode_whole(&too_tall).unwrap();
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
        assert_eq!(decode_to(&rgba16, (1920, 1080)), Err(ArtworkError::Limit));

        // JPEG and WebP codecs both decode cleanly within limits.
        let mut jpeg = Cursor::new(Vec::new());
        ImageBuffer::from_pixel(16, 16, image::Rgb([30u8, 60, 90]))
            .write_to(&mut jpeg, ImageFormat::Jpeg)
            .unwrap();
        let jpeg_img = decode_whole(&jpeg.into_inner()).unwrap();
        assert_eq!((jpeg_img.width, jpeg_img.height), (16, 16));

        let mut webp = Cursor::new(Vec::new());
        ImageBuffer::from_pixel(16, 16, Rgba([30u8, 60, 90, 255]))
            .write_to(&mut webp, ImageFormat::WebP)
            .unwrap();
        let webp_img = decode_whole(&webp.into_inner()).unwrap();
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
