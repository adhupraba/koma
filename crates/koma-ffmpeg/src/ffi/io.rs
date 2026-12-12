//! FFmpeg's AVIO context over an [`IoState`]: FFmpeg reads and seeks through Koma's `RandomAccess`, never touching
//! files or the network itself.

use std::ffi::{c_int, c_void};
use std::mem::MaybeUninit;
use std::num::NonZero;
use std::ptr::{self, NonNull};
use std::slice;

use ffmpeg_sys_next as sys;
use koma_core::SourceError;

use crate::FfmpegError;
use crate::guard::{guarded, non_null};
use crate::io::{BUFFER_BYTES, END_OF_STREAM, IoState};
use crate::live;

/// The AVIO buffer's size ([`BUFFER_BYTES`]) as `avio_alloc_context` takes it.
const BUFFER_SIZE: c_int = 65_536;

/// An AVIO context that reads through a boxed [`IoState`]. Dropping it frees the context and its buffer, then the
/// state (with its source and interrupt). Whatever uses the context (a format context) must drop first.
pub(crate) struct Io {
    ctx: NonNull<sys::AVIOContext>,
    state: NonNull<IoState>,
}

impl Io {
    /// A read-only, seekable context over `state` with a zeroed 64 KiB buffer.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when an allocation fails.
    pub(crate) fn new(state: IoState) -> Result<Io, FfmpegError> {
        // The buffer starts zeroed, so a broken read that reports bytes it did not write exposes zeros, which fail to
        // probe at once, instead of earlier heap contents through this buffer. A defence, not a guarantee: probing swaps
        // in FFmpeg's own probe buffer, which is not zeroed (`ffio_rewind_with_probe_data`, `libavformat/aviobuf.c`).
        // SAFETY: `av_mallocz` takes a size and returns zeroed memory or null.
        non_null(unsafe { sys::av_mallocz(BUFFER_BYTES) })
            .map(Buffer::new)
            .and_then(|mut buffer| {
                // SAFETY: `buffer` holds `BUFFER_SIZE` bytes from `av_mallocz`; the callbacks have the signatures
                // FFmpeg declares and never unwind; the opaque pointer is set below, before any call can use it.
                let ctx = unsafe {
                    sys::avio_alloc_context(
                        buffer.0.cast(),
                        BUFFER_SIZE,
                        0,
                        ptr::null_mut(),
                        Some(read),
                        None,
                        Some(seek),
                    )
                };
                non_null(ctx).map(|ctx| {
                    // The context owns the buffer now.
                    buffer.0 = ptr::null_mut();
                    let state = NonNull::from(Box::leak(Box::new(state)));
                    // SAFETY: `ctx` was just allocated and nothing else holds it.
                    unsafe { (*ctx.as_ptr()).opaque = state.as_ptr().cast() };
                    live::opened();
                    Io { ctx, state }
                })
            })
    }

    /// The context, for `avformat_open_input` (as `pb`) and the `avio_*` calls.
    pub(crate) fn as_ptr(&self) -> *mut sys::AVIOContext {
        self.ctx.as_ptr()
    }

    /// The error the source last reported, once.
    pub(crate) fn take_error(&mut self) -> Option<SourceError> {
        // SAFETY: `state` came from `Box::leak` and lives until `drop`; FFmpeg uses it only inside calls on this
        // context, which cannot run while `&mut self` is held on this thread (`Io` is not `Sync`).
        unsafe { self.state.as_mut() }.take_error()
    }

    /// Drops the stored error and clears the context's sticky `error` and `eof_reached`, so reads can resume (for
    /// example after an interrupt was cleared).
    pub(crate) fn clear_error(&mut self) {
        self.take_error();
        // SAFETY: `ctx` is the live context this owner holds; `&mut self` means no FFmpeg call is using it.
        unsafe {
            (*self.ctx.as_ptr()).error = 0;
            (*self.ctx.as_ptr()).eof_reached = 0;
        }
    }
}

impl Drop for Io {
    fn drop(&mut self) {
        let mut ctx = self.ctx.as_ptr();
        // SAFETY: `ctx` is the live context this owner holds and nothing uses it any more; its buffer (possibly
        // replaced by FFmpeg) is freed and nulled first, then the context; `state` came from `Box::leak` and the
        // context that pointed to it is gone.
        unsafe {
            sys::av_freep(ptr::addr_of_mut!((*ctx).buffer).cast());
            sys::avio_context_free(&raw mut ctx);
            drop(Box::from_raw(self.state.as_ptr()));
        }
        live::closed();
    }
}

/// Memory from `av_mallocz`, freed when dropped unless it was handed to an AVIO context.
struct Buffer(*mut c_void);

impl Buffer {
    /// Owns `memory`.
    fn new(memory: NonNull<c_void>) -> Buffer {
        live::opened();
        Buffer(memory.as_ptr())
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: the pointer is `av_mallocz` memory this owner holds, or null once the AVIO context owns it (a no-op).
        unsafe { sys::av_freep(ptr::addr_of_mut!(self.0).cast()) };
        live::closed();
    }
}

/// FFmpeg's read callback: the state reads into its scratch buffer ([`IoState::fill`]) and the bytes read are copied
/// into FFmpeg's memory, so a failed read or the end of the stream leaves that memory untouched. FFmpeg relies on that:
/// after `AVERROR_EOF` or an error it keeps using what its buffer held, for example to seek back without reading again
/// (`libavformat/aviobuf.c`, `fill_buffer`, FFmpeg 9.1).
///
/// The copy and the returned count use one value here, not a count another function reports, because FFmpeg trusts it:
/// for bytes reported but not written it would demux whatever its memory held before. The result is never 0
/// (`AVERROR_EOF` stands for the end), because `avio_read` loops forever on a read callback that returns 0.
unsafe extern "C" fn read(opaque: *mut c_void, buf: *mut u8, buf_size: c_int) -> c_int {
    guarded(sys::AVERROR_EXTERNAL, || {
        // SAFETY: `opaque` is the context's `IoState`, used by nothing else during this call. FFmpeg passes a
        // non-null buffer valid for writes of `buf_size` bytes that it may never have written, so it is seen as
        // `MaybeUninit<u8>`, which any memory is valid for; only initialised bytes are written into it.
        let (state, buf) = unsafe {
            (
                &mut *opaque.cast::<IoState>(),
                slice::from_raw_parts_mut(
                    buf.cast::<MaybeUninit<u8>>(),
                    usize::try_from(buf_size).unwrap_or(0),
                ),
            )
        };
        let code = state.fill(buf.len());
        let count = usize::try_from(code).unwrap_or(0);
        for (to, from) in buf.iter_mut().zip(&state.scratch[..count]) {
            to.write(*from);
        }
        // `fill` gives `AVERROR_EOF` at the end, never 0, so the fallback is never taken.
        NonZero::new(code).unwrap_or(END_OF_STREAM).get()
    })
}

/// FFmpeg's seek callback.
unsafe extern "C" fn seek(opaque: *mut c_void, offset: i64, whence: c_int) -> i64 {
    guarded(i64::from(sys::AVERROR_EXTERNAL), || {
        // SAFETY: `opaque` is the context's `IoState`, used by nothing else during this call.
        let state = unsafe { &mut *opaque.cast::<IoState>() };
        state.seek(offset, whence)
    })
}

#[cfg(test)]
mod tests {
    use koma_core::fakes::MemoryRandomAccess;
    use koma_core::{Interrupt, RandomAccess};

    use super::*;
    use crate::test_media::{Panicking, memory};

    fn io(source: Box<dyn RandomAccess>, interrupt: Interrupt) -> Io {
        Io::new(IoState::new(source, interrupt)).unwrap()
    }

    /// `avio_read` into `buf`.
    fn avio_read(io: &Io, buf: &mut [u8]) -> c_int {
        let size = c_int::try_from(buf.len()).unwrap();
        // SAFETY: `io` is live and `buf` is writable for `size` bytes.
        unsafe { sys::avio_read(io.as_ptr(), buf.as_mut_ptr(), size) }
    }

    /// FFmpeg's read callback on `state` into `out`.
    fn call_read(state: &mut IoState, out: &mut [u8]) -> c_int {
        let size = c_int::try_from(out.len()).unwrap();
        // SAFETY: `state` is a live `IoState` that nothing else uses during the call, and `out` is writable for `size`
        // bytes.
        unsafe { read(ptr::from_mut(state).cast(), out.as_mut_ptr(), size) }
    }

    /// `avio_seek` and `avio_size`.
    fn avio_seek(io: &Io, offset: i64, whence: c_int) -> i64 {
        // SAFETY: `io` is live.
        unsafe { sys::avio_seek(io.as_ptr(), offset, whence) }
    }

    fn avio_size(io: &Io) -> i64 {
        // SAFETY: `io` is live.
        unsafe { sys::avio_size(io.as_ptr()) }
    }

    #[test]
    fn buffered_reads_copy_only_what_was_read() {
        let bytes: Vec<u8> = (0..100_000_u32).map(|i| (i % 251) as u8).collect();
        let (source, interrupt) = memory(&bytes);
        let mut state = IoState::new(source, interrupt);
        let mut out = vec![7_u8; 70_000];
        assert_eq!(call_read(&mut state, &mut out), 65_536);
        assert_eq!(out[..65_536], bytes[..65_536]);
        assert!(out[65_536..].iter().all(|&byte| byte == 7));
        assert_eq!(state.seek(0, sys::SEEK_END), 100_000);
        let mut out = [7_u8; 4];
        assert_eq!(call_read(&mut state, &mut out), sys::AVERROR_EOF);
        assert_eq!(out, [7; 4]);
    }

    #[test]
    fn reads_resume_after_a_source_panics() {
        /// Panics on its first read, then reads like `memory`.
        struct PanicsOnce(MemoryRandomAccess, bool);
        impl RandomAccess for PanicsOnce {
            fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
                if !self.1 {
                    self.1 = true;
                    panic!("PanicsOnce::read_at");
                }
                self.0.read_at(offset, buf)
            }
            fn size(&self) -> Option<u64> {
                self.0.size()
            }
        }
        let source = PanicsOnce(
            MemoryRandomAccess::new(vec![1, 2, 3, 4, 5], Interrupt::new()),
            false,
        );
        let mut state = IoState::new(Box::new(source), Interrupt::new());
        let mut out = [0_u8; 4];
        // The read callback runs the state under `guarded`, which catches the panic.
        assert_eq!(call_read(&mut state, &mut out), sys::AVERROR_EXTERNAL);
        assert_eq!(call_read(&mut state, &mut out), 4);
        assert_eq!(out, [1, 2, 3, 4]);
        // The good read keeps the error, or the demuxer could take the panic for the end of the file.
        assert_eq!(state.take_error(), Some(SourceError::Panicked));
        assert_eq!(state.seek(0, sys::AVSEEK_SIZE), 5);
    }

    #[test]
    fn avio_reads_through_the_source() {
        let bytes: Vec<u8> = (0..100_000_u32).map(|i| (i * 7 % 251) as u8).collect();
        let (source, interrupt) = memory(&bytes);
        let mut io = io(source, interrupt);
        assert_eq!(avio_size(&io), 100_000);
        // Reads smaller than the buffer go through it; FFmpeg loops on its direct path if a read returns 0.
        let mut read = vec![0_u8; 100_000];
        for chunk in read.chunks_mut(10_000) {
            assert_eq!(avio_read(&io, chunk), 10_000);
        }
        assert_eq!(read, bytes);
        assert_eq!(avio_read(&io, &mut [0_u8; 4]), sys::AVERROR_EOF);
        assert_eq!(avio_seek(&io, 99_990, sys::SEEK_SET), 99_990);
        let mut tail = [0_u8; 10];
        assert_eq!(avio_read(&io, &mut tail), 10);
        assert_eq!(tail, bytes[99_990..]);
        assert_eq!(io.take_error(), None);
    }

    #[test]
    fn a_panicking_source_does_not_unwind_into_ffmpeg() {
        let mut io = io(Box::new(Panicking), Interrupt::new());
        assert!(avio_size(&io) < 0);
        assert!(avio_read(&io, &mut [0_u8; 16]) < 0);
        assert_eq!(io.take_error(), Some(SourceError::Panicked));
    }

    #[test]
    fn clearing_the_error_lets_reads_resume() {
        let (source, interrupt) = memory(&[1, 2, 3]);
        let mut io = io(source, interrupt.clone());
        interrupt.trigger();
        assert_eq!(avio_read(&io, &mut [0_u8; 3]), sys::AVERROR_EXIT);
        interrupt.clear();
        assert_eq!(avio_read(&io, &mut [0_u8; 3]), sys::AVERROR_EXIT);
        io.clear_error();
        assert_eq!(io.take_error(), None);
        let mut buf = [0_u8; 3];
        assert_eq!(avio_read(&io, &mut buf), 3);
        assert_eq!(buf, [1, 2, 3]);
        interrupt.trigger();
        assert_eq!(avio_read(&io, &mut buf), sys::AVERROR_EXIT);
        assert_eq!(io.take_error(), Some(SourceError::Interrupted));
    }

    #[test]
    fn the_buffer_starts_zeroed() {
        // SAFETY: `av_malloc` returns memory for `BUFFER_BYTES` bytes or null; it is filled and freed once, leaving a
        // dirty block of the buffer's size for the allocator to hand out again.
        unsafe {
            let dirty = sys::av_malloc(BUFFER_BYTES).cast::<u8>();
            assert!(!dirty.is_null());
            ptr::write_bytes(dirty, 0xAA, BUFFER_BYTES);
            sys::av_free(dirty.cast());
        }
        let (source, interrupt) = memory(&[]);
        let io = io(source, interrupt);
        // SAFETY: `io` is live and nothing has read through it, so its buffer is the one `Io::new` allocated:
        // `BUFFER_BYTES` bytes, all initialised.
        let buffer = unsafe { slice::from_raw_parts((*io.as_ptr()).buffer, BUFFER_BYTES) };
        assert!(buffer.iter().all(|&byte| byte == 0));
    }

    #[test]
    fn io_is_freed() {
        let start = live::count();
        let (source, interrupt) = memory(&[1, 2, 3]);
        let io = io(source, interrupt);
        assert_eq!(live::count(), start + 1);
        drop(io);
        assert_eq!(live::count(), start);
    }
}
