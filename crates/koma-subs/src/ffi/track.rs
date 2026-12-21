//! Private owner for `ASS_Track`.

use std::ffi::c_char;
use std::ptr::{self, NonNull};

use super::library::Library;
use super::{
    AssMatrix, AssTrack, FfiError, ass_flush_events, ass_free_track, ass_new_track,
    ass_process_chunk, ass_process_codec_private, ass_read_memory, ass_set_check_readorder,
    chunk_len, non_null, present, script_len,
};
use crate::live;

pub(super) struct Track(NonNull<AssTrack>);

impl Track {
    pub(super) fn new(library: &Library) -> Result<Self, FfiError> {
        // SAFETY: `library.as_ptr()` is a live `ASS_Library`.
        non_null(unsafe { ass_new_track(library.as_ptr()) }).map(|raw| {
            live::opened();
            // SAFETY: `raw` is a live `ASS_Track`.
            unsafe {
                ass_set_check_readorder(raw.as_ptr(), 1);
            }
            Self(raw)
        })
    }

    pub(super) fn from_script(library: &Library, script: &str) -> Result<Self, FfiError> {
        script_len(script.len()).and_then(|len| {
            if script.trim().is_empty() {
                return Err(FfiError::InvalidScript);
            }
            // SAFETY: `library.as_ptr()` is a live `ASS_Library`. libass 0.17.5 `ass.c` copies
            // `bufsize` bytes from `buf` without mutating it and NUL-terminates its own copy,
            // returning NULL when the script has no valid ASS/SSA header.
            present(
                unsafe {
                    ass_read_memory(
                        library.as_ptr(),
                        script.as_ptr().cast::<c_char>().cast_mut(),
                        len,
                        ptr::null(),
                    )
                },
                FfiError::InvalidScript,
            )
            .map(|raw| {
                live::opened();
                // SAFETY: `raw` is a live `ASS_Track`.
                unsafe {
                    ass_set_check_readorder(raw.as_ptr(), 1);
                }
                Self(raw)
            })
        })
    }

    pub(super) fn as_ptr(&self) -> *mut AssTrack {
        self.0.as_ptr()
    }

    pub(super) fn process_codec_private(&mut self, data: &[u8]) -> Result<(), FfiError> {
        chunk_len(data.len()).map(|len| {
            // SAFETY: `self.0` is live and `data` is readable for `len` bytes.
            unsafe {
                ass_process_codec_private(self.0.as_ptr(), data.as_ptr().cast::<c_char>(), len);
            }
        })
    }

    pub(super) fn process_chunk(
        &mut self,
        data: &[u8],
        start_ms: i64,
        duration_ms: i64,
    ) -> Result<(), FfiError> {
        chunk_len(data.len()).map(|len| {
            // SAFETY: `self.0` is live and `data` is readable for `len` bytes.
            unsafe {
                ass_process_chunk(
                    self.0.as_ptr(),
                    data.as_ptr().cast::<c_char>(),
                    len,
                    start_ms,
                    duration_ms,
                );
            }
        })
    }

    pub(super) fn flush_events(&mut self) {
        // SAFETY: `self.0` is live.
        unsafe {
            ass_flush_events(self.0.as_ptr());
        }
    }

    pub(super) fn matrix(&self) -> AssMatrix {
        // SAFETY: `self.0` points to a live `ASS_Track` whose prefix through `ycbcr_matrix`
        // matches libass 0.17.5 `ass_types.h`.
        let raw = unsafe { (*self.0.as_ptr()).ycbcr_matrix };
        AssMatrix::from_raw(raw)
    }

    #[cfg(test)]
    pub(super) fn event_count(&self) -> usize {
        // SAFETY: `self.0` points to a live `ASS_Track`.
        let count = unsafe { (*self.0.as_ptr()).n_events };
        usize::try_from(count).unwrap_or(0)
    }

    #[cfg(test)]
    pub(super) fn event(&self, index: usize) -> (i64, i64, String) {
        assert!(index < self.event_count());
        // SAFETY: `self.0` points to a live `ASS_Track`, `index < n_events`, and `events` holds
        // `n_events` full 80-byte `ASS_Event` structs with non-null `text`.
        unsafe {
            let event = &*(*self.0.as_ptr()).events.add(index);
            assert!(!event.text.is_null());
            let text = std::ffi::CStr::from_ptr(event.text)
                .to_string_lossy()
                .into_owned();
            (event.start, event.duration, text)
        }
    }
}

impl Drop for Track {
    fn drop(&mut self) {
        // SAFETY: `self.0` is uniquely owned by `self` and dropped before its `Library`.
        unsafe {
            ass_free_track(self.0.as_ptr());
        }
        live::closed();
    }
}
