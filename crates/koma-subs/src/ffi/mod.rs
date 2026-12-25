//! Safe owning bridge to libass 0.17.5.
//!
//! Only [`Session`] and its supporting value/view types are re-exported at the crate root.
//! `Library`, `Renderer` and `Track` stay private to this module so no caller can separate their
//! lifetimes or share a libass object across threads. Parallel tests each construct and drop
//! their own [`Session`] (fontconfig initialisation is thread-safe), while a whole [`Session`]
//! may move once to the subtitle thread (`Send`, not `Sync`).

mod library;
mod renderer;
mod track;

use std::ffi::{c_char, c_int, c_void};
use std::ptr::NonNull;

use library::Library;
use renderer::Renderer;
use track::Track;

pub use renderer::{Change, Frame, Image, ImageKind, Images, Margins, RendererConfig};

/// Maximum byte length accepted for an ASS script, codec-private header or event chunk (16 MiB).
pub const MAX_SCRIPT_BYTES: usize = 16 * 1024 * 1024;

/// An error returned by the libass bridge before or during rendering setup.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FfiError {
    /// libass failed to allocate an object or a buffer could not be reserved.
    #[error("libass ran out of memory")]
    OutOfMemory,
    /// The script text was empty or lacked a valid ASS/SSA header.
    #[error("invalid ASS or SSA subtitle script")]
    InvalidScript,
    /// A font attachment name was empty or contained an interior NUL byte.
    #[error("invalid font attachment name")]
    InvalidName,
    /// An input length or renderer dimension exceeded its limit.
    #[error("libass input exceeds limit")]
    TooLarge,
}

/// Colour matrix tag declared by an ASS script's `YCbCr Matrix` header.
///
/// Values mirror libass 0.17.5 `ASS_YCbCrMatrix` in `ass_types.h` (checked 2026-12-20).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssMatrix {
    /// Header absent; classic `VSFilter` defaults to BT.601 limited range.
    Default,
    /// Header present but not recognised.
    Unknown,
    /// Explicit `None`: colours are used as authored without mangling.
    None,
    /// BT.601 limited (TV) range.
    Bt601Tv,
    /// BT.601 full (PC) range.
    Bt601Pc,
    /// BT.709 limited (TV) range.
    Bt709Tv,
    /// BT.709 full (PC) range.
    Bt709Pc,
    /// SMPTE 240M limited (TV) range.
    Smpte240mTv,
    /// SMPTE 240M full (PC) range.
    Smpte240mPc,
    /// FCC limited (TV) range.
    FccTv,
    /// FCC full (PC) range.
    FccPc,
}

impl AssMatrix {
    /// Converts a raw libass `ASS_YCbCrMatrix` integer value, mapping unknown codes to
    /// [`AssMatrix::Unknown`].
    #[must_use]
    pub fn from_raw(raw: i32) -> Self {
        match raw {
            0 => Self::Default,
            2 => Self::None,
            3 => Self::Bt601Tv,
            4 => Self::Bt601Pc,
            5 => Self::Bt709Tv,
            6 => Self::Bt709Pc,
            7 => Self::Smpte240mTv,
            8 => Self::Smpte240mPc,
            9 => Self::FccTv,
            10 => Self::FccPc,
            _ => Self::Unknown,
        }
    }
}

/// Owning libass rendering session for a single subtitle track.
///
/// A `Session` owns its renderer, track and library in drop order (`renderer`, `track`,
/// `library`), so libass always frees child objects before the library handle. No libass call
/// may run on the UI thread; construct or move a `Session` onto the subtitle worker thread.
pub struct Session {
    // Declaration order is the drop order: renderer and track must be freed before library.
    renderer: Renderer,
    track: Track,
    library: Library,
}

// SAFETY: `Session` owns its `ASS_Library`, `ASS_Renderer` and `ASS_Track` exclusively and
// exposes no handle to them. Nothing in libass pins these objects to the creating thread as
// long as every call is serialised (and `Session` is not `Sync`, so only one thread may touch
// it at a time).
unsafe impl Send for Session {}

impl Session {
    /// Creates a new session configured with `config` and an optional initial ASS/SSA script.
    ///
    /// When `initial_script` is `None`, an empty track is created for Matroska-style
    /// [`Session::codec_private`] and [`Session::chunk`] streaming.
    ///
    /// # Errors
    /// Returns [`FfiError::OutOfMemory`] if libass fails to allocate an object,
    /// [`FfiError::TooLarge`] if renderer dimensions or the script exceed their limits, or
    /// [`FfiError::InvalidScript`] if `initial_script` is empty or invalid.
    pub fn new(config: RendererConfig, initial_script: Option<&str>) -> Result<Self, FfiError> {
        Library::new().and_then(|library| {
            let track = match initial_script {
                Some(script) => Track::from_script(&library, script),
                None => Track::new(&library),
            };
            track.and_then(|track| {
                Renderer::new(&library, config).map(|renderer| Self {
                    renderer,
                    track,
                    library,
                })
            })
        })
    }

    /// Adds a font attachment from memory to this session's library.
    ///
    /// # Errors
    /// Returns [`FfiError::InvalidName`] if `name` is empty or contains a NUL byte, or
    /// [`FfiError::TooLarge`] if `data` exceeds `c_int::MAX` bytes.
    pub fn add_font(&mut self, name: &str, data: &[u8]) -> Result<(), FfiError> {
        self.library.add_font(name, data)
    }

    /// Replaces the current track by parsing an ASS/SSA script from memory.
    ///
    /// # Errors
    /// Returns [`FfiError::TooLarge`] if `script` exceeds [`MAX_SCRIPT_BYTES`], or
    /// [`FfiError::InvalidScript`] if `script` is empty or lacks a valid ASS/SSA header.
    pub fn load_script(&mut self, script: &str) -> Result<(), FfiError> {
        Track::from_script(&self.library, script).map(|track| {
            self.track = track;
        })
    }

    /// Feeds Matroska `CodecPrivate` ASS header bytes into the current track.
    ///
    /// # Errors
    /// Returns [`FfiError::TooLarge`] if `data` exceeds [`MAX_SCRIPT_BYTES`].
    pub fn codec_private(&mut self, data: &[u8]) -> Result<(), FfiError> {
        self.track.process_codec_private(data)
    }

    /// Feeds one Matroska ASS event chunk into the current track.
    ///
    /// # Errors
    /// Returns [`FfiError::TooLarge`] if `data` exceeds [`MAX_SCRIPT_BYTES`].
    pub fn chunk(&mut self, data: &[u8], start_ms: i64, duration_ms: i64) -> Result<(), FfiError> {
        self.track.process_chunk(data, start_ms, duration_ms)
    }

    /// Flushes all buffered events from the current track.
    pub fn flush_events(&mut self) {
        self.track.flush_events();
    }

    /// Replaces the current track with an empty one, as [`Session::new`] without a script makes it:
    /// no header, no events and no `ReadOrder` seen, with the `ReadOrder` check on. Fonts added with
    /// [`Session::add_font`] are kept.
    ///
    /// # Errors
    /// Returns [`FfiError::OutOfMemory`] if libass fails to allocate the track.
    pub fn reset_track(&mut self) -> Result<(), FfiError> {
        Track::new(&self.library).map(|track| {
            self.track = track;
        })
    }

    /// Updates the renderer's frame size, storage size and margins.
    ///
    /// # Errors
    /// Returns [`FfiError::TooLarge`] if any frame or storage dimension exceeds `i32::MAX`.
    pub fn configure(&mut self, config: RendererConfig) -> Result<(), FfiError> {
        self.renderer.configure(config)
    }

    /// Renders the track at `time_ms` milliseconds and returns the borrowed frame images.
    #[must_use]
    pub fn render(&mut self, time_ms: i64) -> Frame<'_> {
        self.renderer.render(&self.track, time_ms)
    }
}

// --- Opaque and repr(C) ABI types mirroring libass 0.17.5 ass.h / ass_types.h ---

#[repr(C)]
pub(super) struct AssLibrary {
    _private: [u8; 0],
}

#[repr(C)]
pub(super) struct AssRenderer {
    _private: [u8; 0],
}

#[repr(C)]
pub(super) struct AssStyle {
    _private: [u8; 0],
}

#[repr(C)]
pub(super) struct AssRenderPriv {
    _private: [u8; 0],
}

#[repr(C)]
pub(super) struct AssImage {
    pub(super) w: c_int,
    pub(super) h: c_int,
    pub(super) stride: c_int,
    pub(super) bitmap: *mut u8,
    pub(super) color: u32,
    pub(super) dst_x: c_int,
    pub(super) dst_y: c_int,
    pub(super) next: *mut AssImage,
    pub(super) type_: c_int,
}

/// Full `ASS_Event` layout from libass 0.17.5 `ass_types.h` (12 fields; 80 bytes on 64-bit
/// LP64/LLP64 targets with `text` at offset 64). Defined completely so `track.events[i]` has the
/// correct stride.
#[repr(C)]
pub(super) struct AssEvent {
    pub(super) start: i64,
    pub(super) duration: i64,
    pub(super) read_order: c_int,
    pub(super) layer: c_int,
    pub(super) style: c_int,
    pub(super) name: *mut c_char,
    pub(super) margin_l: c_int,
    pub(super) margin_r: c_int,
    pub(super) margin_v: c_int,
    pub(super) effect: *mut c_char,
    pub(super) text: *mut c_char,
    pub(super) render_priv: *mut AssRenderPriv,
}

/// Prefix of `ASS_Track` from libass 0.17.5 `ass_types.h` through `YCbCrMatrix`.
///
/// Always reached only through a pointer and never indexed or copied by value, so trailing
/// fields may be omitted safely.
#[repr(C)]
pub(super) struct AssTrack {
    pub(super) n_styles: c_int,
    pub(super) max_styles: c_int,
    pub(super) n_events: c_int,
    pub(super) max_events: c_int,
    pub(super) styles: *mut AssStyle,
    pub(super) events: *mut AssEvent,
    pub(super) style_format: *mut c_char,
    pub(super) event_format: *mut c_char,
    pub(super) track_type: c_int,
    pub(super) play_res_x: c_int,
    pub(super) play_res_y: c_int,
    pub(super) timer: f64,
    pub(super) wrap_style: c_int,
    pub(super) scaled_border_and_shadow: c_int,
    pub(super) kerning: c_int,
    pub(super) language: *mut c_char,
    pub(super) ycbcr_matrix: c_int,
}

pub(super) const ASS_FONTPROVIDER_AUTODETECT: c_int = 1;
pub(super) const ASS_HINTING_NONE: c_int = 0;
pub(super) const ASS_OVERRIDE_DEFAULT: c_int = 0;

pub(super) type MessageCallback =
    unsafe extern "C" fn(level: c_int, fmt: *const c_char, args: *mut c_void, data: *mut c_void);

unsafe extern "C" {
    fn ass_library_version() -> c_int;
    pub(super) fn ass_library_init() -> *mut AssLibrary;
    pub(super) fn ass_library_done(priv_: *mut AssLibrary);
    pub(super) fn ass_set_message_cb(
        priv_: *mut AssLibrary,
        msg_cb: Option<MessageCallback>,
        data: *mut c_void,
    );
    pub(super) fn ass_set_extract_fonts(priv_: *mut AssLibrary, extract: c_int);
    pub(super) fn ass_add_font(
        library: *mut AssLibrary,
        name: *const c_char,
        data: *const c_char,
        data_size: c_int,
    );
    pub(super) fn ass_renderer_init(library: *mut AssLibrary) -> *mut AssRenderer;
    pub(super) fn ass_renderer_done(priv_: *mut AssRenderer);
    pub(super) fn ass_set_frame_size(priv_: *mut AssRenderer, w: c_int, h: c_int);
    pub(super) fn ass_set_storage_size(priv_: *mut AssRenderer, w: c_int, h: c_int);
    pub(super) fn ass_set_margins(priv_: *mut AssRenderer, t: c_int, b: c_int, l: c_int, r: c_int);
    pub(super) fn ass_set_use_margins(priv_: *mut AssRenderer, use_: c_int);
    pub(super) fn ass_set_fonts(
        priv_: *mut AssRenderer,
        default_font: *const c_char,
        default_family: *const c_char,
        dfp: c_int,
        config: *const c_char,
        update: c_int,
    );
    pub(super) fn ass_set_hinting(priv_: *mut AssRenderer, ht: c_int);
    pub(super) fn ass_set_selective_style_override_enabled(priv_: *mut AssRenderer, bits: c_int);
    pub(super) fn ass_render_frame(
        priv_: *mut AssRenderer,
        track: *mut AssTrack,
        now: i64,
        detect_change: *mut c_int,
    ) -> *mut AssImage;
    pub(super) fn ass_new_track(library: *mut AssLibrary) -> *mut AssTrack;
    pub(super) fn ass_read_memory(
        library: *mut AssLibrary,
        buf: *mut c_char,
        bufsize: usize,
        codepage: *const c_char,
    ) -> *mut AssTrack;
    pub(super) fn ass_process_codec_private(track: *mut AssTrack, data: *const c_char, size: c_int);
    pub(super) fn ass_process_chunk(
        track: *mut AssTrack,
        data: *const c_char,
        size: c_int,
        timecode: i64,
        duration: i64,
    );
    pub(super) fn ass_flush_events(track: *mut AssTrack);
    pub(super) fn ass_set_check_readorder(track: *mut AssTrack, check_readorder: c_int);
    pub(super) fn ass_free_track(track: *mut AssTrack);
}

/// Returns the version integer reported by the loaded libass library (`LIBASS_VERSION`).
#[must_use]
pub fn library_version() -> i32 {
    // SAFETY: `ass_library_version` takes no arguments, has no preconditions and returns the
    // compile-time version integer of the loaded libass library.
    unsafe { ass_library_version() }
}

// --- Pure boundary helpers ---

pub(super) fn present<T>(ptr: *mut T, error: FfiError) -> Result<NonNull<T>, FfiError> {
    NonNull::new(ptr).ok_or(error)
}

pub(super) fn non_null<T>(ptr: *mut T) -> Result<NonNull<T>, FfiError> {
    present(ptr, FfiError::OutOfMemory)
}

pub(super) fn script_len(len: usize) -> Result<usize, FfiError> {
    if len > MAX_SCRIPT_BYTES {
        Err(FfiError::TooLarge)
    } else {
        Ok(len)
    }
}

pub(super) fn chunk_len(len: usize) -> Result<c_int, FfiError> {
    let bounded = script_len(len)?;
    // script_len caps at 16 MiB, well below c_int::MAX.
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    Ok(bounded as c_int)
}

pub(super) fn font_len(len: usize) -> Result<c_int, FfiError> {
    c_int::try_from(len).map_err(|_| FfiError::TooLarge)
}

pub(super) fn dimension(value: u32) -> Result<c_int, FfiError> {
    c_int::try_from(value).map_err(|_| FfiError::TooLarge)
}

pub(super) fn change_from_raw(raw: c_int) -> Change {
    match raw {
        0 => Change::None,
        1 => Change::Position,
        _ => Change::Content,
    }
}

pub(super) fn map_image_kind(raw: c_int) -> Option<ImageKind> {
    match raw {
        0 => Some(ImageKind::Character),
        1 => Some(ImageKind::Outline),
        2 => Some(ImageKind::Shadow),
        _ => None,
    }
}

/// Decodes libass's packed `0xRRGGBBTT` colour (where `TT` is transparency) into `[R, G, B]`
/// and straight opacity (`255 - TT`).
pub(super) fn decode_colour(color: u32) -> ([u8; 3], u8) {
    let [red, green, blue, transparency] = color.to_be_bytes();
    ([red, green, blue], 255 - transparency)
}

/// Computes the guaranteed allocated byte length `stride * (h - 1) + w` of an `ASS_Image`
/// bitmap, returning `None` for non-positive dimensions, short stride or `c_int` overflow.
pub(super) fn checked_bitmap_len(w: c_int, h: c_int, stride: c_int) -> Option<usize> {
    if w <= 0 || h <= 0 || stride < w {
        return None;
    }
    // Compute in `c_int` so overflow branches are reachable on 64-bit targets and valid bitmaps
    // stay under 2 GiB (fitting `usize` on both 32-bit and 64-bit targets).
    let total = stride.checked_mul(h - 1)?.checked_add(w)?;
    #[allow(clippy::cast_sign_loss)] // w > 0, h > 0 and stride >= w imply total >= 1.
    Some(total as usize)
}

#[cfg(test)]
mod tests {
    use std::ptr;
    use std::thread;

    use super::*;
    use crate::ass_writer;
    use crate::cue::{Align, Colour, Cue, Percent, Placement, Span, SpanStyle, VerticalAnchor};
    use crate::live;
    use crate::style;
    use koma_core::{MediaTime, SubtitleSize, TextStyle};
    use proptest::prelude::*;
    use proptest::test_runner::{Config, TestRunner};

    const SMALL_CONFIG: RendererConfig = RendererConfig {
        width: 384,
        height: 288,
        storage_width: 384,
        storage_height: 288,
        margins: Margins {
            top: 0,
            bottom: 0,
            left: 0,
            right: 0,
        },
    };

    const HD_CONFIG: RendererConfig = RendererConfig {
        width: 1920,
        height: 1080,
        storage_width: 1920,
        storage_height: 1080,
        margins: Margins {
            top: 0,
            bottom: 0,
            left: 0,
            right: 0,
        },
    };

    fn small_ass(family: &str, primary_colour: &str, text: &str) -> String {
        format!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 384\nPlayResY: 288\n\n\
             [V4+ Styles]\n\
             Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
             Style: Default,{family},48,{primary_colour},{primary_colour},&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1\n\n\
             [Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{text}\n"
        )
    }

    fn matrix_script(header_line: &str) -> String {
        format!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 384\nPlayResY: 288\n{header_line}\n\
             [V4+ Styles]\n\
             Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
             Style: Default,Instrument Sans,32,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1\n\n\
             [Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Hi\n"
        )
    }

    fn has_nonzero_alpha(image: &Image<'_>) -> bool {
        (0..image.height() as usize)
            .filter_map(|row| image.row(row))
            .any(|bytes| bytes.iter().any(|&alpha| alpha != 0))
    }

    fn char_bbox(images: &[Image<'_>]) -> (i32, i32, i32, i32) {
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;
        for image in images
            .iter()
            .filter(|img| img.kind() == ImageKind::Character)
        {
            for row in 0..image.height() as usize {
                let bytes = image.row(row).unwrap();
                for (col, &alpha) in bytes.iter().enumerate() {
                    if alpha != 0 {
                        let px = image.x() + i32::try_from(col).unwrap();
                        let py = image.y() + i32::try_from(row).unwrap();
                        min_x = min_x.min(px);
                        min_y = min_y.min(py);
                        max_x = max_x.max(px + 1);
                        max_y = max_y.max(py + 1);
                    }
                }
            }
        }
        assert!(
            min_x < max_x && min_y < max_y,
            "no visible character pixels"
        );
        (min_x, min_y, max_x, max_y)
    }

    fn render_char_bbox(session: &mut Session, time_ms: i64) -> (i32, i32, i32, i32) {
        let frame = session.render(time_ms);
        let images: Vec<Image<'_>> = frame.images().collect();
        char_bbox(&images)
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn ass_event_layout_matches_libass_abi() {
        assert_eq!(std::mem::size_of::<AssEvent>(), 80);
        assert_eq!(std::mem::offset_of!(AssEvent, text), 64);
    }

    #[test]
    fn every_ffi_error_has_a_message() {
        for error in [
            FfiError::OutOfMemory,
            FfiError::InvalidScript,
            FfiError::InvalidName,
            FfiError::TooLarge,
        ] {
            let message = error.to_string();
            assert!(!message.is_empty());
        }
    }

    #[test]
    fn null_pointers_become_errors() {
        assert_eq!(non_null(ptr::null_mut::<u8>()), Err(FfiError::OutOfMemory));
        assert_eq!(
            present(ptr::null_mut::<u8>(), FfiError::InvalidScript),
            Err(FfiError::InvalidScript)
        );
        let mut value = 7_u8;
        let pointer = ptr::from_mut(&mut value);
        assert_eq!(non_null(pointer).map(NonNull::as_ptr), Ok(pointer));
    }

    #[test]
    fn owners_drop_back_to_zero() {
        let start = live::count();
        {
            let library = Library::new().unwrap();
            let track = Track::new(&library).unwrap();
            let renderer = Renderer::new(&library, SMALL_CONFIG).unwrap();
            assert_eq!(live::count(), start + 3);
            drop(renderer);
            drop(track);
            drop(library);
        }
        assert_eq!(live::count(), start);
        {
            let session = Session::new(SMALL_CONFIG, None).unwrap();
            assert_eq!(live::count(), start + 3);
            drop(session);
        }
        assert_eq!(live::count(), start);
    }

    #[test]
    fn script_without_ass_header_is_invalid() {
        let library = Library::new().unwrap();
        assert_eq!(
            Track::from_script(&library, "not subtitles").err(),
            Some(FfiError::InvalidScript)
        );
    }

    #[test]
    fn empty_script_is_invalid() {
        let library = Library::new().unwrap();
        for empty in ["", "   ", "\n\t\r\n"] {
            assert_eq!(
                Track::from_script(&library, empty).err(),
                Some(FfiError::InvalidScript)
            );
        }
    }

    #[test]
    fn oversize_inputs_are_refused_before_libass() {
        assert_eq!(script_len(MAX_SCRIPT_BYTES), Ok(MAX_SCRIPT_BYTES));
        assert_eq!(script_len(MAX_SCRIPT_BYTES + 1), Err(FfiError::TooLarge));
        assert_eq!(chunk_len(MAX_SCRIPT_BYTES), Ok(16 * 1024 * 1024));
        assert_eq!(chunk_len(MAX_SCRIPT_BYTES + 1), Err(FfiError::TooLarge));
        assert_eq!(
            font_len(usize::try_from(c_int::MAX).unwrap()),
            Ok(c_int::MAX)
        );
        assert_eq!(
            font_len(usize::try_from(c_int::MAX).unwrap() + 1),
            Err(FfiError::TooLarge)
        );
        assert_eq!(dimension(u32::try_from(i32::MAX).unwrap()), Ok(i32::MAX));
        assert_eq!(
            dimension(u32::try_from(i32::MAX).unwrap() + 1),
            Err(FfiError::TooLarge)
        );
    }

    #[test]
    fn font_attachment_name_must_be_valid() {
        let mut session = Session::new(SMALL_CONFIG, None).unwrap();
        assert_eq!(session.add_font("", b"abc"), Err(FfiError::InvalidName));
        assert_eq!(
            session.add_font("bad\0name", b"abc"),
            Err(FfiError::InvalidName)
        );
    }

    #[test]
    fn oversize_renderer_dimensions_are_refused() {
        for bad in [
            RendererConfig {
                width: u32::MAX,
                ..SMALL_CONFIG
            },
            RendererConfig {
                height: u32::MAX,
                ..SMALL_CONFIG
            },
            RendererConfig {
                storage_width: u32::MAX,
                ..SMALL_CONFIG
            },
            RendererConfig {
                storage_height: u32::MAX,
                ..SMALL_CONFIG
            },
        ] {
            assert_eq!(Session::new(bad, None).err(), Some(FfiError::TooLarge));
        }
        let mut session = Session::new(SMALL_CONFIG, None).unwrap();
        let bad_storage = RendererConfig {
            storage_height: u32::MAX,
            ..SMALL_CONFIG
        };
        assert_eq!(session.configure(bad_storage), Err(FfiError::TooLarge));
    }

    #[test]
    fn rendering_a_cue_returns_an_image_at_the_expected_place_and_colour() {
        let script = small_ass("Instrument Sans", "&H00FFFFFF", "Hello");
        let mut session = Session::new(SMALL_CONFIG, Some(&script)).unwrap();
        let frame = session.render(0);
        let images: Vec<Image<'_>> = frame.images().collect();
        assert!(!images.is_empty());
        let mut found_white_char = false;
        for image in &images {
            assert!(image.x() >= 0 && image.x() < 384);
            assert!(image.y() >= 0 && image.y() < 288);
            assert_eq!(image.kind(), ImageKind::Character);
            assert_eq!(image.colour(), [255, 255, 255]);
            assert_eq!(image.opacity(), 255);
            found_white_char |= has_nonzero_alpha(image);
        }
        assert!(found_white_char);
    }

    #[test]
    fn nothing_outside_the_cue_time() {
        let script = small_ass("Instrument Sans", "&H00FFFFFF", "Hello");
        let mut session = Session::new(SMALL_CONFIG, Some(&script)).unwrap();
        let frame = session.render(2_000);
        assert_eq!(frame.images().count(), 0);
    }

    #[test]
    fn image_colour_decodes_rgba_with_inverted_alpha() {
        assert_eq!(decode_colour(0xFF00_0040), ([255, 0, 0], 191));
        let script = small_ass("Instrument Sans", "&H400000FF", "Red");
        let mut session = Session::new(SMALL_CONFIG, Some(&script)).unwrap();
        let frame = session.render(0);
        let chars: Vec<Image<'_>> = frame
            .images()
            .filter(|image| image.kind() == ImageKind::Character)
            .collect();
        assert!(!chars.is_empty());
        for image in chars {
            assert_eq!(image.colour(), [255, 0, 0]);
            assert_eq!(image.opacity(), 191);
        }
    }

    #[test]
    fn change_flags_map_0_1_2_and_unknown() {
        assert_eq!(change_from_raw(0), Change::None);
        assert_eq!(change_from_raw(1), Change::Position);
        assert_eq!(change_from_raw(2), Change::Content);
        assert_eq!(change_from_raw(99), Change::Content);
    }

    #[test]
    fn change_flag_reports_content_then_no_change() {
        let script = small_ass("Instrument Sans", "&H00FFFFFF", "Change");
        let mut session = Session::new(SMALL_CONFIG, Some(&script)).unwrap();
        let first = session.render(500);
        assert!(first.images().count() > 0);
        assert_ne!(first.change(), Change::None);

        let same = session.render(500);
        assert_eq!(same.change(), Change::None);

        let after = session.render(2_000);
        assert_eq!(after.images().count(), 0);
        assert_ne!(after.change(), Change::None);
    }

    #[test]
    fn configure_changes_the_frame_size() {
        let script = small_ass("Instrument Sans", "&H00FFFFFF", "Scale");
        let library = Library::new().unwrap();
        let track = Track::from_script(&library, &script).unwrap();
        let mut renderer = Renderer::new(&library, SMALL_CONFIG).unwrap();
        let small_box = {
            let frame = renderer.render(&track, 500);
            let images: Vec<Image<'_>> = frame.images().collect();
            char_bbox(&images)
        };
        let large_config = RendererConfig {
            width: 768,
            height: 576,
            storage_width: 768,
            storage_height: 576,
            margins: Margins::default(),
        };
        renderer.configure(large_config).unwrap();
        let large_box = {
            let frame = renderer.render(&track, 500);
            let images: Vec<Image<'_>> = frame.images().collect();
            char_bbox(&images)
        };
        assert!(large_box.3 > small_box.3);
        assert!(large_box.2 > small_box.2);
    }

    #[test]
    fn session_configure_is_used() {
        let script = small_ass("Instrument Sans", "&H00FFFFFF", "Resize");
        let mut session = Session::new(SMALL_CONFIG, Some(&script)).unwrap();
        let small_box = render_char_bbox(&mut session, 500);
        session
            .configure(RendererConfig {
                width: 768,
                height: 576,
                storage_width: 768,
                storage_height: 576,
                margins: Margins::default(),
            })
            .unwrap();
        let large_box = render_char_bbox(&mut session, 500);
        assert!(large_box.3 > small_box.3);
        assert!(large_box.2 > small_box.2);
    }

    fn raster_signature(session: &mut Session) -> Vec<(i32, i32, u32, u32, Vec<u8>)> {
        let frame = session.render(500);
        frame
            .images()
            .filter(|image| image.kind() == ImageKind::Character)
            .map(|image| {
                let mut pixels = Vec::new();
                for row in 0..image.height() as usize {
                    pixels.extend_from_slice(image.row(row).unwrap());
                }
                (image.x(), image.y(), image.width(), image.height(), pixels)
            })
            .collect()
    }

    #[test]
    fn font_attachment_is_used() {
        let font = include_bytes!("../../tests/fonts/KomaTest.ttf");
        let script = small_ass("Koma Test", "&H00FFFFFF", "A");
        let mut without = Session::new(SMALL_CONFIG, Some(&script)).unwrap();
        let sig_without = raster_signature(&mut without);

        let library = Library::new().unwrap();
        let mut lib = library;
        lib.add_font("KomaTest.ttf", font).unwrap();
        let track = Track::from_script(&lib, &script).unwrap();
        let mut renderer = Renderer::new(&lib, SMALL_CONFIG).unwrap();
        let frame = renderer.render(&track, 500);
        let sig_with: Vec<(i32, i32, u32, u32, Vec<u8>)> = frame
            .images()
            .filter(|image| image.kind() == ImageKind::Character)
            .map(|image| {
                let mut pixels = Vec::new();
                for row in 0..image.height() as usize {
                    pixels.extend_from_slice(image.row(row).unwrap());
                }
                (image.x(), image.y(), image.width(), image.height(), pixels)
            })
            .collect();
        assert_ne!(sig_without, sig_with);
        assert!(
            sig_with
                .iter()
                .any(|(_, _, _, _, bytes)| bytes.contains(&255))
        );
    }

    #[test]
    fn session_add_font_is_used() {
        let font = include_bytes!("../../tests/fonts/KomaTest.ttf");
        let script = small_ass("Koma Test", "&H00FFFFFF", "A");
        let mut without = Session::new(SMALL_CONFIG, Some(&script)).unwrap();
        let sig_without = raster_signature(&mut without);

        let mut with_font = Session::new(SMALL_CONFIG, Some(&script)).unwrap();
        with_font.add_font("KomaTest.ttf", font).unwrap();
        let sig_with = raster_signature(&mut with_font);
        assert_ne!(sig_without, sig_with);
        assert!(
            sig_with
                .iter()
                .any(|(_, _, _, _, bytes)| bytes.contains(&255))
        );
    }

    #[test]
    fn bundled_default_face_renders() {
        for (font, name) in crate::fonts::BUNDLED_FONTS
            .iter()
            .zip(library::bundled_font_names())
        {
            assert_eq!(name.to_str().unwrap(), font.name);
        }
        let script = small_ass("Instrument Sans", "&H00FFFFFF", "Bundled");
        let mut session = Session::new(SMALL_CONFIG, Some(&script)).unwrap();
        let frame = session.render(500);
        assert!(frame.images().count() > 0);
    }

    #[test]
    fn track_matrix_maps_libass_header() {
        let library = Library::new().unwrap();
        for (header, expected) in [
            ("YCbCr Matrix: None\n", AssMatrix::None),
            ("YCbCr Matrix: TV.709\n", AssMatrix::Bt709Tv),
            ("YCbCr Matrix: PC.601\n", AssMatrix::Bt601Pc),
            ("", AssMatrix::Default),
            ("YCbCr Matrix: Bogus\n", AssMatrix::Unknown),
            ("YCbCr Matrix: TV.FCC\n", AssMatrix::FccTv),
        ] {
            let track = Track::from_script(&library, &matrix_script(header)).unwrap();
            assert_eq!(track.matrix(), expected, "header {header:?}");
        }
        assert_eq!(AssMatrix::from_raw(0), AssMatrix::Default);
        assert_eq!(AssMatrix::from_raw(1), AssMatrix::Unknown);
        assert_eq!(AssMatrix::from_raw(2), AssMatrix::None);
        assert_eq!(AssMatrix::from_raw(3), AssMatrix::Bt601Tv);
        assert_eq!(AssMatrix::from_raw(4), AssMatrix::Bt601Pc);
        assert_eq!(AssMatrix::from_raw(5), AssMatrix::Bt709Tv);
        assert_eq!(AssMatrix::from_raw(6), AssMatrix::Bt709Pc);
        assert_eq!(AssMatrix::from_raw(7), AssMatrix::Smpte240mTv);
        assert_eq!(AssMatrix::from_raw(8), AssMatrix::Smpte240mPc);
        assert_eq!(AssMatrix::from_raw(9), AssMatrix::FccTv);
        assert_eq!(AssMatrix::from_raw(10), AssMatrix::FccPc);
        assert_eq!(AssMatrix::from_raw(99), AssMatrix::Unknown);
    }

    #[test]
    fn frame_matrix_is_the_track_matrix() {
        let script = matrix_script("YCbCr Matrix: TV.709\n");
        let mut session = Session::new(SMALL_CONFIG, Some(&script)).unwrap();
        let frame = session.render(500);
        assert_eq!(frame.matrix(), AssMatrix::Bt709Tv);
    }

    #[test]
    fn embedded_ass_codec_private_and_chunk_render_a_cue() {
        let header = b"[Script Info]\nScriptType: v4.00+\nPlayResX: 384\nPlayResY: 288\n\n\
            [V4+ Styles]\n\
            Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
            Style: Default,Instrument Sans,48,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1\n\n\
            [Events]\n\
            Format: ReadOrder, Layer, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
        let mut session = Session::new(SMALL_CONFIG, None).unwrap();
        session.codec_private(header).unwrap();
        session
            .chunk(b"0,0,Default,,0,0,0,,Streamed", 100, 900)
            .unwrap();
        assert_eq!(session.render(50).images().count(), 0);
        assert!(session.render(500).images().count() > 0);
        assert_eq!(session.render(1_500).images().count(), 0);
    }

    /// `script` from `ass_writer`, refused before libass renders it when its font size is absurd: libass would
    /// allocate gigabytes for it.
    fn sized(script: String) -> String {
        let style = script.split("Style: Default,").nth(1).unwrap();
        let size: f64 = style.split(',').nth(1).unwrap().parse().unwrap();
        assert!(size <= 100.0, "font size {size}");
        script
    }

    fn streaming_session() -> (Session, String) {
        let header = sized(ass_writer::stream_header(TextStyle::default(), (384, 288)));
        let mut session = Session::new(SMALL_CONFIG, None).unwrap();
        session.codec_private(header.as_bytes()).unwrap();
        (session, header)
    }

    #[test]
    fn a_stream_header_takes_matroska_chunks() {
        let (mut session, _) = streaming_session();
        session
            .chunk(b"0,0,Default,,0,0,0,,Streamed", 100, 900)
            .unwrap();
        assert_eq!(session.track.event(0), (100, 900, "Streamed".to_owned()));
        assert!(session.render(500).images().count() > 0);
    }

    #[test]
    fn a_reset_track_forgets_events_and_read_order() {
        let chunk = b"0,0,Default,,0,0,0,,Once";
        let (mut session, header) = streaming_session();
        session.chunk(chunk, 0, 1_000).unwrap();
        assert!(session.render(500).images().count() > 0);

        session.reset_track().unwrap();
        assert_eq!(session.track.event_count(), 0);
        assert_eq!(session.render(500).images().count(), 0);

        session.codec_private(header.as_bytes()).unwrap();
        session.chunk(chunk, 0, 1_000).unwrap();
        session.chunk(chunk, 0, 1_000).unwrap();
        assert_eq!(session.track.event_count(), 1);
        assert!(session.render(500).images().count() > 0);
    }

    #[test]
    fn a_reset_track_keeps_added_fonts() {
        let font = include_bytes!("../../tests/fonts/KomaTest.ttf");
        let signature = |session: &mut Session, header: &str| {
            session.codec_private(header.as_bytes()).unwrap();
            session
                .chunk(b"0,0,Default,,0,0,0,,{\\fnKoma Test}A", 0, 1_000)
                .unwrap();
            raster_signature(session)
        };
        let (mut without, header) = streaming_session();
        let sig_without = signature(&mut without, &header);

        let (mut with_font, header) = streaming_session();
        with_font.add_font("KomaTest.ttf", font).unwrap();
        with_font.reset_track().unwrap();
        assert_ne!(signature(&mut with_font, &header), sig_without);
    }

    #[test]
    fn flush_events_removes_cues() {
        let script = small_ass("Instrument Sans", "&H00FFFFFF", "Flush");
        let mut session = Session::new(SMALL_CONFIG, Some(&script)).unwrap();
        assert!(session.render(500).images().count() > 0);
        session.flush_events();
        assert_eq!(session.render(500).images().count(), 0);
    }

    #[test]
    fn session_load_script_replaces_the_track() {
        let first = small_ass("Instrument Sans", "&H00FFFFFF", "First");
        let second = "[Script Info]\nScriptType: v4.00+\nPlayResX: 384\nPlayResY: 288\n\n\
             [V4+ Styles]\n\
             Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
             Style: Default,Instrument Sans,48,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1\n\n\
             [Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,Second\n";
        let mut session = Session::new(SMALL_CONFIG, Some(&first)).unwrap();
        assert!(session.render(500).images().count() > 0);
        session.load_script(second).unwrap();
        assert_eq!(session.render(500).images().count(), 0);
        assert!(session.render(2_500).images().count() > 0);
    }

    #[test]
    fn image_kind_maps_known_types_and_skips_unknown() {
        assert_eq!(map_image_kind(0), Some(ImageKind::Character));
        assert_eq!(map_image_kind(1), Some(ImageKind::Outline));
        assert_eq!(map_image_kind(2), Some(ImageKind::Shadow));
        assert_eq!(map_image_kind(3), None);
        assert_eq!(map_image_kind(-1), None);

        let mut bitmap = [1_u8; 4];
        let mut raw = AssImage {
            w: 2,
            h: 2,
            stride: 2,
            bitmap: bitmap.as_mut_ptr(),
            color: 0xFFFF_FF00,
            dst_x: 0,
            dst_y: 0,
            next: ptr::null_mut(),
            type_: 9,
        };
        let iter = Images::from_raw(ptr::addr_of_mut!(raw));
        assert_eq!(iter.count(), 0);
    }

    #[test]
    fn image_rows_exclude_stride_padding() {
        // Exact 12-byte slice for 4x2 stride 8: row 0 = [0..4], padding = [4..8], row 1 = [8..12].
        let bytes: [u8; 12] = [1, 2, 3, 4, 0xFF, 0xFF, 0xFF, 0xFF, 5, 6, 7, 8];
        let image = Image::from_test_slice(
            10,
            20,
            4,
            2,
            8,
            [255, 255, 255],
            255,
            ImageKind::Character,
            &bytes,
        );
        assert_eq!(image.x(), 10);
        assert_eq!(image.y(), 20);
        assert_eq!(image.width(), 4);
        assert_eq!(image.height(), 2);
        assert_eq!(image.colour(), [255, 255, 255]);
        assert_eq!(image.opacity(), 255);
        assert_eq!(image.kind(), ImageKind::Character);
        assert_eq!(image.row(0), Some(&[1, 2, 3, 4][..]));
        assert_eq!(image.row(1), Some(&[5, 6, 7, 8][..]));
        assert_eq!(image.row(2), None);
    }

    #[test]
    fn zero_sized_or_short_stride_images_are_skipped() {
        assert_eq!(checked_bitmap_len(0, 2, 4), None);
        assert_eq!(checked_bitmap_len(-1, 2, 4), None);
        assert_eq!(checked_bitmap_len(4, 0, 4), None);
        assert_eq!(checked_bitmap_len(4, -1, 4), None);
        assert_eq!(checked_bitmap_len(4, 2, 3), None);
        assert_eq!(checked_bitmap_len(4, 2, 4), Some(8));
        assert_eq!(checked_bitmap_len(4, 2, 8), Some(12));

        let mut dummy = [0_u8; 8];
        let cases = [(0, 2, 4), (4, 0, 4), (4, 2, 3)];
        for (w, h, stride) in cases {
            let mut raw = AssImage {
                w,
                h,
                stride,
                bitmap: dummy.as_mut_ptr(),
                color: 0xFFFF_FF00,
                dst_x: 0,
                dst_y: 0,
                next: ptr::null_mut(),
                type_: 0,
            };
            assert_eq!(Images::from_raw(ptr::addr_of_mut!(raw)).count(), 0);
        }
    }

    #[test]
    fn invalid_image_geometry_is_skipped() {
        assert_eq!(checked_bitmap_len(1, 100_000, 100_000), None);
        assert_eq!(checked_bitmap_len(1, 2, i32::MAX), None);

        let mut dummy = [0_u8; 4];
        let mut mul_overflow = AssImage {
            w: 1,
            h: 100_000,
            stride: 100_000,
            bitmap: dummy.as_mut_ptr(),
            color: 0xFFFF_FF00,
            dst_x: 0,
            dst_y: 0,
            next: ptr::null_mut(),
            type_: 0,
        };
        assert_eq!(Images::from_raw(ptr::addr_of_mut!(mul_overflow)).count(), 0);

        let mut null_bitmap = AssImage {
            w: 2,
            h: 2,
            stride: 2,
            bitmap: ptr::null_mut(),
            color: 0xFFFF_FF00,
            dst_x: 0,
            dst_y: 0,
            next: ptr::null_mut(),
            type_: 0,
        };
        assert_eq!(Images::from_raw(ptr::addr_of_mut!(null_bitmap)).count(), 0);
    }

    #[test]
    fn session_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<Session>();

        let start = live::count();
        let script = small_ass("Instrument Sans", "&H00FFFFFF", "Moved");
        let session = Session::new(SMALL_CONFIG, Some(&script)).unwrap();
        let (returned, count) = thread::spawn(move || {
            let mut moved = session;
            let count = moved.render(500).images().count();
            (moved, count)
        })
        .join()
        .unwrap();
        assert!(count > 0);
        drop(returned);
        assert_eq!(live::count(), start);
    }

    #[test]
    fn tests_use_their_own_owners_on_parallel_threads() {
        let script = small_ass("Instrument Sans", "&H00FFFFFF", "Parallel");
        let s1 = script.clone();
        let t1 = thread::spawn(move || {
            let mut session = Session::new(SMALL_CONFIG, Some(&s1)).unwrap();
            session.render(500).images().count()
        });
        let t2 = thread::spawn(move || {
            let mut session = Session::new(SMALL_CONFIG, Some(&script)).unwrap();
            session.render(500).images().count()
        });
        assert!(t1.join().unwrap() > 0);
        assert!(t2.join().unwrap() > 0);
    }

    fn percent(hundredths: u16) -> Percent {
        Percent::from_hundredths(hundredths).unwrap()
    }

    fn simple_cue(start_ns: i64, end_ns: i64, text: &str, position: Option<Placement>) -> Cue {
        Cue {
            start: MediaTime::from_nanos(start_ns),
            end: MediaTime::from_nanos(end_ns),
            text: vec![Span::Text {
                text: text.to_owned(),
                style: SpanStyle::default(),
            }],
            position,
        }
    }

    fn assert_v95_and_v101(session: &mut Session) {
        // V-95 (a): U+2060 renders invisibly with Instrument Sans (width equal within +-1 px).
        let escaped_cue = simple_cue(0, 1_000_000_000, "a\\b", None);
        let mut u2060_script = sized(ass_writer::write(&[escaped_cue], TextStyle::default()));
        u2060_script.push_str("Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,a\\b\n");
        session.load_script(&u2060_script).unwrap();
        let (ex0, _, ex1, _) = render_char_bbox(session, 500);
        let (rx0, _, rx1, _) = render_char_bbox(session, 2_500);
        assert!(((ex1 - ex0) - (rx1 - rx0)).abs() <= 1);

        // V-95 (b): placement tags land near requested coordinates.
        let top_cue = simple_cue(
            0,
            1_000_000_000,
            "Top",
            Some(Placement {
                line: Some(percent(2500)),
                anchor: VerticalAnchor::Top,
                position: None,
                align: Align::Center,
            }),
        );
        session
            .load_script(&sized(ass_writer::write(&[top_cue], TextStyle::default())))
            .unwrap();
        let (tx0, ty0, tx1, _) = render_char_bbox(session, 500);
        assert!(
            (ty0 - 270).abs() <= 12,
            "top edge {ty0} not within 12 px of 270"
        );
        let centre = i32::midpoint(tx0, tx1);
        assert!(
            (centre - 960).abs() <= 2,
            "centre {centre} not within 2 px of 960"
        );

        let bottom_cue = simple_cue(
            0,
            1_000_000_000,
            "Bottom",
            Some(Placement {
                line: Some(percent(8000)),
                anchor: VerticalAnchor::Bottom,
                position: Some(percent(2000)),
                align: Align::Start,
            }),
        );
        session
            .load_script(&sized(ass_writer::write(
                &[bottom_cue],
                TextStyle::default(),
            )))
            .unwrap();
        let (bx0, _, _, by1) = render_char_bbox(session, 500);
        assert!(
            (by1 - 864).abs() <= 12,
            "bottom edge {by1} not within 12 px of 864"
        );
        assert!(
            (bx0 - 384).abs() <= 4,
            "left edge {bx0} not within 4 px of 384"
        );

        // V-101: measure 'H' cap height with TextStyle Large (Fontsize 56) at 1920x1080.
        let large_style = TextStyle {
            size: SubtitleSize::Large,
            ..TextStyle::default()
        };
        let h_cue = simple_cue(0, 1_000_000_000, "H", None);
        session
            .load_script(&sized(ass_writer::write(&[h_cue], large_style)))
            .unwrap();
        let (_, hy0, _, hy1) = render_char_bbox(session, 500);
        let measured_cap_h = f64::from(hy1 - hy0);
        let font = include_bytes!("../../../../assets/fonts/InstrumentSans-Medium.ttf");
        let num_tables = usize::from(u16::from_be_bytes([font[4], font[5]]));
        let os2_off = (0..num_tables)
            .map(|i| 12 + i * 16)
            .find(|&off| &font[off..off + 4] == b"OS/2")
            .map(|off| {
                usize::try_from(u32::from_be_bytes([
                    font[off + 8],
                    font[off + 9],
                    font[off + 10],
                    font[off + 11],
                ]))
                .unwrap()
            })
            .unwrap();
        let s_cap_height = f64::from(i16::from_be_bytes([font[os2_off + 88], font[os2_off + 89]]));
        let fontsize = f64::from(style::size_points(large_style));
        let ratio = (f64::from(style::WIN_ASCENT) + f64::from(style::WIN_DESCENT))
            / f64::from(style::UNITS_PER_EM);
        let em_px = fontsize / ratio;
        let expected_cap_h = s_cap_height / f64::from(style::UNITS_PER_EM) * em_px;
        assert!(
            (measured_cap_h - expected_cap_h).abs() <= 1.0,
            "cap height {measured_cap_h} differs from expected {expected_cap_h:.3} by > 1 px"
        );
    }

    #[test]
    fn ass_writer_round_trip_renders_the_expected_events() {
        let cues = vec![
            Cue {
                start: MediaTime::from_nanos(500_000_000),
                end: MediaTime::from_nanos(1_500_000_000),
                text: vec![
                    Span::Text {
                        text: "Hello ".to_owned(),
                        style: SpanStyle {
                            italic: true,
                            colour: Some(Colour {
                                red: 255,
                                green: 226,
                                blue: 122,
                            }),
                            ..SpanStyle::default()
                        },
                    },
                    Span::Text {
                        text: "world".to_owned(),
                        style: SpanStyle::default(),
                    },
                ],
                position: Some(Placement {
                    line: Some(percent(2500)),
                    anchor: VerticalAnchor::Top,
                    position: None,
                    align: Align::Center,
                }),
            },
            simple_cue(2_000_000_000, 3_000_000_000, "  {a}\\b", None),
        ];
        let script = sized(ass_writer::write(&cues, TextStyle::default()));
        let mut session = Session::new(HD_CONFIG, Some(&script)).unwrap();
        assert_eq!(session.track.event_count(), 2);
        assert_eq!(
            session.track.event(0),
            (
                500,
                1_000,
                "{\\an8\\pos(960,270)}{\\i1\\c&H7AE2FF&}Hello {\\i0\\c&HFFFFFF&}world".to_owned()
            )
        );
        assert_eq!(
            session.track.event(1),
            (2_000, 1_000, "\\h\\h\\{a\\}\\\u{2060}b".to_owned())
        );
        assert_eq!(session.render(100).images().count(), 0);
        assert!(session.render(700).images().count() > 0);
        assert_eq!(session.render(1_700).images().count(), 0);
        assert!(session.render(2_500).images().count() > 0);

        assert_v95_and_v101(&mut session);
    }

    fn round_ms(nanos: i64) -> i64 {
        let positive = nanos.max(0);
        let whole = positive / 10_000_000;
        let rem = positive % 10_000_000;
        let cs = if rem >= 5_000_000 { whole + 1 } else { whole };
        cs * 10
    }

    #[test]
    fn ass_writer_events_round_trip_through_libass() {
        let session = std::cell::RefCell::new(Session::new(HD_CONFIG, None).unwrap());
        let text_strategy = prop::collection::vec(
            prop_oneof![
                Just('a'),
                Just('b'),
                Just(' '),
                Just('\\'),
                Just('{'),
                Just('}'),
                Just('\n'),
                Just('\t'),
            ],
            0..=16,
        )
        .prop_map(|chars| chars.into_iter().collect::<String>());
        let cues_strategy = prop::collection::vec(
            (
                0_i64..=36_000_000_000_000_i64,
                0_i64..=36_000_000_000_000_i64,
                text_strategy,
            ),
            0..=8,
        );
        let mut runner = TestRunner::new(Config::with_cases(64));
        runner
            .run(&cues_strategy, |entries| {
                let cues: Vec<Cue> = entries
                    .iter()
                    .map(|(start, end, text)| simple_cue(*start, *end, text, None))
                    .collect();
                let script = ass_writer::write(&cues, TextStyle::default());
                let expected_texts: Vec<&str> = script
                    .lines()
                    .filter_map(|line| line.strip_prefix("Dialogue: "))
                    .map(|rest| rest.splitn(10, ',').nth(9).unwrap())
                    .collect();
                prop_assert_eq!(expected_texts.len(), cues.len());

                let mut session = session.borrow_mut();
                session.load_script(&script).unwrap();
                prop_assert_eq!(session.track.event_count(), cues.len());
                for (index, ((start_ns, end_ns, _), expected_text)) in
                    entries.iter().zip(expected_texts.iter()).enumerate()
                {
                    let start_ms = round_ms(*start_ns);
                    let mut end_ms = round_ms(*end_ns);
                    if end_ms <= start_ms {
                        end_ms = start_ms + 10;
                    }
                    let duration_ms = end_ms - start_ms;
                    // libass 0.17.5 `ass.c:503-507` (`process_event_tail`) strips trailing `' '`,
                    // `'\t'` and `'\r'` from Dialogue `Text` for VSFilter compatibility.
                    let trimmed = expected_text.trim_end_matches(' ');
                    prop_assert_eq!(
                        session.track.event(index),
                        (start_ms, duration_ms, trimmed.to_owned())
                    );
                }
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn library_version_reports_pinned_libass_version() {
        assert_eq!(library_version(), 0x0170_5000);
    }
}
