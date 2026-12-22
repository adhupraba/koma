//! The decisions of subtitle decoding, kept out of `ffi::subtitle` so its unsafe calls stay thin and the tests reach
//! every branch directly.

use std::ffi::c_int;

use ffmpeg_sys_next as sys;
use koma_core::MediaTime;

/// The most pixels a side of a bitmap rectangle has. FFmpeg's subtitle formats give sizes of at most 16 bits; this
/// bound keeps a damaged file from asking for a huge canvas.
const MAX_SIDE: u32 = 16_384;
/// The most palette entries: the indices are bytes.
const MAX_COLOURS: usize = 256;

/// `AVSubtitle.start_display_time` as a time after the subtitle's presentation time.
pub(crate) fn start_offset(millis: u32) -> MediaTime {
    MediaTime::from_nanos(i64::from(millis) * 1_000_000)
}

/// `AVSubtitle.end_display_time` as a time after the presentation time; `None` for 0 and `u32::MAX`, which decoders give
/// when the subtitle stays until the next one.
pub(crate) fn end_offset(millis: u32) -> Option<MediaTime> {
    (millis != 0 && millis != u32::MAX).then(|| start_offset(millis))
}

/// The kinds of rectangle Koma reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RectKind {
    /// An image of palette indices (`SUBTITLE_BITMAP`).
    Bitmap,
    /// An ASS event line (`SUBTITLE_ASS`).
    Ass,
}

/// What an `AVSubtitleRect.type` value holds; `None` for `SUBTITLE_NONE`, `SUBTITLE_TEXT` (no decoder of Koma's gives
/// it) and unknown values, which are skipped.
pub(crate) fn rect_kind(raw: u32) -> Option<RectKind> {
    const BITMAP: u32 = sys::AVSubtitleType::SUBTITLE_BITMAP as u32;
    const ASS: u32 = sys::AVSubtitleType::SUBTITLE_ASS as u32;
    match raw {
        BITMAP => Some(RectKind::Bitmap),
        ASS => Some(RectKind::Ass),
        _ => None,
    }
}

/// A bitmap rectangle's numbers as the decoder wrote them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RawBitmap {
    /// `x`.
    pub(crate) x: c_int,
    /// `y`.
    pub(crate) y: c_int,
    /// `w`.
    pub(crate) width: c_int,
    /// `h`.
    pub(crate) height: c_int,
    /// `linesize[0]`.
    pub(crate) linesize: c_int,
    /// `nb_colors`.
    pub(crate) colours: c_int,
}

/// A bitmap rectangle's checked numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BitmapGeometry {
    /// The left edge.
    pub(crate) x: u32,
    /// The top edge.
    pub(crate) y: u32,
    /// The width, from 1 to [`MAX_SIDE`].
    pub(crate) width: u32,
    /// The height, from 1 to [`MAX_SIDE`].
    pub(crate) height: u32,
    /// The bytes from one row of indices to the next, at least `width`.
    pub(crate) stride: usize,
    /// The palette entries, at most [`MAX_COLOURS`].
    pub(crate) colours: usize,
}

/// Checks a bitmap rectangle's numbers: `None` when a side is 0, negative or above [`MAX_SIDE`], the stride is less than
/// the width, or `x` or `y` is negative.
pub(crate) fn bitmap_geometry(raw: RawBitmap) -> Option<BitmapGeometry> {
    let side = |value| {
        u32::try_from(value)
            .ok()
            .filter(|side| (1..=MAX_SIDE).contains(side))
    };
    Some(BitmapGeometry {
        x: u32::try_from(raw.x).ok()?,
        y: u32::try_from(raw.y).ok()?,
        width: side(raw.width)?,
        height: side(raw.height)?,
        stride: usize::try_from(raw.linesize)
            .ok()
            .filter(|_| raw.linesize >= raw.width)?,
        colours: usize::try_from(raw.colours).unwrap_or(0).min(MAX_COLOURS),
    })
}

/// The picture size a bitmap subtitle stream uses, or `None` while a side is not known (0).
pub(crate) fn frame_size(width: c_int, height: c_int) -> Option<(u32, u32)> {
    let side = |value| u32::try_from(value).ok().filter(|&side| side > 0);
    side(width).zip(side(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn millis(millis: i64) -> Option<MediaTime> {
        MediaTime::from_millis(millis)
    }

    #[test]
    fn end_offsets_map() {
        assert_eq!(end_offset(0), None);
        assert_eq!(end_offset(600), millis(600));
        assert_eq!(end_offset(u32::MAX), None);
    }

    #[test]
    fn start_offsets_map() {
        assert_eq!(start_offset(0), MediaTime::ZERO);
        assert_eq!(Some(start_offset(600)), millis(600));
        assert_eq!(Some(start_offset(u32::MAX)), millis(i64::from(u32::MAX)));
    }

    #[test]
    fn rect_kinds_map() {
        assert_eq!(rect_kind(0), None);
        assert_eq!(rect_kind(1), Some(RectKind::Bitmap));
        assert_eq!(rect_kind(2), None);
        assert_eq!(rect_kind(3), Some(RectKind::Ass));
        assert_eq!(rect_kind(4), None);
    }

    #[test]
    fn bitmap_geometry_is_checked() {
        let good = RawBitmap {
            x: 0,
            y: 0,
            width: 64,
            height: 16,
            linesize: 64,
            colours: 4,
        };
        assert_eq!(
            bitmap_geometry(good),
            Some(BitmapGeometry {
                x: 0,
                y: 0,
                width: 64,
                height: 16,
                stride: 64,
                colours: 4,
            })
        );
        let geometry = |change: fn(&mut RawBitmap)| {
            let mut raw = good;
            change(&mut raw);
            bitmap_geometry(raw)
        };
        assert_eq!(geometry(|raw| raw.width = 0), None);
        assert_eq!(geometry(|raw| raw.height = 0), None);
        assert_eq!(geometry(|raw| raw.width = -1), None);
        assert_eq!(geometry(|raw| raw.height = -1), None);
        assert_eq!(geometry(|raw| raw.x = -1), None);
        assert_eq!(geometry(|raw| raw.y = -1), None);
        assert_eq!(geometry(|raw| raw.linesize = 63), None);
        assert_eq!(geometry(|raw| raw.linesize = -64), None);
        assert_eq!(geometry(|raw| raw.width = 16_385), None);
        assert_eq!(geometry(|raw| raw.height = 16_385), None);
        let largest = geometry(|raw| {
            raw.width = 16_384;
            raw.height = 16_384;
            raw.linesize = 16_385;
        })
        .unwrap();
        assert_eq!(
            (largest.width, largest.height, largest.stride),
            (16_384, 16_384, 16_385)
        );
        let placed = geometry(|raw| {
            raw.x = 40;
            raw.y = 180;
        })
        .unwrap();
        assert_eq!((placed.x, placed.y), (40, 180));
        assert_eq!(geometry(|raw| raw.colours = -1).unwrap().colours, 0);
        assert_eq!(geometry(|raw| raw.colours = 256).unwrap().colours, 256);
        assert_eq!(geometry(|raw| raw.colours = 300).unwrap().colours, 256);
    }

    #[test]
    fn frame_sizes_need_both_sides() {
        assert_eq!(frame_size(320, 240), Some((320, 240)));
        assert_eq!(frame_size(0, 240), None);
        assert_eq!(frame_size(320, 0), None);
        assert_eq!(frame_size(-1, 240), None);
        assert_eq!(frame_size(320, -1), None);
    }
}
