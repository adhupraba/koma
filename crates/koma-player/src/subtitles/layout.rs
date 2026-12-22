//! Where subtitles are drawn: the size of their canvas, and the rectangle of the picture in it.

use koma_render::layout::{Rect as Area, letterbox};
use koma_subs::{MAX_CANVAS_SIDE, Margins, Rect, RendererConfig};

use super::VideoGeometry;

/// The renderer's configuration for `video` shown in `output`, and the rectangle of the picture in it. Without an output the canvas is
/// the display size and the picture fills it. `None` when the video or the output is empty.
#[cfg_attr(not(test), expect(dead_code, reason = "used from plan task 8"))]
pub(crate) fn layout(
    video: &VideoGeometry,
    output: Option<(u32, u32)>,
) -> Option<(RendererConfig, Rect)> {
    let (storage_width, storage_height) = display_size(video);
    let (width, height) = output.unwrap_or((storage_width, storage_height));
    let fitted = letterbox(
        (video.width, video.height),
        video.sample_aspect,
        (width, height),
    )?;
    // The display size is rounded, so fitting the picture into it could leave bars.
    let picture = match output {
        Some(_) => fitted,
        None => Area {
            x: 0,
            y: 0,
            width,
            height,
        },
    };
    let margin = |pixels: u32| i32::try_from(pixels).unwrap_or(i32::MAX);
    let margins = Margins {
        top: margin(picture.y),
        bottom: margin(height - picture.y - picture.height),
        left: margin(picture.x),
        right: margin(width - picture.x - picture.width),
    };
    let config = RendererConfig {
        width,
        height,
        storage_width,
        storage_height,
        margins,
    };
    let rect = Rect {
        x: picture.x,
        y: picture.y,
        width: picture.width,
        height: picture.height,
    };
    Some((config, rect))
}

/// The size of the video in square pixels, scaled down with its shape kept when a side is too long for a canvas.
fn display_size(video: &VideoGeometry) -> (u32, u32) {
    let (num, den) = match video.sample_aspect {
        (0, _) | (_, 0) => (1, 1),
        (num, den) => (u64::from(num), u64::from(den)),
    };
    let width = (u64::from(video.width) * num + den / 2) / den;
    let height = u64::from(video.height);
    let side = u64::from(MAX_CANVAS_SIDE);
    let longest = width.max(height).max(side);
    let scale = |length: u64| {
        let scaled =
            (u128::from(length) * u128::from(side) + u128::from(longest / 2)) / u128::from(longest);
        // At most `side`, because no length is longer than the longest.
        u32::try_from(scaled.max(1)).unwrap_or(MAX_CANVAS_SIDE)
    };
    (scale(width), scale(height))
}

#[cfg(test)]
mod tests {
    use koma_subs::{VideoColour, VideoMatrix};

    use super::*;

    fn video(width: u32, height: u32, sample_aspect: (u32, u32)) -> VideoGeometry {
        VideoGeometry {
            width,
            height,
            sample_aspect,
            colour: VideoColour {
                matrix: VideoMatrix::Bt709,
                full_range: false,
            },
            frame_rate: None,
        }
    }

    /// The output size, the storage size, and the margins as top, bottom, left and right.
    type Sizes = ((u32, u32), (u32, u32), [i32; 4]);

    /// The layout, after a check that the video rectangle lies inside the margins.
    fn sizes(video: &VideoGeometry, output: Option<(u32, u32)>) -> Sizes {
        let (config, rect) = layout(video, output).unwrap();
        let margins = config.margins;
        let around = [margins.top, margins.bottom, margins.left, margins.right];
        let [top, bottom, left, right] = around.map(|side| u32::try_from(side).unwrap());
        assert_eq!((rect.x, rect.y), (left, top));
        assert_eq!(rect.x + rect.width + right, config.width);
        assert_eq!(rect.y + rect.height + bottom, config.height);
        (
            (config.width, config.height),
            (config.storage_width, config.storage_height),
            around,
        )
    }

    #[test]
    fn layout_places_margins_around_the_letterboxed_picture() {
        let film = video(1920, 1080, (1, 1));
        let storage = (1920, 1080);
        assert_eq!(
            sizes(&film, Some((2560, 1600))),
            ((2560, 1600), storage, [80, 80, 0, 0])
        );
        let (_, rect) = layout(&film, Some((2560, 1600))).unwrap();
        let picture = Rect {
            x: 0,
            y: 80,
            width: 2560,
            height: 1440,
        };
        assert_eq!(rect, picture);
        // An odd rest goes to the bottom and the right.
        assert_eq!(
            sizes(&film, Some((2560, 1601))),
            ((2560, 1601), storage, [80, 81, 0, 0])
        );
        assert_eq!(
            sizes(&video(1440, 1080, (1, 1)), Some((1921, 1080))),
            ((1921, 1080), (1440, 1080), [0, 0, 240, 241])
        );
        // Without an output it is the display size.
        assert_eq!(sizes(&film, None), (storage, storage, [0; 4]));
    }

    #[test]
    fn layout_uses_the_display_size_of_anamorphic_video() {
        let display = |width, aspect| sizes(&video(width, 576, aspect), None).1;
        assert_eq!(display(720, (64, 45)), (1024, 576));
        assert_eq!(
            sizes(&video(720, 576, (64, 45)), None),
            ((1024, 576), (1024, 576), [0; 4])
        );
        // Rounded to the nearest pixel.
        assert_eq!(display(719, (64, 45)), (1023, 576));
        assert_eq!(display(721, (64, 45)), (1025, 576));
        // An unknown shape is square.
        for aspect in [(0, 1), (1, 0), (0, 0)] {
            assert_eq!(display(720, aspect), (720, 576));
        }
    }

    #[test]
    fn layout_clamps_a_huge_display_size() {
        let size = (16_384, 2);
        assert_eq!(
            sizes(&video(1000, 10, (100, 1)), None),
            (size, size, [0; 4])
        );
        // The rounded size is not quite the video's shape, and still leaves no bars.
        let size = (4, 16_384);
        assert_eq!(
            sizes(&video(10, 40_000, (1, 1)), None),
            (size, size, [0; 4])
        );
        // A side never rounds away, and no product overflows.
        let size = (16_384, 1);
        let wide = video(u32::MAX, 1, (u32::MAX, 1));
        assert_eq!(sizes(&wide, None), (size, size, [0; 4]));
        // The storage size is clamped with an output too.
        assert_eq!(
            sizes(&video(1000, 10, (100, 1)), Some((800, 600))).1,
            (16_384, 2)
        );
    }

    #[test]
    fn layout_of_an_empty_output_is_none() {
        for output in [(0, 600), (800, 0)] {
            assert_eq!(layout(&video(1920, 1080, (1, 1)), Some(output)), None);
        }
        for (width, height) in [(0, 1080), (1920, 0)] {
            for output in [None, Some((800, 600))] {
                assert_eq!(layout(&video(width, height, (1, 1)), output), None);
            }
        }
    }
}
