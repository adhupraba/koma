//! Private owner for `ASS_Library`.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::{self, NonNull};

use super::{
    AssLibrary, FfiError, ass_add_font, ass_library_done, ass_library_init, ass_set_extract_fonts,
    ass_set_message_cb, font_len, non_null,
};
use crate::fonts::BUNDLED_FONTS;
use crate::live;

// Order must stay aligned with `crate::fonts::BUNDLED_FONTS` (checked in `ffi::tests`).
const BUNDLED_FONT_NAMES: [&CStr; 4] = [
    c"InstrumentSans-Medium.ttf",
    c"InstrumentSans-MediumItalic.ttf",
    c"InstrumentSans-Bold.ttf",
    c"InstrumentSans-BoldItalic.ttf",
];

unsafe extern "C" fn discard_message(
    _level: c_int,
    _fmt: *const c_char,
    _args: *mut c_void,
    _data: *mut c_void,
) {
    // Discards libass diagnostic output without reading `_fmt` or `_args`.
}

pub(super) struct Library(NonNull<AssLibrary>);

impl Library {
    pub(super) fn new() -> Result<Self, FfiError> {
        // SAFETY: `ass_library_init` takes no arguments and returns a new owned handle or NULL.
        non_null(unsafe { ass_library_init() }).map(|raw| {
            live::opened();

            // SAFETY: `raw` is a live `ASS_Library`. The callback declares `va_list` as a
            // pointer-sized `*mut c_void` (valid on x86_64 SysV array decay, Windows x64 and
            // Windows arm64 `char*`, Apple arm64 `char*`, and Linux arm64 AAPCS64 where the
            // `va_list` struct is passed by reference as a pointer), never reads `_args` or
            // `_fmt`, never panics and holds no state. V-137 (confirmed 2026-12-31 on
            // `gate / linux-arm64` and `gate / windows-arm64`, run 52979423655): the Linux arm64
            // and Windows arm64 declarations.
            unsafe {
                ass_set_message_cb(raw.as_ptr(), Some(discard_message), ptr::null_mut());
            }

            // [Call] (ADR-0052): disable extraction of ASS `[Fonts]` sections because extracted
            // fonts accumulate on `ASS_Library` across `load_script` calls with no per-track
            // removal API; Matroska font attachments are registered explicitly via `add_font`.
            // SAFETY: `raw` is a live `ASS_Library`.
            unsafe {
                ass_set_extract_fonts(raw.as_ptr(), 0);
            }

            for (font, name) in BUNDLED_FONTS.iter().zip(BUNDLED_FONT_NAMES) {
                // Each bundled Instrument Sans face is ~87 KiB, well below `c_int::MAX`.
                #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
                let len = font.bytes.len() as c_int;
                // SAFETY: `raw` is live; `name` and `font.bytes` are static and valid for `len`
                // bytes. libass copies both buffers inside `ass_add_font`.
                unsafe {
                    ass_add_font(raw.as_ptr(), name.as_ptr(), font.bytes.as_ptr().cast(), len);
                }
            }

            Self(raw)
        })
    }

    pub(super) fn as_ptr(&self) -> *mut AssLibrary {
        self.0.as_ptr()
    }

    pub(super) fn add_font(&mut self, name: &str, data: &[u8]) -> Result<(), FfiError> {
        if name.is_empty() {
            return Err(FfiError::InvalidName);
        }
        let c_name = CString::new(name).map_err(|_| FfiError::InvalidName)?;
        font_len(data.len()).map(|len| {
            // SAFETY: `self.0` is live; `c_name` is NUL-terminated and `data` is readable for
            // `len` bytes (`len <= c_int::MAX`). libass copies both buffers.
            unsafe {
                ass_add_font(
                    self.0.as_ptr(),
                    c_name.as_ptr(),
                    data.as_ptr().cast::<c_char>(),
                    len,
                );
            }
        })
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: `self.0` is uniquely owned by `self`; `Session` declares `renderer` and
        // `track` before `library`, so they are already freed when this runs.
        unsafe {
            ass_library_done(self.0.as_ptr());
        }
        live::closed();
    }
}

#[cfg(test)]
pub(super) fn bundled_font_names() -> [&'static CStr; 4] {
    BUNDLED_FONT_NAMES
}
