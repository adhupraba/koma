//! Bitmap subtitle rectangles as premultiplied RGBA8, and their bilinear sampling.

use std::ops::Range;

/// The most pixels of one bitmap rectangle (3840 x 2160).
pub const MAX_BITMAP_PIXELS: u64 = 3840 * 2160;

/// One bitmap subtitle rectangle, converted once from palette indices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BitmapImage {
    /// Left edge in the pixels of the subtitle's source picture.
    pub x: u32,
    /// Top edge in the pixels of the subtitle's source picture.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    // Row-major premultiplied RGBA8, `width * height * 4` bytes.
    rgba: Vec<u8>,
}

/// Converts a straight-alpha `0xAARRGGBB` palette entry to premultiplied RGBA.
fn premultiplied(colour: u32) -> [u8; 4] {
    let [alpha, red, green, blue] = colour.to_be_bytes();
    let scale = |channel: u8| {
        // At most (255 * 255 + 127) / 255, which is 255.
        #[allow(clippy::cast_possible_truncation)]
        let scaled = ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8;
        scaled
    };
    [scale(red), scale(green), scale(blue), alpha]
}

/// The whole of a [`Tap`] weight.
pub(crate) const ONE: u32 = 1 << 16;

/// The two neighbouring image pixels that one canvas pixel samples along one axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tap {
    /// The first of the two. `u32::MAX` is the pixel before the image, so the second is pixel 0.
    pub(crate) first: u32,
    /// The share of the second, out of [`ONE`].
    pub(crate) weight: u32,
}

/// The two image rows that one canvas row samples.
pub(crate) struct Rows<'a> {
    upper: &'a [[u8; 4]],
    lower: &'a [[u8; 4]],
    weight: u32,
}

impl Rows<'_> {
    /// Bilinear sample of the premultiplied pixels, transparent outside the image. `None` if all
    /// four pixels are fully transparent.
    pub(crate) fn sample(&self, column: Tap) -> Option<[u8; 4]> {
        let left = column.first as usize;
        let right = column.first.wrapping_add(1) as usize;
        let texel = |row: &[[u8; 4]], x: usize| row.get(x).copied().unwrap_or_default();
        let [a, b, c, d] = [
            texel(self.upper, left),
            texel(self.upper, right),
            texel(self.lower, left),
            texel(self.lower, right),
        ];
        if [a, b, c, d] == [[0; 4]; 4] {
            return None;
        }
        // The weighted mean of four equal pixels is that pixel.
        if a == b && a == c && a == d {
            return Some(a);
        }
        let across = |from: u8, to: u8| {
            u32::from(from) * (ONE - column.weight) + u32::from(to) * column.weight
        };
        Some(std::array::from_fn(|channel| {
            let upper = u64::from(across(a[channel], b[channel]));
            let lower = u64::from(across(c[channel], d[channel]));
            let sum = upper * u64::from(ONE - self.weight) + lower * u64::from(self.weight);
            // A weighted mean of bytes, rounded half up, is a byte.
            #[allow(clippy::cast_possible_truncation)]
            let value = ((sum + (1 << 31)) >> 32) as u8;
            value
        }))
    }
}

impl BitmapImage {
    /// Converts a rectangle of palette indices at (`x`, `y`), whose rows are `stride` bytes apart.
    /// `palette` holds straight-alpha `0xAARRGGBB` colours; an index past its end is transparent.
    ///
    /// Returns `None` if a side is zero, the rectangle has more than [`MAX_BITMAP_PIXELS`] pixels,
    /// `stride` is less than `width`, or `indices` ends before the last pixel of the last row.
    #[must_use]
    pub fn from_indexed(
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        stride: usize,
        indices: &[u8],
        palette: &[u32],
    ) -> Option<Self> {
        let pixels = u64::from(width) * u64::from(height);
        if pixels == 0 || pixels > MAX_BITMAP_PIXELS {
            return None;
        }
        // Both sides are at most MAX_BITMAP_PIXELS, which fits usize.
        let (row_length, rows) = (width as usize, height as usize);
        if stride < row_length {
            return None;
        }
        let needed = stride.checked_mul(rows - 1)?.checked_add(row_length)?;
        if indices.len() < needed {
            return None;
        }
        let mut colours = [[0_u8; 4]; 256];
        for (slot, &colour) in colours.iter_mut().zip(palette) {
            *slot = premultiplied(colour);
        }
        let mut rgba = Vec::with_capacity(row_length * rows * 4);
        for row in indices.chunks(stride).take(rows) {
            for &index in &row[..row_length] {
                rgba.extend_from_slice(&colours[usize::from(index)]);
            }
        }
        Some(Self {
            x,
            y,
            width,
            height,
            rgba,
        })
    }

    /// Row `y` of the image, empty outside it.
    fn row(&self, y: u32) -> &[[u8; 4]] {
        let width = self.width as usize;
        let (pixels, _) = self.rgba.as_chunks::<4>();
        pixels
            .get((y as usize).saturating_mul(width)..)
            .map_or(&[], |rest| &rest[..rest.len().min(width)])
    }

    /// The two rows that `tap` samples down the image.
    pub(crate) fn rows(&self, tap: Tap) -> Rows<'_> {
        Rows {
            upper: self.row(tap.first),
            lower: self.row(tap.first.wrapping_add(1)),
            weight: tap.weight,
        }
    }
}

/// One axis of a source picture scaled into a video rectangle on a canvas.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Axis {
    /// Side of the source picture.
    pub(crate) source: u32,
    /// Where the video rectangle starts on the canvas.
    pub(crate) start: u32,
    /// Side of the video rectangle.
    pub(crate) length: u32,
    /// Side of the canvas.
    pub(crate) canvas: u32,
}

impl Axis {
    /// The canvas pixels inside the video rectangle and the canvas that sample an image spanning
    /// `length` source pixels from `position`: those with `-1 < sample < length`.
    pub(crate) fn covered(self, position: u32, length: u32) -> Range<u32> {
        if self.source == 0 {
            return 0..0;
        }
        // Exact integer forms of the two bounds, for the pixel `d` from the rectangle's start:
        // (2d + 1) * source > (2 * position - 1) * video
        // (2d + 1) * source < (2 * (position + length) + 1) * video
        let source = i128::from(self.source);
        let video = i128::from(self.length);
        let position = i128::from(position);
        let low = (2 * position - 1) * video;
        let high = (2 * (position + i128::from(length)) + 1) * video;
        let first = (low - source).div_euclid(2 * source) + 1;
        let end = (high + source - 1).div_euclid(2 * source);
        let limit = self.length.min(self.canvas.saturating_sub(self.start));
        let pixel = |offset: i128| {
            let offset = offset.clamp(0, i128::from(limit));
            self.start + u32::try_from(offset).unwrap_or(limit)
        };
        pixel(first)..pixel(end)
    }

    /// Where canvas pixel `pixel` (inside [`Axis::covered`]) samples an image at `position` in the
    /// source picture: `(pixel - start + 0.5) * source / length - 0.5 - position`, in integers.
    pub(crate) fn tap(self, pixel: u32, position: u32) -> Tap {
        let video = i128::from(self.length);
        let centre = (2 * i128::from(pixel - self.start) + 1) * i128::from(self.source)
            - (2 * i128::from(position) + 1) * video;
        let whole = centre.div_euclid(2 * video);
        let rest = centre.rem_euclid(2 * video);
        // A covered pixel has `whole` in `-1..length` of the image, and -1 wraps to `u32::MAX`.
        // `rest < 2 * video`, so the weight is at most `ONE`.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let tap = Tap {
            first: whole as u32,
            weight: (((rest << 16) + video) / (2 * video)) as u32,
        };
        tap
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2x2: red, green / blue, half-transparent white.
    const PALETTE: [u32; 4] = [0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0x80FF_FFFF];

    fn square() -> BitmapImage {
        BitmapImage::from_indexed(0, 0, 2, 2, 2, &[0, 1, 2, 3], &PALETTE).unwrap()
    }

    #[test]
    fn indexed_pixels_become_premultiplied_rgba() {
        let palette = [0x80FF_0000, 0xFF0A_141E, 0x01FF_7F80, 0x00FF_FFFF];
        // Stride 4 holds two bytes of padding per row; the last row is not padded.
        let indices = [0, 1, 9, 9, 2, 3, 9, 9, 4, 255];
        let image = BitmapImage::from_indexed(5, 6, 2, 3, 4, &indices, &palette).unwrap();
        assert_eq!((image.x, image.y, image.width, image.height), (5, 6, 2, 3));
        assert_eq!(
            image.rgba,
            [
                [128, 0, 0, 128],
                [10, 20, 30, 255],
                [1, 0, 1, 1],
                [0, 0, 0, 0],
                // Indices outside the palette are transparent.
                [0, 0, 0, 0],
                [0, 0, 0, 0],
            ]
            .concat()
        );
    }

    #[test]
    fn palette_entries_past_the_index_range_are_ignored() {
        let palette = [0xFF01_0203; 300];
        let image = BitmapImage::from_indexed(0, 0, 1, 1, 1, &[255], &palette).unwrap();
        assert_eq!(image.rgba, [1, 2, 3, 255]);
    }

    #[test]
    fn a_rectangle_that_does_not_fit_its_data_is_dropped() {
        let data = [0_u8; 12];
        let make = |width, height, stride, length: usize| {
            BitmapImage::from_indexed(0, 0, width, height, stride, &data[..length], &PALETTE)
        };
        assert!(make(4, 2, 8, 12).is_some());
        assert!(make(4, 2, 8, 11).is_none(), "short indices");
        assert!(make(4, 2, 3, 12).is_none(), "stride below width");
        assert!(make(0, 2, 4, 12).is_none(), "zero width");
        assert!(make(4, 0, 4, 12).is_none(), "zero height");
        assert!(make(1, 3, usize::MAX, 12).is_none(), "overflowing product");
        assert!(make(2, 2, usize::MAX, 12).is_none(), "overflowing sum");
    }

    #[test]
    fn a_rectangle_over_the_limit_is_dropped() {
        assert_eq!(MAX_BITMAP_PIXELS, 8_294_400);
        let data = vec![0_u8; 3841 * 2160];
        let largest = BitmapImage::from_indexed(0, 0, 3840, 2160, 3840, &data, &PALETTE).unwrap();
        assert_eq!(largest.rgba.len(), 3840 * 2160 * 4);
        assert!(BitmapImage::from_indexed(0, 0, 3841, 2160, 3841, &data, &PALETTE).is_none());
    }

    // The position `quarters / 4` in image pixels.
    fn at(quarters: i32) -> Tap {
        Tap {
            first: quarters.div_euclid(4).cast_unsigned(),
            weight: quarters.rem_euclid(4).unsigned_abs() * (ONE / 4),
        }
    }

    fn sample(image: &BitmapImage, u: i32, v: i32) -> [u8; 4] {
        image.rows(at(v)).sample(at(u)).unwrap_or_default()
    }

    #[test]
    fn samples_are_bilinear_and_transparent_outside_the_image() {
        let image = square();
        assert_eq!(sample(&image, 0, 0), [255, 0, 0, 255]);
        assert_eq!(sample(&image, 4, 0), [0, 255, 0, 255]);
        assert_eq!(sample(&image, 0, 4), [0, 0, 255, 255]);
        assert_eq!(sample(&image, 4, 4), [128, 128, 128, 128]);
        assert_eq!(sample(&image, 1, 0), [191, 64, 0, 255]);
        assert_eq!(sample(&image, 0, 1), [191, 0, 64, 255]);
        assert_eq!(sample(&image, -1, 0), [191, 0, 0, 191]);
        assert_eq!(sample(&image, 0, -1), [191, 0, 0, 191]);
        // Right of the last column: the next row does not wrap in.
        assert_eq!(sample(&image, 6, 0), [0, 128, 0, 128]);
        assert_eq!(sample(&image, 0, 6), [0, 0, 128, 128]);
        for (u, v) in [(-4, 0), (0, -4), (8, 0), (0, 8)] {
            assert_eq!(sample(&image, u, v), [0; 4], "({u}, {v})");
        }
    }

    #[test]
    fn four_transparent_pixels_give_no_sample() {
        let image = square();
        assert_eq!(image.rows(at(0)).sample(at(8)), None);
        assert_eq!(image.rows(at(8)).sample(at(0)), None);
        for (u, v) in [(-1, -1), (7, -1), (-1, 7), (7, 7)] {
            assert!(image.rows(at(v)).sample(at(u)).is_some(), "({u}, {v})");
        }
    }

    #[test]
    fn a_size_changed_after_conversion_reads_nothing_outside_the_pixels() {
        let mut image = square();
        image.width = u32::MAX;
        image.height = u32::MAX;
        let far = Tap {
            first: u32::MAX - 1,
            weight: 0,
        };
        assert_eq!(image.rows(far).sample(at(0)), None);
        image.width = 0;
        assert_eq!(image.rows(at(0)).sample(at(0)), None);
    }

    #[test]
    fn a_tap_maps_a_pixel_centre_into_the_image() {
        let tap = |source, start, length, pixel, position| {
            let axis = Axis {
                source,
                start,
                length,
                canvas: 640,
            };
            let Tap { first, weight } = axis.tap(pixel, position);
            (first.cast_signed(), weight)
        };
        assert_eq!(tap(100, 10, 200, 10, 0), (-1, 49_152));
        assert_eq!(tap(100, 10, 200, 11, 0), (0, 16_384));
        assert_eq!(tap(100, 10, 200, 15, 2), (0, 16_384));
        // Weights are rounded: -1/3, 0 and 1/3.
        assert_eq!(tap(1, 0, 3, 0, 0), (-1, 43_691));
        assert_eq!(tap(1, 0, 3, 1, 0), (0, 0));
        assert_eq!(tap(1, 0, 3, 2, 0), (0, 21_845));
        assert_eq!(tap(u32::MAX, 0, 1, 0, 0), (i32::MAX, 0));
    }

    #[test]
    fn covered_pixels_are_exactly_those_that_sample_the_image() {
        for source in 0..=5_u32 {
            for length in 0..=7 {
                for start in 0..=2 {
                    for canvas in 0..=8 {
                        for position in 0..=3_u32 {
                            for image in 0..=3_u32 {
                                let axis = Axis {
                                    source,
                                    start,
                                    length,
                                    canvas,
                                };
                                let expected: Vec<u32> = (start..(start + length).min(canvas))
                                    .filter(|_| source > 0)
                                    .filter(|&pixel| {
                                        let u = (f64::from(pixel - start) + 0.5)
                                            * f64::from(source)
                                            / f64::from(length)
                                            - 0.5
                                            - f64::from(position);
                                        u > -1.0 && u < f64::from(image)
                                    })
                                    .collect();
                                let covered: Vec<u32> = axis.covered(position, image).collect();
                                assert_eq!(covered, expected, "{axis:?} {position} {image}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn covered_pixels_of_huge_values_do_not_overflow() {
        let axis = Axis {
            source: u32::MAX,
            start: 0,
            length: u32::MAX,
            canvas: 4,
        };
        assert!(axis.covered(u32::MAX, u32::MAX).is_empty());
        assert_eq!(axis.covered(0, u32::MAX), 0..4);
        let outside = Axis {
            start: u32::MAX,
            ..axis
        };
        assert!(outside.covered(0, u32::MAX).is_empty());
    }
}
