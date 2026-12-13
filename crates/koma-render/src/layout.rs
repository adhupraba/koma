//! Where the picture sits in the target surface: letterbox and pillarbox placement in whole physical pixels,
//! taking the stream's sample aspect ratio into account (step 5 design, section 5.3).

use std::cmp::Ordering;

/// A rectangle in whole physical pixels, with its origin at the top-left corner of the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Horizontal offset from the left edge of the target, in pixels.
    pub x: u32,
    /// Vertical offset from the top edge of the target, in pixels.
    pub y: u32,
    /// Width of the picture area, in pixels.
    pub width: u32,
    /// Height of the picture area, in pixels.
    pub height: u32,
}

fn fit(numerator: u128, denominator: u128, limit: u32) -> u32 {
    let rounded = (numerator + denominator / 2) / denominator;
    u32::try_from(rounded).unwrap_or(limit).clamp(1, limit)
}

/// Computes the largest centred rectangle inside `target` that preserves the display aspect ratio of a `frame` with
/// `sample_aspect` `(numerator, denominator)`, in whole physical pixels.
///
/// Returns `None` if either dimension of `target` or `frame` is zero. A sample aspect ratio with a zero numerator or
/// denominator is treated as square pixels (`1:1`). The computed width and height are rounded to the nearest whole
/// pixel and clamped to at least 1 pixel and at most the target's size, so the returned rectangle always lies inside
/// `target`.
#[must_use]
pub fn letterbox(frame: (u32, u32), sample_aspect: (u32, u32), target: (u32, u32)) -> Option<Rect> {
    if target.0 == 0 || target.1 == 0 || frame.0 == 0 || frame.1 == 0 {
        return None;
    }
    let (sar_num, sar_den) = if sample_aspect.0 == 0 || sample_aspect.1 == 0 {
        (1_u128, 1_u128)
    } else {
        (u128::from(sample_aspect.0), u128::from(sample_aspect.1))
    };
    let display_w = u128::from(frame.0) * sar_num;
    let display_h = u128::from(frame.1) * sar_den;
    let target_w = u128::from(target.0);
    let target_h = u128::from(target.1);

    let (width, height) = match (display_w * target_h).cmp(&(target_w * display_h)) {
        Ordering::Equal => (target.0, target.1),
        Ordering::Greater => (target.0, fit(target_w * display_h, display_w, target.1)),
        Ordering::Less => (fit(target_h * display_w, display_h, target.0), target.1),
    };
    Some(Rect {
        x: (target.0 - width) / 2,
        y: (target.1 - height) / 2,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixteen_by_nine_into_sixteen_by_ten_is_letterboxed() {
        assert_eq!(
            letterbox((1920, 1080), (1, 1), (2560, 1600)),
            Some(Rect {
                x: 0,
                y: 80,
                width: 2560,
                height: 1440,
            })
        );
    }

    #[test]
    fn anamorphic_pal_sixteen_by_nine_fills_full_hd() {
        // 720 × 576 with SAR 64:45 has display size 1024 × 576 (16:9).
        assert_eq!(
            letterbox((720, 576), (64, 45), (1920, 1080)),
            Some(Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            })
        );
        // Same anamorphic 16:9 frame into 16:10 is letterboxed using the SAR.
        assert_eq!(
            letterbox((720, 576), (64, 45), (1920, 1200)),
            Some(Rect {
                x: 0,
                y: 60,
                width: 1920,
                height: 1080,
            })
        );
    }

    #[test]
    fn anamorphic_pal_four_by_three_is_pillarboxed_in_full_hd() {
        // 720 × 576 with SAR 16:15 has display size 768 × 576 (4:3).
        assert_eq!(
            letterbox((720, 576), (16, 15), (1920, 1080)),
            Some(Rect {
                x: 240,
                y: 0,
                width: 1440,
                height: 1080,
            })
        );
    }

    #[test]
    fn zero_sample_aspect_parts_count_as_square_pixels() {
        let expected = Some(Rect {
            x: 0,
            y: 80,
            width: 2560,
            height: 1440,
        });
        assert_eq!(letterbox((1920, 1080), (0, 0), (2560, 1600)), expected);
        assert_eq!(letterbox((1920, 1080), (0, 1), (2560, 1600)), expected);
        assert_eq!(letterbox((1920, 1080), (1, 0), (2560, 1600)), expected);
    }

    #[test]
    fn empty_target_or_frame_returns_none() {
        assert_eq!(letterbox((1920, 1080), (1, 1), (0, 0)), None);
        assert_eq!(letterbox((1920, 1080), (1, 1), (0, 1080)), None);
        assert_eq!(letterbox((1920, 1080), (1, 1), (1920, 0)), None);
        assert_eq!(letterbox((0, 1080), (1, 1), (1920, 1080)), None);
        assert_eq!(letterbox((1920, 0), (1, 1), (1920, 1080)), None);
    }

    #[test]
    fn one_by_one_target_always_produces_a_one_by_one_rect() {
        let one = Some(Rect {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        });
        assert_eq!(letterbox((1920, 1080), (1, 1), (1, 1)), one);
        assert_eq!(letterbox((10_000, 1), (1, 1), (1, 1)), one);
        assert_eq!(letterbox((1, 10_000), (1, 1), (1, 1)), one);
    }

    #[test]
    fn non_integer_dimensions_round_to_nearest_whole_pixel() {
        // 4:3 into 10 × 10 → exact height 7.5 → rounds half-up to 8, centred at y = 1.
        assert_eq!(
            letterbox((4, 3), (1, 1), (10, 10)),
            Some(Rect {
                x: 0,
                y: 1,
                width: 10,
                height: 8,
            })
        );
        // 4:1 into 9 × 10 → exact height 2.25 → rounds down to 2, centred at y = 4.
        assert_eq!(
            letterbox((4, 1), (1, 1), (9, 10)),
            Some(Rect {
                x: 0,
                y: 4,
                width: 9,
                height: 2,
            })
        );
        // 3:4 into 10 × 10 → exact width 7.5 → rounds half-up to 8, centred at x = 1.
        assert_eq!(
            letterbox((3, 4), (1, 1), (10, 10)),
            Some(Rect {
                x: 1,
                y: 0,
                width: 8,
                height: 10,
            })
        );
        // Odd denominator: 3:1 into 10 × 10 → exact height 3.333… (< 0.5) → rounds down to 3.
        assert_eq!(
            letterbox((3, 1), (1, 1), (10, 10)),
            Some(Rect {
                x: 0,
                y: 3,
                width: 10,
                height: 3,
            })
        );
        // Odd denominator: 3:1 into 11 × 10 → exact height 3.666… (> 0.5) → rounds up to 4.
        assert_eq!(
            letterbox((3, 1), (1, 1), (11, 10)),
            Some(Rect {
                x: 0,
                y: 3,
                width: 11,
                height: 4,
            })
        );
    }

    #[test]
    fn extreme_aspect_ratios_clamp_to_at_least_one_pixel_and_stay_within_target() {
        let wide = letterbox((10_000, 1), (1, 1), (100, 100));
        assert_eq!(
            wide,
            Some(Rect {
                x: 0,
                y: 49,
                width: 100,
                height: 1,
            })
        );
        let tall = letterbox((1, 10_000), (1, 1), (100, 100));
        assert_eq!(
            tall,
            Some(Rect {
                x: 49,
                y: 0,
                width: 1,
                height: 100,
            })
        );
    }

    #[test]
    fn large_dimensions_do_not_overflow() {
        assert_eq!(
            letterbox((u32::MAX, u32::MAX), (u32::MAX, u32::MAX), (1920, 1080)),
            Some(Rect {
                x: 420,
                y: 0,
                width: 1080,
                height: 1080,
            })
        );
        // Unequal aspect at u32::MAX invokes fit() with ~2^96 intermediates rather than short-circuiting.
        assert_eq!(
            letterbox(
                (u32::MAX, u32::MAX - 1),
                (u32::MAX, u32::MAX),
                (u32::MAX, u32::MAX),
            ),
            Some(Rect {
                x: 0,
                y: 0,
                width: u32::MAX,
                height: u32::MAX - 1,
            })
        );
    }
}
