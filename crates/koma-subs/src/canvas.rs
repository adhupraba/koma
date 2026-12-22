//! Reusable premultiplied RGBA8 subtitle canvas with sRGB gamma-space blending.

use crate::bitmap::{Axis, BitmapImage, Tap};
use crate::colour::VideoColour;
use crate::{AssMatrix, FfiError, Image};

/// Maximum width or height accepted by [`SubtitleCanvas::new`] (matches wgpu's 16,384 px limit).
pub const MAX_CANVAS_SIDE: u32 = 16_384;

/// Axis-aligned pixel rectangle inside a [`SubtitleCanvas`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Left edge in pixels.
    pub x: u32,
    /// Top edge in pixels.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

fn checked_canvas_len(width: u32, height: u32) -> Result<usize, FfiError> {
    if width > MAX_CANVAS_SIDE || height > MAX_CANVAS_SIDE {
        return Err(FfiError::TooLarge);
    }
    // Both sides are <= 16,384, so width * height * 4 <= 2^30 and cannot overflow.
    Ok(width as usize * height as usize * 4)
}

fn allocate_zeroed(len: usize) -> Result<Vec<u8>, FfiError> {
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(len)
        .map_err(|_| FfiError::OutOfMemory)?;
    pixels.resize(len, 0);
    Ok(pixels)
}

fn union_rect(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
    match (a, b) {
        (Some(ra), Some(rb)) => {
            let x0 = ra.x.min(rb.x);
            let y0 = ra.y.min(rb.y);
            let x1 = (ra.x + ra.width).max(rb.x + rb.width);
            let y1 = (ra.y + ra.height).max(rb.y + rb.height);
            Some(Rect {
                x: x0,
                y: y0,
                width: x1 - x0,
                height: y1 - y0,
            })
        }
        (Some(ra), None) => Some(ra),
        (None, Some(rb)) => Some(rb),
        (None, None) => None,
    }
}

fn blend_pixel(dst: &mut [u8], src: [u32; 3], alpha: u32) {
    let inv = 255 - alpha;
    // Each numerator is bounded by 255 * 255 + 127, so outputs fit in 0..=255.
    #[allow(clippy::cast_possible_truncation)]
    {
        dst[0] = ((src[0] * alpha + u32::from(dst[0]) * inv + 127) / 255) as u8;
        dst[1] = ((src[1] * alpha + u32::from(dst[1]) * inv + 127) / 255) as u8;
        dst[2] = ((src[2] * alpha + u32::from(dst[2]) * inv + 127) / 255) as u8;
        dst[3] = ((alpha * 255 + u32::from(dst[3]) * inv + 127) / 255) as u8;
    }
}

/// Premultiplied source-over.
fn blend_premultiplied(dst: &mut [u8], src: [u8; 4]) {
    let inv = 255 - u32::from(src[3]);
    for (out, channel) in dst.iter_mut().zip(src) {
        // `channel <= alpha`, so the sum is at most 255.
        #[allow(clippy::cast_possible_truncation)]
        let blended = (u32::from(channel) + (u32::from(*out) * inv + 127) / 255) as u8;
        *out = blended;
    }
}

struct Bounds {
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
}

impl Bounds {
    fn empty() -> Self {
        Self {
            min_x: u32::MAX,
            min_y: u32::MAX,
            max_x: 0,
            max_y: 0,
        }
    }

    fn include(&mut self, x: u32, y: u32) {
        self.min_x = self.min_x.min(x);
        self.min_y = self.min_y.min(y);
        self.max_x = self.max_x.max(x + 1);
        self.max_y = self.max_y.max(y + 1);
    }

    fn into_rect(self) -> Option<Rect> {
        if self.max_x > 0 {
            Some(Rect {
                x: self.min_x,
                y: self.min_y,
                width: self.max_x - self.min_x,
                height: self.max_y - self.min_y,
            })
        } else {
            None
        }
    }
}

/// Reusable premultiplied RGBA8 subtitle canvas in encoded sRGB space.
///
/// Allocates once in [`SubtitleCanvas::new`]; [`SubtitleCanvas::clear`], [`SubtitleCanvas::compose`]
/// and [`SubtitleCanvas::compose_bitmaps`] reuse the backing buffer with zero heap allocation.
pub struct SubtitleCanvas {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    dirty: Option<Rect>,
    // Scratch of `compose_bitmaps`, one entry per drawn column; holds `width` without growing.
    columns: Vec<Tap>,
}

impl SubtitleCanvas {
    /// Allocates a transparent black canvas of `width × height` pixels.
    ///
    /// # Errors
    /// Returns [`FfiError::TooLarge`] if either side exceeds [`MAX_CANVAS_SIDE`], or
    /// [`FfiError::OutOfMemory`] if the backing buffer cannot be reserved.
    pub fn new(width: u32, height: u32) -> Result<Self, FfiError> {
        checked_canvas_len(width, height).and_then(|len| {
            allocate_zeroed(len).map(|pixels| Self {
                width,
                height,
                pixels,
                dirty: None,
                columns: Vec::with_capacity(width as usize),
            })
        })
    }

    /// Canvas width in pixels.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Canvas height in pixels.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Row-major premultiplied RGBA8 pixels (`width * height * 4` bytes).
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Bounding box of the non-zero content currently drawn on the canvas.
    #[must_use]
    pub fn dirty(&self) -> Option<Rect> {
        self.dirty
    }

    /// Zeroes the recorded dirty region and returns it.
    pub fn clear(&mut self) -> Option<Rect> {
        let rect = self.dirty.take()?;
        let row_bytes = self.width as usize * 4;
        let x0 = rect.x as usize * 4;
        let x1 = x0 + rect.width as usize * 4;
        for row in rect.y..rect.y + rect.height {
            let start = row as usize * row_bytes;
            self.pixels[start + x0..start + x1].fill(0);
        }
        Some(rect)
    }

    /// Clears the previous frame, composites `images` in list order, records the new content
    /// bounding box in [`SubtitleCanvas::dirty`], and returns the upload rectangle (previous
    /// dirty union new content).
    pub fn compose<'a, I>(
        &mut self,
        images: I,
        matrix: AssMatrix,
        video: VideoColour,
    ) -> Option<Rect>
    where
        I: IntoIterator<Item = Image<'a>>,
    {
        let previous = self.clear();
        let canvas_w = i64::from(self.width);
        let canvas_h = i64::from(self.height);
        let row_stride = self.width as usize * 4;
        let mut bounds = Bounds::empty();

        for image in images {
            let opacity = u32::from(image.opacity());
            if opacity == 0 {
                continue;
            }
            let ix = i64::from(image.x());
            let iy = i64::from(image.y());
            let iw = i64::from(image.width());
            let ih = i64::from(image.height());

            let x0 = ix.max(0);
            let y0 = iy.max(0);
            let x1 = (ix + iw).min(canvas_w);
            let y1 = (iy + ih).min(canvas_h);
            if x0 >= x1 || y0 >= y1 {
                continue;
            }

            let rgb = crate::colour::mangle_colour(image.colour(), matrix, video);
            let src = [u32::from(rgb[0]), u32::from(rgb[1]), u32::from(rgb[2])];

            // Coordinates are clipped within 0..canvas_w/h (<= MAX_CANVAS_SIDE) and image bounds.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let (dst_left, dst_top, src_left, src_top, vis_w, vis_h) = (
                x0 as u32,
                y0 as u32,
                (x0 - ix) as usize,
                (y0 - iy) as usize,
                (x1 - x0) as usize,
                (y1 - y0) as usize,
            );

            for (dy, row) in (0..vis_h).map_while(|dy| image.row(src_top + dy).map(|row| (dy, row)))
            {
                // `vis_h <= MAX_CANVAS_SIDE <= u32::MAX`.
                #[allow(clippy::cast_possible_truncation)]
                let dst_y = dst_top + dy as u32;
                let dst_row_start = dst_y as usize * row_stride + dst_left as usize * 4;
                for (dx, &cov) in row[src_left..src_left + vis_w].iter().enumerate() {
                    let alpha = (u32::from(cov) * opacity + 127) / 255;
                    if alpha == 0 {
                        continue;
                    }
                    let dst_offset = dst_row_start + dx * 4;
                    blend_pixel(&mut self.pixels[dst_offset..dst_offset + 4], src, alpha);
                    // `vis_w <= MAX_CANVAS_SIDE <= u32::MAX`.
                    #[allow(clippy::cast_possible_truncation)]
                    bounds.include(dst_left + dx as u32, dst_y);
                }
            }
        }

        self.finish(previous, bounds)
    }

    /// Like [`SubtitleCanvas::compose`], for bitmaps placed in a picture of `source` (width,
    /// height) that is scaled into the `video` rectangle of the canvas.
    ///
    /// Each pixel is sampled bilinearly and blended premultiplied source-over; nothing is drawn
    /// outside `video` or the canvas, or when a side of `source` or `video` is zero.
    pub fn compose_bitmaps(
        &mut self,
        images: &[BitmapImage],
        source: (u32, u32),
        video: Rect,
    ) -> Option<Rect> {
        let previous = self.clear();
        let mut bounds = Bounds::empty();
        let horizontal = Axis {
            source: source.0,
            start: video.x,
            length: video.width,
            canvas: self.width,
        };
        let vertical = Axis {
            source: source.1,
            start: video.y,
            length: video.height,
            canvas: self.height,
        };
        let row_stride = self.width as usize * 4;
        for image in images {
            let span = horizontal.covered(image.x, image.width);
            self.columns.clear();
            self.columns
                .extend(span.clone().map(|x| horizontal.tap(x, image.x)));
            for y in vertical.covered(image.y, image.height) {
                let rows = image.rows(vertical.tap(y, image.y));
                let row_start = y as usize * row_stride;
                for (x, &column) in span.clone().zip(&self.columns) {
                    let src = rows.sample(column).unwrap_or_default();
                    if src[3] == 0 {
                        continue;
                    }
                    let offset = row_start + x as usize * 4;
                    blend_premultiplied(&mut self.pixels[offset..offset + 4], src);
                    bounds.include(x, y);
                }
            }
        }
        self.finish(previous, bounds)
    }

    /// Records the new content box and returns the upload rectangle.
    fn finish(&mut self, previous: Option<Rect>, bounds: Bounds) -> Option<Rect> {
        self.dirty = bounds.into_rect();
        union_rect(previous, self.dirty)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::ImageKind;
    use crate::bitmap::BitmapImage;
    use crate::colour::VideoMatrix;

    const BT709_TV: VideoColour = VideoColour {
        matrix: VideoMatrix::Bt709,
        full_range: false,
    };
    const BT601_TV: VideoColour = VideoColour {
        matrix: VideoMatrix::Bt601,
        full_range: false,
    };

    fn pixel(canvas: &SubtitleCanvas, x: u32, y: u32) -> [u8; 4] {
        let offset = (y as usize * canvas.width() as usize + x as usize) * 4;
        let p = &canvas.pixels()[offset..offset + 4];
        [p[0], p[1], p[2], p[3]]
    }

    #[allow(clippy::too_many_arguments)] // mirrors Image fixture fields directly for tests
    fn img(
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        stride: usize,
        colour: [u8; 3],
        opacity: u8,
        bitmap: &[u8],
    ) -> Image<'_> {
        Image::from_test_slice(
            x,
            y,
            w,
            h,
            stride,
            colour,
            opacity,
            ImageKind::Character,
            bitmap,
        )
    }

    #[test]
    fn new_canvas_is_transparent_black_with_no_dirty_rect() {
        let canvas = SubtitleCanvas::new(8, 6).unwrap();
        assert_eq!(canvas.width(), 8);
        assert_eq!(canvas.height(), 6);
        assert_eq!(canvas.pixels().len(), 8 * 6 * 4);
        assert!(canvas.pixels().iter().all(|&b| b == 0));
        assert_eq!(canvas.dirty(), None);
    }

    #[test]
    fn oversize_canvas_dimensions_are_refused() {
        assert_eq!(
            SubtitleCanvas::new(MAX_CANVAS_SIDE + 1, 1).err(),
            Some(FfiError::TooLarge)
        );
        assert_eq!(
            SubtitleCanvas::new(1, MAX_CANVAS_SIDE + 1).err(),
            Some(FfiError::TooLarge)
        );
        assert_eq!(
            SubtitleCanvas::new(u32::MAX, 1).err(),
            Some(FfiError::TooLarge)
        );
    }

    #[test]
    fn checked_canvas_len_enforces_max_canvas_side() {
        assert_eq!(
            checked_canvas_len(MAX_CANVAS_SIDE, MAX_CANVAS_SIDE),
            Ok(MAX_CANVAS_SIDE as usize * MAX_CANVAS_SIDE as usize * 4)
        );
        assert_eq!(
            checked_canvas_len(MAX_CANVAS_SIDE + 1, 1),
            Err(FfiError::TooLarge)
        );
        assert_eq!(
            checked_canvas_len(1, MAX_CANVAS_SIDE + 1),
            Err(FfiError::TooLarge)
        );
        assert_eq!(checked_canvas_len(u32::MAX, 1), Err(FfiError::TooLarge));
    }

    #[test]
    fn allocate_zeroed_refuses_without_touching_memory() {
        assert_eq!(allocate_zeroed(usize::MAX), Err(FfiError::OutOfMemory));
        assert_eq!(allocate_zeroed(16), Ok(vec![0; 16]));
    }

    #[test]
    fn opaque_pixel_becomes_premultiplied_colour() {
        let mut canvas = SubtitleCanvas::new(4, 4).unwrap();
        let bytes = [255_u8];
        let rect = canvas.compose(
            [img(2, 1, 1, 1, 1, [255, 200, 100], 255, &bytes)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(
            rect,
            Some(Rect {
                x: 2,
                y: 1,
                width: 1,
                height: 1,
            })
        );
        assert_eq!(pixel(&canvas, 2, 1), [255, 200, 100, 255]);
        assert_eq!(pixel(&canvas, 0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(&canvas, 3, 3), [0, 0, 0, 0]);
    }

    #[test]
    fn coverage_scales_colour_and_alpha() {
        let mut canvas = SubtitleCanvas::new(2, 2).unwrap();
        let bytes = [128_u8];
        canvas.compose(
            [img(0, 0, 1, 1, 1, [255, 200, 100], 255, &bytes)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(pixel(&canvas, 0, 0), [128, 100, 50, 128]);
    }

    #[test]
    fn opacity_scales_alpha_and_zero_draws_nothing() {
        let mut canvas = SubtitleCanvas::new(2, 2).unwrap();
        let bytes = [255_u8];
        let rect = canvas.compose(
            [img(0, 0, 1, 1, 1, [255, 200, 100], 0, &bytes)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(rect, None);
        assert_eq!(canvas.dirty(), None);
        assert_eq!(pixel(&canvas, 0, 0), [0, 0, 0, 0]);

        canvas.compose(
            [img(0, 0, 1, 1, 1, [200, 100, 50], 128, &bytes)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(pixel(&canvas, 0, 0), [100, 50, 25, 128]);

        canvas.compose(
            [img(0, 0, 1, 1, 1, [200, 100, 50], 255, &bytes)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(pixel(&canvas, 0, 0), [200, 100, 50, 255]);
    }

    #[test]
    fn later_image_composites_over_earlier_in_srgb_space() {
        let mut canvas = SubtitleCanvas::new(2, 2).unwrap();
        let first = [255_u8];
        let second = [128_u8];
        canvas.compose(
            [
                img(0, 0, 1, 1, 1, [64, 64, 64], 255, &first),
                img(0, 0, 1, 1, 1, [192, 192, 192], 255, &second),
            ],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(pixel(&canvas, 0, 0), [128, 128, 128, 255]);
    }

    #[test]
    fn images_composite_in_list_order() {
        let mut canvas = SubtitleCanvas::new(1, 1).unwrap();
        let full = [255_u8];
        let half = [128_u8];
        canvas.compose(
            [
                img(0, 0, 1, 1, 1, [255, 0, 0], 255, &full),
                img(0, 0, 1, 1, 1, [0, 255, 0], 255, &half),
                img(0, 0, 1, 1, 1, [0, 0, 255], 255, &half),
            ],
            AssMatrix::None,
            BT709_TV,
        );
        // After [0,255,0] @ 128 over [255,0,0]: [127, 128, 0, 255].
        // After [0,0,255] @ 128 over that: [63, 64, 128, 255].
        assert_eq!(pixel(&canvas, 0, 0), [63, 64, 128, 255]);
    }

    #[test]
    fn changing_colour_with_ycbcr_header_mangles_before_blending() {
        let mut canvas = SubtitleCanvas::new(1, 1).unwrap();
        let full = [255_u8];
        canvas.compose(
            [img(0, 0, 1, 1, 1, [255, 0, 0], 255, &full)],
            AssMatrix::Bt709Tv,
            BT601_TV,
        );
        assert_eq!(pixel(&canvas, 0, 0), [233, 0, 2, 255]);

        canvas.compose(
            [img(0, 0, 1, 1, 1, [255, 0, 0], 255, &full)],
            AssMatrix::Bt709Tv,
            BT709_TV,
        );
        assert_eq!(pixel(&canvas, 0, 0), [255, 0, 0, 255]);
    }

    #[test]
    fn dirty_rect_is_the_bounding_box_of_drawn_images_clipped_to_canvas() {
        let mut canvas = SubtitleCanvas::new(10, 10).unwrap();
        let bytes = [255_u8; 4];
        let rect = canvas.compose(
            [
                img(-1, -1, 2, 2, 2, [255, 255, 255], 255, &bytes),
                img(9, 9, 2, 2, 2, [255, 255, 255], 255, &bytes),
            ],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(
            rect,
            Some(Rect {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            })
        );
        assert_eq!(canvas.dirty(), rect);
        assert_eq!(pixel(&canvas, 0, 0), [255, 255, 255, 255]);
        assert_eq!(pixel(&canvas, 9, 9), [255, 255, 255, 255]);
        assert_eq!(pixel(&canvas, 5, 5), [0, 0, 0, 0]);
    }

    #[test]
    fn recorded_dirty_is_only_the_new_content() {
        let mut canvas = SubtitleCanvas::new(10, 10).unwrap();
        let dot = [255_u8];
        let r1 = canvas.compose(
            [img(1, 1, 1, 1, 1, [255, 255, 255], 255, &dot)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(
            r1,
            Some(Rect {
                x: 1,
                y: 1,
                width: 1,
                height: 1,
            })
        );
        assert_eq!(canvas.dirty(), r1);

        let r2 = canvas.compose(
            [img(5, 4, 1, 1, 1, [255, 255, 255], 255, &dot)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(
            r2,
            Some(Rect {
                x: 1,
                y: 1,
                width: 5,
                height: 4,
            })
        );
        assert_eq!(
            canvas.dirty(),
            Some(Rect {
                x: 5,
                y: 4,
                width: 1,
                height: 1,
            })
        );
        assert_eq!(pixel(&canvas, 1, 1), [0, 0, 0, 0]);
        assert_eq!(pixel(&canvas, 5, 4), [255, 255, 255, 255]);

        let r3 = canvas.compose(
            [img(2, 6, 1, 1, 1, [255, 255, 255], 255, &dot)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(
            r3,
            Some(Rect {
                x: 2,
                y: 4,
                width: 4,
                height: 3,
            })
        );
        assert_eq!(
            canvas.dirty(),
            Some(Rect {
                x: 2,
                y: 6,
                width: 1,
                height: 1,
            })
        );

        let block = [255_u8; 6];
        canvas.compose(
            [img(1, 2, 2, 3, 2, [255, 255, 255], 255, &block)],
            AssMatrix::None,
            BT709_TV,
        );
        let r4 = canvas.compose(
            [img(2, 2, 1, 1, 1, [255, 255, 255], 255, &dot)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(
            r4,
            Some(Rect {
                x: 1,
                y: 2,
                width: 2,
                height: 3,
            })
        );
        assert_eq!(
            canvas.dirty(),
            Some(Rect {
                x: 2,
                y: 2,
                width: 1,
                height: 1,
            })
        );
    }

    #[test]
    fn image_outside_canvas_draws_nothing() {
        let mut canvas = SubtitleCanvas::new(4, 4).unwrap();
        let dot = [255_u8];
        for (x, y) in [
            (-1, 0),
            (0, -1),
            (4, 0),
            (0, 4),
            (-2, 1),
            (5, 1),
            (1, -2),
            (1, 5),
        ] {
            let rect = canvas.compose(
                [img(x, y, 1, 1, 1, [255, 255, 255], 255, &dot)],
                AssMatrix::None,
                BT709_TV,
            );
            assert_eq!(rect, None);
            assert_eq!(canvas.dirty(), None);
        }
    }

    #[test]
    fn zero_size_images_are_skipped() {
        // Zero-size Image values are rejected at construction, so this covers zero-coverage bitmaps.
        let mut canvas = SubtitleCanvas::new(4, 4).unwrap();
        let zero = [0_u8; 4];
        let rect = canvas.compose(
            [img(0, 0, 2, 2, 2, [255, 255, 255], 255, &zero)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(rect, None);
        assert_eq!(canvas.dirty(), None);
    }

    #[test]
    fn last_row_is_read_without_stride_padding() {
        let mut canvas = SubtitleCanvas::new(8, 4).unwrap();
        // Exact 12-byte slice for 4x2 stride 8: row 0 = [0..4], padding = [4..8], row 1 = [8..12].
        let bytes: [u8; 12] = [255, 0, 255, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0, 255, 0, 255];
        canvas.compose(
            [img(1, 1, 4, 2, 8, [255, 255, 255], 255, &bytes)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(pixel(&canvas, 1, 1), [255, 255, 255, 255]);
        assert_eq!(pixel(&canvas, 2, 1), [0, 0, 0, 0]);
        assert_eq!(pixel(&canvas, 3, 1), [255, 255, 255, 255]);
        assert_eq!(pixel(&canvas, 4, 1), [0, 0, 0, 0]);
        assert_eq!(pixel(&canvas, 5, 1), [0, 0, 0, 0]);
        assert_eq!(pixel(&canvas, 1, 2), [0, 0, 0, 0]);
        assert_eq!(pixel(&canvas, 2, 2), [255, 255, 255, 255]);
        assert_eq!(pixel(&canvas, 3, 2), [0, 0, 0, 0]);
        assert_eq!(pixel(&canvas, 4, 2), [255, 255, 255, 255]);
    }

    #[test]
    fn compose_with_no_images_clears_previous_frame_and_reports_dirty() {
        let mut canvas = SubtitleCanvas::new(4, 4).unwrap();
        let dot = [255_u8];
        let drawn = canvas.compose(
            [img(2, 2, 1, 1, 1, [255, 255, 255], 255, &dot)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(drawn, canvas.dirty());
        let cleared = canvas.compose([], AssMatrix::None, BT709_TV);
        assert_eq!(cleared, drawn);
        assert_eq!(canvas.dirty(), None);
        assert_eq!(pixel(&canvas, 2, 2), [0, 0, 0, 0]);
        assert_eq!(canvas.compose([], AssMatrix::None, BT709_TV), None);

        let top = canvas.compose(
            [img(1, 0, 1, 1, 1, [255, 255, 255], 255, &dot)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(
            top,
            Some(Rect {
                x: 1,
                y: 0,
                width: 1,
                height: 1,
            })
        );
        assert_eq!(canvas.clear(), top);
        assert_eq!(canvas.dirty(), None);
        assert_eq!(pixel(&canvas, 1, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn buffer_capacity_is_reused_across_frames() {
        let mut canvas = SubtitleCanvas::new(16, 16).unwrap();
        let cap = canvas.pixels.capacity();
        let dot = [255_u8];
        canvas.compose(
            [img(3, 3, 1, 1, 1, [255, 255, 255], 255, &dot)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(canvas.pixels.capacity(), cap);
        canvas.clear();
        assert_eq!(canvas.pixels.capacity(), cap);
        canvas.compose(
            [img(8, 8, 1, 1, 1, [128, 64, 32], 200, &dot)],
            AssMatrix::None,
            BT709_TV,
        );
        assert_eq!(canvas.pixels.capacity(), cap);
    }

    fn bitmap(x: u32, y: u32, width: u32, height: u32, colours: &[u32]) -> BitmapImage {
        let indices: Vec<u8> = (0..).take(colours.len()).collect();
        BitmapImage::from_indexed(x, y, width, height, width as usize, &indices, colours).unwrap()
    }

    fn rect(x: u32, y: u32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn bitmaps_at_scale_one_are_copied_exactly() {
        let mut canvas = SubtitleCanvas::new(8, 6).unwrap();
        let image = bitmap(
            3,
            2,
            2,
            2,
            &[0xFFFF_0000, 0x8000_FF00, 0x0100_00FF, 0x40FF_FFFF],
        );
        let drawn = canvas.compose_bitmaps(&[image], (8, 6), rect(0, 0, 8, 6));
        assert_eq!(drawn, Some(rect(3, 2, 2, 2)));
        assert_eq!(canvas.dirty(), drawn);
        for y in 0..6 {
            for x in 0..8 {
                let expected = match (x, y) {
                    (3, 2) => [255, 0, 0, 255],
                    (4, 2) => [0, 128, 0, 128],
                    (3, 3) => [0, 0, 1, 1],
                    (4, 3) => [64, 64, 64, 64],
                    _ => [0; 4],
                };
                assert_eq!(pixel(&canvas, x, y), expected, "({x}, {y})");
            }
        }
    }

    // Bilinear sample of premultiplied texels at (u, v), transparent outside.
    fn reference_sample(texels: &[[u8; 4]; 4], u: f64, v: f64) -> [u8; 4] {
        let mut sum = [0.0_f64; 4];
        for (index, texel) in texels.iter().enumerate() {
            let tx = f64::from(u8::try_from(index % 2).unwrap());
            let ty = f64::from(u8::try_from(index / 2).unwrap());
            let weight = (1.0 - (u - tx).abs()).max(0.0) * (1.0 - (v - ty).abs()).max(0.0);
            for channel in 0..4 {
                sum[channel] += weight * f64::from(texel[channel]);
            }
        }
        // A weighted mean of bytes, rounded, is a byte.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let rounded = sum.map(|value| value.round() as u8);
        rounded
    }

    #[test]
    fn bitmaps_scale_into_the_video_rectangle() {
        let mut canvas = SubtitleCanvas::new(24, 32).unwrap();
        let image = bitmap(
            1,
            0,
            2,
            2,
            &[0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0x80FF_FFFF],
        );
        let texels = [
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [128, 128, 128, 128],
        ];
        // A 4x3 picture shown at twice the size, offset by (10, 20).
        let drawn = canvas.compose_bitmaps(&[image], (4, 3), rect(10, 20, 8, 6));
        for y in 0..32 {
            for x in 0..24 {
                let inside = (10..18).contains(&x) && (20..26).contains(&y);
                let expected = if inside {
                    let u = (f64::from(x - 10) + 0.5) * 4.0 / 8.0 - 0.5 - 1.0;
                    let v = (f64::from(y - 20) + 0.5) * 3.0 / 6.0 - 0.5;
                    reference_sample(&texels, u, v)
                } else {
                    [0; 4]
                };
                assert_eq!(pixel(&canvas, x, y), expected, "({x}, {y})");
            }
        }
        // The top edge is cut at the video rectangle.
        assert_eq!(drawn, Some(rect(11, 20, 6, 5)));
    }

    // Composes a 4x3 picture-filling image into `video` and compares every canvas pixel with the
    // f64 reference. One code of difference is allowed: the canvas uses 16-bit weights, so a value
    // that lies on a rounding tie may round the other way.
    fn assert_scaled_like_the_reference(video: Rect) {
        let colours = [
            0xFFFF_0000,
            0xFF00_FF00,
            0xFF00_00FF,
            0xFFFF_FFFF,
            0x80FF_FF00,
            0x00FF_FFFF,
            0x4000_FFFF,
            0xC0FF_00FF,
            0xFF00_0000,
            0x20FF_FFFF,
            0xFF80_8080,
            0xE010_2030,
        ];
        let image = bitmap(0, 0, 4, 3, &colours);
        let mut canvas = SubtitleCanvas::new(16, 12).unwrap();
        canvas.compose_bitmaps(&[image], (4, 3), video);
        let texel = |column: u32, row: u32| {
            let [alpha, red, green, blue] = colours[(row * 4 + column) as usize].to_be_bytes();
            let scale = |c: u8| f64::from(c) * f64::from(alpha) / 255.0;
            [
                scale(red).round(),
                scale(green).round(),
                scale(blue).round(),
                f64::from(alpha),
            ]
        };
        for y in 0..12 {
            for x in 0..16 {
                let inside = (video.x..video.x + video.width).contains(&x)
                    && (video.y..video.y + video.height).contains(&y);
                let mut expected = [0.0_f64; 4];
                if inside {
                    let u = (f64::from(x - video.x) + 0.5) * 4.0 / f64::from(video.width) - 0.5;
                    let v = (f64::from(y - video.y) + 0.5) * 3.0 / f64::from(video.height) - 0.5;
                    for row in 0..3 {
                        for column in 0..4 {
                            let weight = (1.0 - (u - f64::from(column)).abs()).max(0.0)
                                * (1.0 - (v - f64::from(row)).abs()).max(0.0);
                            for (sum, value) in expected.iter_mut().zip(texel(column, row)) {
                                *sum += weight * value;
                            }
                        }
                    }
                }
                let actual = pixel(&canvas, x, y);
                for (channel, value) in actual.into_iter().zip(expected) {
                    assert!(
                        (f64::from(channel) - value.round()).abs() <= 1.0,
                        "({x}, {y}) of {video:?}: {actual:?} {expected:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn bitmaps_scale_by_different_fractions_per_axis() {
        assert_scaled_like_the_reference(rect(3, 2, 10, 5));
        assert_scaled_like_the_reference(rect(0, 0, 7, 11));
    }

    #[test]
    fn bitmaps_scale_down() {
        assert_scaled_like_the_reference(rect(1, 1, 3, 2));
    }

    #[test]
    fn bitmaps_are_clipped_to_the_video_rectangle_and_the_canvas() {
        let mut canvas = SubtitleCanvas::new(4, 4).unwrap();
        let image = bitmap(0, 0, 2, 2, &[0xFFFF_FFFF; 4]);
        let images = std::slice::from_ref(&image);
        assert_eq!(
            canvas.compose_bitmaps(images, (2, 2), rect(3, 3, 8, 8)),
            Some(rect(3, 3, 1, 1))
        );
        assert_eq!(canvas.pixels().iter().filter(|&&byte| byte != 0).count(), 4);
        // A rectangle beyond the canvas draws nothing and clears the previous frame.
        assert_eq!(
            canvas.compose_bitmaps(images, (2, 2), rect(9, 9, 2, 2)),
            Some(rect(3, 3, 1, 1))
        );
        assert_eq!(canvas.dirty(), None);
        assert!(canvas.pixels().iter().all(|&byte| byte == 0));
    }

    #[test]
    fn a_zero_source_or_video_side_draws_nothing() {
        let mut canvas = SubtitleCanvas::new(4, 4).unwrap();
        let image = bitmap(0, 0, 2, 2, &[0xFFFF_FFFF; 4]);
        let images = std::slice::from_ref(&image);
        for (source, video) in [
            ((0, 2), rect(0, 0, 4, 4)),
            ((2, 0), rect(0, 0, 4, 4)),
            ((2, 2), rect(0, 0, 0, 4)),
            ((2, 2), rect(0, 0, 4, 0)),
        ] {
            canvas.compose_bitmaps(images, (2, 2), rect(0, 0, 2, 2));
            assert_eq!(
                canvas.compose_bitmaps(images, source, video),
                Some(rect(0, 0, 2, 2)),
                "{source:?} {video:?}"
            );
            assert_eq!(canvas.dirty(), None);
            assert!(canvas.pixels().iter().all(|&byte| byte == 0));
        }
    }

    #[test]
    fn bitmaps_blend_over_each_other_and_report_the_dirty_union() {
        let mut canvas = SubtitleCanvas::new(8, 8).unwrap();
        let capacity = canvas.pixels.capacity();
        let columns = canvas.columns.capacity();
        let whole = rect(0, 0, 8, 8);
        let below = bitmap(1, 1, 1, 1, &[0xFF40_8020]);
        let above = bitmap(1, 1, 1, 1, &[0x80C0_C0C0]);
        let beside = bitmap(4, 5, 1, 1, &[0x80FF_0000]);
        let clear = bitmap(7, 7, 1, 1, &[0x00FF_FFFF]);
        let first = canvas.compose_bitmaps(
            &[below, above.clone(), beside.clone(), clear],
            (8, 8),
            whole,
        );
        assert_eq!(first, Some(rect(1, 1, 4, 5)));
        // above is [96, 96, 96, 128] premultiplied; the rest of below shows through by 127/255.
        assert_eq!(pixel(&canvas, 1, 1), [128, 160, 112, 255]);
        assert_eq!(pixel(&canvas, 4, 5), [128, 0, 0, 128]);
        assert_eq!(pixel(&canvas, 7, 7), [0; 4]);

        // Over itself: alpha 128 + 128 * 127 / 255.
        let second = canvas.compose_bitmaps(&[beside.clone(), beside], (8, 8), whole);
        assert_eq!(second, Some(rect(1, 1, 4, 5)));
        assert_eq!(pixel(&canvas, 4, 5), [192, 0, 0, 192]);
        assert_eq!(pixel(&canvas, 1, 1), [0; 4]);
        assert_eq!(canvas.dirty(), Some(rect(4, 5, 1, 1)));

        let third = canvas.compose_bitmaps(&[above], (8, 8), whole);
        assert_eq!(third, Some(rect(1, 1, 4, 5)));
        assert_eq!(
            canvas.compose_bitmaps(&[], (8, 8), whole),
            Some(rect(1, 1, 1, 1))
        );
        assert_eq!(canvas.compose_bitmaps(&[], (8, 8), whole), None);
        assert_eq!(canvas.pixels.capacity(), capacity);
        assert_eq!(canvas.columns.capacity(), columns);
    }

    // Compares integer premultiplied sRGB over against an f64 reference (<= 1 LSB per layer,
    // <= 2 LSB chained across two layers).
    fn reference_over(dst: [u8; 4], src: [u8; 3], cov: u8, opacity: u8) -> [u8; 4] {
        let a = (f64::from(cov) / 255.0) * (f64::from(opacity) / 255.0);
        let inv = 1.0 - a;
        let out_c = |s: u8, d: u8| -> u8 {
            // clamped to 0.0..=255.0 after rounding
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let v = (f64::from(s) * a + f64::from(d) * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
            v
        };
        // clamped to 0.0..=255.0 after rounding
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let out_a = ((a + f64::from(dst[3]) / 255.0 * inv) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8;
        [
            out_c(src[0], dst[0]),
            out_c(src[1], dst[1]),
            out_c(src[2], dst[2]),
            out_a,
        ]
    }

    #[test]
    fn compose_matches_an_f64_reference() {
        let mut canvas = SubtitleCanvas::new(1, 1).unwrap();
        let table = [
            ([0, 0, 0], 255, 255, [255, 255, 255], 128, 128),
            ([255, 128, 64], 200, 180, [10, 200, 250], 100, 150),
            ([64, 64, 64], 255, 255, [192, 192, 192], 128, 255),
        ];
        for (s1, c1, o1, s2, c2, o2) in table {
            let b1 = [c1];
            let b2 = [c2];
            canvas.compose(
                [
                    img(0, 0, 1, 1, 1, s1, o1, &b1),
                    img(0, 0, 1, 1, 1, s2, o2, &b2),
                ],
                AssMatrix::None,
                BT709_TV,
            );
            let step1 = reference_over([0, 0, 0, 0], s1, c1, o1);
            let expected = reference_over(step1, s2, c2, o2);
            let actual = pixel(&canvas, 0, 0);
            for ch in 0..4 {
                assert!(actual[ch].abs_diff(expected[ch]) <= 1);
            }
        }

        let canvas = std::cell::RefCell::new(canvas);
        let mut runner =
            proptest::test_runner::TestRunner::new(proptest::test_runner::Config::with_cases(128));
        let strategy = (
            any::<[u8; 3]>(),
            any::<u8>(),
            any::<u8>(),
            any::<[u8; 3]>(),
            any::<u8>(),
            any::<u8>(),
        );
        runner
            .run(&strategy, |(s1, c1, o1, s2, c2, o2)| {
                let b1 = [c1];
                let b2 = [c2];
                let mut canvas = canvas.borrow_mut();

                // Single layer over transparent dst: error <= 1 LSB (0.5 from alpha + 0.5 from RGB).
                canvas.compose([img(0, 0, 1, 1, 1, s1, o1, &b1)], AssMatrix::None, BT709_TV);
                let dst1 = pixel(&canvas, 0, 0);
                let ref1 = reference_over([0, 0, 0, 0], s1, c1, o1);
                for ch in 0..4 {
                    prop_assert!(
                        dst1[ch].abs_diff(ref1[ch]) <= 1,
                        "step1 ch={ch} actual={dst1:?} expected={ref1:?}"
                    );
                }

                // Second layer over actual premultiplied dst1: error <= 1 LSB per layer,
                // and <= 2 LSB chained against unrounded two-layer f64.
                canvas.compose(
                    [
                        img(0, 0, 1, 1, 1, s1, o1, &b1),
                        img(0, 0, 1, 1, 1, s2, o2, &b2),
                    ],
                    AssMatrix::None,
                    BT709_TV,
                );
                let actual = pixel(&canvas, 0, 0);
                let expected_from_dst1 = reference_over(dst1, s2, c2, o2);
                let expected_chained = reference_over(ref1, s2, c2, o2);
                for ch in 0..4 {
                    prop_assert!(
                        actual[ch].abs_diff(expected_from_dst1[ch]) <= 1,
                        "step2 ch={ch} actual={actual:?} expected={expected_from_dst1:?}"
                    );
                    prop_assert!(
                        actual[ch].abs_diff(expected_chained[ch]) <= 2,
                        "chained ch={ch} actual={actual:?} expected={expected_chained:?}"
                    );
                }
                Ok(())
            })
            .unwrap();
    }
}
