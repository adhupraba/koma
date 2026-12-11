//! Decoded frames: one `AVFrame` each, allocated once and refilled by a decoder.

use std::ptr::NonNull;

use ffmpeg_sys_next as sys;
use koma_core::{MediaTime, TimeBase};

use crate::FfmpegError;
use crate::formats::has_flag;
use crate::guard::non_null;
use crate::live;
use crate::time::media_time;

/// One `AVFrame` and the time base of the decoder that last filled it: the part every kind of decoded frame shares.
pub(crate) struct Frame {
    frame: NonNull<sys::AVFrame>,
    /// The decoder's `pkt_timebase`, set when a frame is received: `best_effort_timestamp` is in it.
    time_base: Option<TimeBase>,
}

// SAFETY: a `Frame` owns its `AVFrame`, and nothing else holds the pointer. The picture or sample buffers it refers to
// are reference-counted with atomic counts, and a decoder's buffer pool takes them back under its own lock
// (`AVBufferPool`, `libavutil/buffer.c`, FFmpeg 9.1), so the frame can be read and released on another thread while
// the decoder runs on. `Frame` stays `!Sync` (its raw pointer makes it so, and nothing implements `Sync`): nothing
// needs to share one.
unsafe impl Send for Frame {}

impl Frame {
    /// An empty frame.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when the allocation fails.
    pub(crate) fn new() -> Result<Frame, FfmpegError> {
        // SAFETY: the function takes no arguments and returns a blank frame or null.
        non_null(unsafe { sys::av_frame_alloc() }).map(|frame| {
            live::opened();
            Frame {
                frame,
                time_base: None,
            }
        })
    }

    /// The frame, for `avcodec_receive_frame`.
    pub(crate) fn as_mut_ptr(&mut self) -> *mut sys::AVFrame {
        self.frame.as_ptr()
    }

    /// Records the time base of the decoder filling the frame.
    pub(crate) fn set_time_base(&mut self, time_base: Option<TimeBase>) {
        self.time_base = time_base;
    }

    /// The presentation time FFmpeg estimates (`best_effort_timestamp`), or `None` when it has none.
    pub(crate) fn pts(&self) -> Option<MediaTime> {
        media_time(self.raw().best_effort_timestamp, self.time_base)
    }

    /// The frame's fields.
    pub(crate) fn raw(&self) -> &sys::AVFrame {
        // SAFETY: the frame is live while `self` is; FFmpeg writes it only when a decoder fills it, which takes
        // `&mut self`.
        unsafe { self.frame.as_ref() }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        let mut frame = self.frame.as_ptr();
        // SAFETY: the frame came from `av_frame_alloc` and nothing else holds it; `av_frame_free` releases its buffers,
        // then frees it.
        unsafe { sys::av_frame_free(&raw mut frame) };
        live::closed();
    }
}

/// One decoded picture, filled by [`VideoDecoder::receive_frame`](crate::VideoDecoder::receive_frame). A frame is
/// allocated once and reused: receiving into it releases the picture it held, which returns its buffers to the
/// decoder's pool, so decoding allocates nothing in Koma's code. Its times are in the file's time.
///
/// A `VideoFrame` can move to another thread but cannot be shared between threads.
pub struct VideoFrame {
    frame: Frame,
}

impl VideoFrame {
    /// An empty frame, for [`VideoDecoder::receive_frame`](crate::VideoDecoder::receive_frame) to fill.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when the allocation fails.
    pub fn new() -> Result<VideoFrame, FfmpegError> {
        Frame::new().map(|frame| VideoFrame { frame })
    }

    /// The width in pixels; 0 for an empty frame.
    #[must_use]
    pub fn width(&self) -> u32 {
        u32::try_from(self.frame.raw().width).unwrap_or(0)
    }

    /// The height in pixels; 0 for an empty frame.
    #[must_use]
    pub fn height(&self) -> u32 {
        u32::try_from(self.frame.raw().height).unwrap_or(0)
    }

    /// The presentation time FFmpeg estimates (its best-effort timestamp), or `None` when it has none.
    #[must_use]
    pub fn pts(&self) -> Option<MediaTime> {
        self.frame.pts()
    }

    /// Whether the picture is a keyframe (`AV_FRAME_FLAG_KEY`).
    #[must_use]
    pub fn is_keyframe(&self) -> bool {
        has_flag(self.frame.raw().flags, sys::AV_FRAME_FLAG_KEY)
    }

    /// The frame, for the decoder to fill.
    pub(crate) fn frame_mut(&mut self) -> &mut Frame {
        &mut self.frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_frame_holds_nothing() {
        let frame = VideoFrame::new().unwrap();
        assert_eq!((frame.width(), frame.height()), (0, 0));
        assert_eq!(frame.pts(), None);
        assert!(!frame.is_keyframe());
    }
}
