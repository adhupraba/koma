# koma-ffmpeg

Koma's only FFmpeg binding: a thin safe wrapper over `ffmpeg-sys-next` ([ADR-0004](../../docs/adr/0004-own-playback-engine-on-ffmpeg.md), [ADR-0033](../../docs/adr/0033-ffmpeg-raw-bindings.md)).

## Purpose
Step 3a links the FFmpeg that `cargo xtask ffmpeg build` installs ([ADR-0038](../../docs/adr/0038-ffmpeg-build-adds-libswresample.md), superseding ADR-0032)
and checks at run time that the loaded libraries are the ones Koma was built for. Step 3b adds `init` (FFmpeg's log silenced, error mapping), demuxing (opening, packets, active streams and keyframe
seeking) and decoding.
`unsafe` is confined to the `ffi` module ([ADR-0019](../../docs/adr/0019-workspace-and-crate-boundaries.md)).

## Public API
- `Versions { avutil, avcodec, avformat }` — major versions.
- `compiled_versions()` and `runtime_versions()` — the headers' majors and the loaded libraries' majors.
- `check_versions(compiled, runtime)` — pure comparison; `Err(FfmpegError::VersionMismatch { library, compiled, runtime })` names the first library that differs.
- `check_runtime()` — the run-time versions when they match the compiled ones.
- `init()` — `check_runtime()`, then sets FFmpeg's log level to quiet and installs Koma's log callback; returns the
  versions. Idempotent.
- `Demuxer` (`Send`, not `Sync`): `Demuxer::open(source: Box<dyn RandomAccess>, interrupt: Interrupt)` opens a file
  through Koma's byte source and reads its stream information within FFmpeg's default probe limits (5,000,000 bytes,
  FFmpeg's own analysis duration); `info()` returns the `MediaInfo` read then. Call `init()` first: only its log
  callback notices more than 256 streams. Errors: `Interrupted` when the interrupt was triggered while opening, even
  if FFmpeg stopped probing early and reported success; `Source` when a read failed, even if FFmpeg read on as if the
  file ended there; `TooManyStreams`, `TooManyChapters`, `InvalidData` for bytes
  FFmpeg does not understand, `OutOfMemory` and `Ffmpeg { code }`.
- `Demuxer::read_packet(&mut self, packet: &mut Packet) -> Result<bool, FfmpegError>` reads the next packet of an active
  stream into a caller-owned packet: `Ok(true)`, or `Ok(false)` at the end of the file (again on every later call). It
  checks the interrupt first (`Interrupted`: FFmpeg would first return packets it has buffered), reports a failed read
  as `Source` (or `Interrupted`) even when FFmpeg reports the end of the file, and never returns a packet of an
  inactive stream or of a stream FFmpeg adds after opening (a new MPEG-TS PID), so a packet's stream index is always
  one of `info().streams`. It reads on over a stretch in which FFmpeg finds no MPEG-TS packet. After an error, clear the interrupt if it was
  triggered and seek to read on.
- `Demuxer::attachments()`: the files attached to the container, such as fonts, in stream order, each an
  `Attachment { name, mime, data }`: `name` (the `filename` tag) and `mime` (`mimetype`) are cut at 1 KiB and empty when
  absent; `data` borrows the demuxer's copy. A picture FFmpeg reads as a video stream (`attached_pic`) is not one.
- `Demuxer::codec_private(stream) -> &[u8]`: the stream's codec header (extradata), such as an ASS script's
  `[Script Info]` and styles; empty when there is none or no such stream.
- `Demuxer::times_can_jump()`: whether the format lets its times jump in the middle of a file (`AVFMT_TS_DISCONT`), as MPEG-TS does. In other formats a
  large step is a real gap.
- `Demuxer::set_active_streams(&[usize])`: FFmpeg discards every stream not listed (`AVDISCARD_ALL`); indices without a
  stream are ignored. Every stream is active after opening; seek after activating one.
- `Demuxer::seek(target: MediaTime) -> Result<(), FfmpegError>` moves to the last keyframe at or before `target` (file
  time, as `MediaInfo::start_time` and the packets), or to the first keyframe when `target` is before it, and clears a
  failed read and the end of the file, so reading resumes (after an interrupt, once it is cleared). MPEG-TS is the
  exception: there it lands on the last packet decoded at or before the target, keyframe or not (see Invariants).
  Errors: `Source` or `Interrupted` when a read made while seeking failed and FFmpeg could not seek; FFmpeg's error
  otherwise. Accurate seeking (decoding and dropping frames up to the target) is `koma-player`'s.
- `Packet` (`Send + Sync`): `Packet::new()` allocates one `AVPacket` (`OutOfMemory` if that fails), which every
  read reuses; `Packet::from_data(&[u8])` gives a packet holding a copy of the bytes, without times (`Ffmpeg` with
  `AVERROR(EINVAL)` for more bytes than FFmpeg takes, `OutOfMemory`); `stream_index()`, `pts()`, `dts()` and `duration()` (`Option<MediaTime>`, `None` when the file gives
  none; `duration` also when it is not positive), `is_keyframe()`, `data()` and `size()` (data and side data, for memory limits). `shift(by)` moves both
  times, for a caller that takes such a jump out; a time that is missing stays so. `clear()` releases the data early, so a packet
  kept for later takes no memory beyond itself. `buffer_size()` is what the buffer behind the data takes, which can be far
  more than the data (an MPEG-TS packet of unstated length, the frames of a laced Matroska block); `own_data()` copies the data
  into a buffer of its own and keeps everything else, for a packet that is stored.
- `HardwareDevice` (`Clone`, `Send + Sync`): shared, reference-counted FFmpeg `AVHWDeviceContext` wrapper (`av_buffer_ref` /
  `av_buffer_unref`). `HardwareDevice::vulkan(&VulkanDevice)` wraps `koma-render`'s shared Vulkan device in
  `AV_HWDEVICE_TYPE_VULKAN` on Linux (storing the extension arrays and Vulkan 1.1/1.2/1.3/video feature `pNext` chain in
  `ctx->user_opaque` and freeing them in `ctx->free`) and returns `UnsupportedCodec` on other hosts;
  `#[cfg(target_os = "linux")] HardwareDevice::vaapi(&Path)` opens `AV_HWDEVICE_TYPE_VAAPI` on a DRM render node.
- `VideoDecoder` (`Send`, not `Sync`): `VideoDecoder::open(demuxer: &Demuxer, stream: usize, threads: Option<NonZeroU32>)`
  opens a software decoder for a video stream (`None`: FFmpeg picks the thread count from the processors; AV1 decodes
  through `libdav1d`; no hardware device). `VideoDecoder::open_with_hardware(demuxer, stream, threads, hardware:
  Option<&HardwareDevice>, extra_hw_frames: u32)` enables hardware acceleration for supported codecs and 8-/10-bit 4:2:0
  streams (selecting FFmpeg's native `"av1"` decoder for hardware AV1) and transparently falls back to software (replaying
  packet 1) if hardware initialisation fails before frame 1 is emitted. `is_hardware()` reports whether hardware decoding is
  active; `set_skip_non_ref(bool)` toggles `AVCodecContext.skip_frame` between `AVDISCARD_NONREF` and `AVDISCARD_DEFAULT`
  to speed up accurate seeks across long GOPs. It copies the stream's codec parameters and time base, so it does not borrow
  the demuxer. Errors: `Ffmpeg { code: AVERROR(EINVAL) }` for an index without a stream or a stream that is not video,
  `UnsupportedCodec` when the build has no decoder, else FFmpeg's error. `decoder_name()` ("h264", "hevc",
  "libdav1d", "av1"); `send_packet(&Packet) -> Result<SendOutcome, _>` (`Accepted`, or `Full`: not taken, receive frames first
  and send it again; an empty packet ends the stream); `send_end_of_stream()`; `receive_frame(&mut VideoFrame) ->
  Result<ReceiveOutcome, _>` (`Frame`, `NeedsInput`, `EndOfStream`; an error, such as `InvalidData`, leaves decoding
  able to go on); `flush()` after each seek, and to decode again after the end of the stream.
- `VideoFrame` (`Send`, not `Sync`): `VideoFrame::new()` allocates one `AVFrame` (`OutOfMemory` if that fails), which every
  `receive_frame` reuses; `width()`, `height()` (0 when empty), `pts()` (FFmpeg's best-effort timestamp in the file's
  time, `None` when it has none), `duration()` (`None` when unknown), `is_keyframe()`, `pixel_format()` (`Other` for a
  format Koma does not upload, such as cover art's RGB24, and for an empty frame), `raw_pixel_format()` (FFmpeg's
  `AVPixelFormat` value, for diagnostics), `colour()` (a `ColourDescription`, chroma siting included), `hdr()` (an
  `HdrMetadata`: the mastering display and content light level the decoder attached to the picture; a part that is
  missing or out of range is `None`, for the reasons listed under Invariants), `hw_surface() -> Option<HwSurface<'_>>`
  (borrowing a zero-copy Vulkan Video or Linux VA-API `DRM_PRIME` surface for hardware pictures, `None` for software) and
  `plane(index) -> Option<Plane>`.
  `Plane { data: &[u8], stride: usize }` borrows the frame: `data` is `PixelFormat::plane_rows` rows, the last one without padding (10- and
  12-bit samples are little-endian `u16`). `plane` gives `None` for an `Other` picture, a plane the format or the frame
  lacks, a negative stride, and a plane that would end past the frame's buffer (see Invariants).
- `AudioDecoder` (`Send`, not `Sync`): `AudioDecoder::open(demuxer: &Demuxer, stream: usize)` opens a software decoder
  for an audio stream on one thread (FFmpeg's default `thread_count`); errors as `VideoDecoder::open`, with
  `AVERROR(EINVAL)` for a stream that is not audio. `decoder_name()` ("aac", "ac3", "flac", "opus",
  "dsd_lsbf_planar"), `send_packet`, `send_end_of_stream`, `receive_frame(&mut AudioFrame)` and `flush` work as
  `VideoDecoder`'s. DSD decodes to 32-bit float PCM inside libavcodec (ADR-0038).
- `AudioFrame` (`Send`, not `Sync`): `AudioFrame::new()` allocates one `AVFrame` (`OutOfMemory` if that fails), which every
  `receive_frame` reuses; `sample_format() -> Option<SampleFormat>` (`None` when empty or not PCM), `sample_rate()`,
  `channel_count()` and `sample_count()` (per channel; all 0 when empty), `channel_position(index) -> ChannelPosition`
  (from a native mask or a custom layout's ids; `Unknown` for other orders, unknown ids and indices past the last
  channel), `pts()` and `plane(index) -> Option<&[u8]>`: a planar format's channel `index`, or a packed format's plane 0
  with the channels alternating, in native byte order; `None` when empty, for a plane the frame lacks and for one that
  would end past the frame's buffers. `copy_to_f32_interleaved(&mut [f32]) -> usize` writes min(sample count,
  `out.len()` / channels) whole sample frames as interleaved floats (integers scaled to -1.0..1.0) and returns the
  floats written; 0 when empty, without channels or when a plane is missing (every plane is checked before anything is
  written, so `out` is then left alone).
- `SubtitleDecoder` (`Send`, not `Sync`): `SubtitleDecoder::open(demuxer: &Demuxer, stream: usize)` opens a decoder
  for a text or bitmap subtitle stream; errors as `VideoDecoder::open`, with `AVERROR(EINVAL)` for a stream that is not
  a subtitle stream. `subtitle_header()` is the ASS script header of a text stream's lines (empty for bitmaps),
  `frame_size()` the picture a bitmap stream places its rectangles in (`None` until the stream gives it),
  `decode(&Packet) -> Result<Option<Subtitle>, _>` takes one packet (`None`: part of a PGS display set or an empty
  `mov_text` sample, and also most damaged PGS segments or a split, damaged or fully transparent VobSub packet; after
  an error the next packet decodes) and `flush() -> Result<(), _>` follows each seek. A bitmap stream's decoder is
  opened again there, because FFmpeg 9.1's PGS and DVB decoders define no flush and would keep their objects
  (`pgssubdec.c`, `dvbsubdec.c`, checked 2026-12-22); on an error the old decoder stays. It still holds the pre-seek
  state, so do not feed it packets from after the seek: flush again or open a new decoder.
- `Subtitle` owns one `AVSubtitle` (freed on drop): `pts()` (file time, `None` when the packets had none),
  `start_offset()`, `end_offset()` (`None` when it stays until the next one) and `rects()`, an iterator of
  `SubtitleRect::Ass(&[u8])` (an event line) and `SubtitleRect::Bitmap(BitmapRect { x, y, width, height, stride,
  indices, palette })` (palette indices and straight-alpha `a << 24 | r << 16 | g << 8 | b` colours; an index can be
  past the palette's end). A subtitle without rectangles clears the one before.
- `SampleFormat { kind: SampleKind, planar: bool }` and `SampleKind` (`U8`, `S16`, `S32`, `S64`, `F32`, `F64`;
  `bytes()` gives a sample's size).
- `MediaInfo { start_time, duration, chapters, streams }` with `ChapterInfo`, `StreamInfo`, `StreamKind` (non-exhaustive: `Video(VideoInfo)`,
  `Audio(AudioInfo)`, `Subtitle`, `Attachment`, `Other`), `Disposition` (five flags), `VideoInfo`, `AudioInfo` and `Rational`: what a
  file says about itself. Every time is a `MediaTime`; a missing or invalid value is `None`, except that an invalid
  channel count is 0 and an unknown pixel format is `Other` (see Internals). `Demuxer::info` returns one.
- `FfmpegProbe`: zero-sized adapter implementing `koma_core::MediaProbe` over `Demuxer::open` and `MediaInfo`. It skips
  cover-art video streams (`attached_pic`), falls back from container duration to the primary video stream's duration,
  maps `ColourTransfer::{Pq, Hlg}` to `HdrKind::{Hdr10, Hlg}` (else `Sdr`), leaves `details_json` unset, and maps errors
  safely without paths or titles (ADR-0028).
- `FfmpegError` (non-exhaustive; `Clone`, `Copy`, `PartialEq`, `Eq`): `VersionMismatch`, `Source(SourceError)` (the
  byte source's own error), `Interrupted`, `InvalidData`, `UnsupportedCodec`, `TooManyStreams` (over 256, ADR-0026),
  `TooManyChapters` (over 1,000), `OutOfMemory`, and `Ffmpeg { code }` for any other code, whose message adds
  FFmpeg's `av_strerror` text.
- Feature `fuzz` (for the fuzz targets in [`fuzz/`](../../fuzz/README.md) only, not Koma's API): the module
  `koma_ffmpeg::fuzz` re-exports `map_probe`, `ProbeData`, `ChapterData`, `StreamData` and `RawColour` (see Internals).
  Those items are `pub` inside private modules, so without the feature nothing outside the crate reaches them.

## Internals
- `build.rs` links `FFMPEG_DIR/lib` into Cargo's target directory and adds it as a library folder, because Cargo passes folders there before all
  others. Without it, a program that also uses `alsa-sys`, which adds the system's library folder, linked the system's `libavutil` where FFmpeg's
  development files are installed, and `check_runtime` refused to start (Ubuntu, Cargo 1.95.0, 2026-12-12).
- `error::{from_code, failure, check}` map FFmpeg return codes: `AVERROR_EXIT` → `Interrupted`, `AVERROR_INVALIDDATA`
  → `InvalidData`, `AVERROR_DECODER_NOT_FOUND` → `UnsupportedCodec`, `AVERROR(ENOMEM)` → `OutOfMemory`, else
  `Ffmpeg { code }`. `failure` prefers the error the byte source stored (a stored `Interrupted` → `Interrupted`, any
  other → `Source`), because demuxers can turn a source failure into end of file or invalid data. `open_result`
  decides what opening gives: `TooManyStreams` whenever the stream limit was hit, whatever FFmpeg returned; else
  `failure` when the code is negative or the source stored an error, even after success, because
  `avformat_find_stream_info` treats a failed read, and an interrupt once some stream has codec parameters, as the
  end of the file and returns success (`libavformat/demux.c`, lines 2742 to 2746, 2833 to 2841 and 3131 to 3158,
  FFmpeg 9.1, checked 2026-12-11); else `Ok`.
- `guard::guarded(fallback, body)` runs `body` under `catch_unwind` and returns `fallback` on a panic;
  `guard::present` and `guard::non_null` turn a null pointer into an error (`non_null`: `OutOfMemory`).
- `log::is_stream_limit(level, fmt)` (pure) and `ffi::log`: a thread-local flag, `watch_stream_limit()` clears it,
  `stream_limit_hit()` reads it, set by the log callback when `avformat_new_stream` logs "Number of streams exceeds
  max_streams parameter" at error level (`libavformat/options.c`, FFmpeg 9.1), or when the Matroska demuxer logs
  "Number of tracks exceeds max_streams": it checks the limit itself while reading the track entries, drops the
  rest and opens the file with 256 streams (`libavformat/matroskadec.c`, lines 1342 to 1347, FFmpeg 9.1, checked
  2026-12-11). These messages are the only reliable sign of the limit: FFmpeg frees the context when
  `avformat_open_input` fails, and demuxers turn the refused stream into `AVERROR(ENOMEM)`, which damaged files also
  cause, or drop it silently.
- `io::IoState` (pure): the state behind the AVIO callbacks: a reader (a `Box<dyn RandomAccess>`, its `Interrupt`,
  the read position and the error the source last reported) and a scratch buffer, kept in separate fields so a read
  borrows both and a source that panics mid-read leaves the buffer in place. `read` returns the count, `AVERROR_EOF` for `Ok(0)`,
  `AVERROR_EXIT` when the interrupt is triggered or the source returns `Interrupted`, else `AVERROR(EIO)` (both
  errors stored for `take_error`); `seek` answers `AVSEEK_SIZE` with the size (`AVERROR(ENOSYS)` if unknown, position
  kept) and otherwise moves to `io::new_position` or returns `AVERROR(EINVAL)`. `fill`, which the read callback
  calls, has the source read into a zeroed 64 KiB scratch buffer the state owns (allocated once); the callback copies
  the bytes read from there. `read` itself is kept for the tests. `new_position` ignores
  `AVSEEK_FORCE`, handles `SEEK_SET`, `SEEK_CUR` and `SEEK_END`, and refuses targets below 0 or above `i64::MAX`.
- `ffi::io::Io`: owns an `AVIOContext` (64 KiB buffer from `av_mallocz`, read-only, seekable) whose `read` and `seek`
  callbacks are shims around `IoState` under `guard::guarded` (fallback `AVERROR_EXTERNAL`). `read` copies what
  `IoState::fill` read into FFmpeg's memory, taken as `MaybeUninit<u8>` because FFmpeg may never have written it, and
  returns the count it copied by, as a `NonZero<c_int>` so it can never return 0. The copy and the count stay together
  on purpose: FFmpeg trusts the count, and a mutant that reported one byte without writing any made it demux whatever
  its probe buffer held before. On the macOS runner that was an earlier clip, and the tests ran until the timeout
  (2026-12-11; reproduced on Linux with a `malloc` that hands out memory filled with a clip). `as_ptr` gives the
  context to FFmpeg; `take_error` returns the stored source error once; `clear_error` drops it and resets the
  context's sticky `error` and `eof_reached` so reads can resume. The buffer starts zeroed, so a broken read that
  reports bytes it did not write exposes zeros through it, never earlier heap contents: on 2026-12-12 a mutant read
  callback that did so made FFmpeg demux earlier clips' bytes left in a reused buffer for over 100 s, while zeros fail
  to probe at once. This is a defence, not a guarantee: probing replaces the buffer with FFmpeg's probe buffer, which
  is not zeroed (`av_probe_input_buffer2` grows it with `av_reallocp`, `libavformat/format.c`, line 309, and
  `ffio_rewind_with_probe_data` swaps it in, `libavformat/aviobuf.c`, lines 1119 to 1159, FFmpeg 9.1, checked
  2026-12-12). Dropping it frees the buffer
  (FFmpeg may have replaced it, so `av_freep` on the context's field), the context, then the boxed state with its
  source and interrupt.
- `ffi::demux`: a `Demuxer` holds a `Context`, the `MediaInfo` and a clone of the `Interrupt`. The `Context`'s fields drop in order: the format
  context (`avformat_close_input`; after a failed `avformat_open_input` FFmpeg has freed it and left null), the `Io`,
  then the boxed `Interrupt` that the format context's interrupt callback reads (a shim under `guard::guarded`,
  fallback 1, stop). Before opening, `configure` sets `pb`, `AVFMT_FLAG_CUSTOM_IO` (FFmpeg never closes Koma's AVIO
  context), `max_streams` 256 and the interrupt callback; the probe limits keep FFmpeg's defaults. `open` clears the
  stream-limit flag, runs `avformat_open_input`, then `avformat_find_stream_info` if that succeeded, and passes the
  last code, the flag and `Io::take_error` to `open_result`; when the source stored nothing but the interrupt is
  triggered, it passes `Interrupted`, because the interrupt callback can stop the probing between two reads and
  FFmpeg then reports success with what it found. It then copies `ProbeData` out of the context:
  `probe::chapters_to_copy` chapters (at most 1,001, so `map_probe` sees too many without copying a huge list) with
  `chapter_count` from `nb_chapters`; every stream; tags with `av_dict_get` (first match, case-insensitive), at most
  `text::TAG_BYTES` (1,028) bytes each; codec names from `avcodec_get_name`; the sample aspect ratio from
  `av_guess_sample_aspect_ratio` (the stream's, else the codec's). The media type, colour codes and channel order are
  read as raw integers, never as the bindings' Rust enums, and so are a custom layout's channel ids
  (`formats::channels_to_read`, at most 64); the native mask is read only for a native order and the custom map only
  for a custom one. `stream_parameters` (for the decoders) lends a stream's `AVCodecParameters` and time base.
- `ffi::demux`, reading: `read_packet` returns `Interrupted` when the interrupt is triggered, then calls the shim
  `read_frame` (`av_packet_unref`, then `av_read_frame`, which would overwrite a packet's data without releasing it),
  again while it gives `AVERROR(EAGAIN)` (`demux::asks_again`, at most `TRIES` calls): the MPEG-TS demuxer gives up after 64 KiB without a packet
  and expects another call (`mpegts_resync` in `libavformat/mpegts.c`, FFmpeg 9.1, read 2026-12-13). Another
  negative code goes to `demux::end_or_error` with `Io::take_error`. A packet whose stream FFmpeg discards
  (`demux::is_active` on the stream's `discard`, read as a raw integer by `discard_of`) is skipped and the next one
  read: `avformat_find_stream_info` keeps the packets it reads, of every stream, and `av_read_frame` returns them first
  whatever the stream's `discard` (see Invariants). So is a packet of a stream FFmpeg adds after opening (its index is
  past `MediaInfo`'s streams, and `set_active_streams` may never have seen it): `demux::is_returned` decides both.
  Otherwise the packet records its stream's time base from `MediaInfo` and `read_packet` returns `Ok(true)`. `set_active_streams` writes `AVDISCARD_DEFAULT` or `AVDISCARD_ALL`
  to every stream FFmpeg has. `seek` clears the stored error and the AVIO context's `error` and `eof_reached`
  (`Io::clear_error`), calls `avformat_seek_file` on stream -1 (microseconds, `demux::seek_micros`) with `min_ts`
  `i64::MIN` and `max_ts` at the target, then takes the stored error. If FFmpeg refused and no read failed
  (`demux::retries_forward`), it tries again with `min_ts` at the target and `max_ts` `i64::MAX`; a negative code
  becomes `error::failure` with the error either attempt stored. It then clears again, so neither a read
  the demuxer seeked past nor a failed seek's sticky AVIO error outlives the seek.
- `demux` (pure): `end_or_error(code, stored)` gives `Ok(false)` for `AVERROR_EOF` when the source stored nothing, else
  `Err(failure(code, stored))`; `seek_micros(target)` converts to microseconds rounding down (`div_euclid`), so a seek
  never aims past its target; `is_active(discard)` is false only for `AVDISCARD_ALL`; `is_returned(index, known,
  discard)` is true only for an index below `known` (the streams `MediaInfo` lists) of an active stream; `retries_forward(code, stored)` is
  true only for a refused seek (negative code) with no stored error: after a failed read (MPEG-TS seeks by reading
  the file), a forward retry could succeed once the source recovered, land after the target and lose the source's
  error, and a source that keeps failing would be waited on twice.
- `decode` (pure): `send_outcome(code)` maps `avcodec_send_packet`'s code (0 `Accepted`, `AVERROR(EAGAIN)` `Full`, else
  `from_code`), `receive_outcome(code)` `avcodec_receive_frame`'s (0 `Frame`, `AVERROR(EAGAIN)` `NeedsInput`, `AVERROR_EOF`
  `EndOfStream`, else `from_code`), and `thread_count(threads)` gives `AVCodecContext.thread_count` (0 for `None`, the
  count capped at `c_int::MAX`).
- `hw` (pure): hardware-decoding decisions kept out of `ffi::hw_shim`: `hw_decode_plan` (codec and 8-/10-bit 4:2:0
  eligibility, `"av1"` named decoder for hardware AV1), `crop_from_raw` (computes visible `CropRect` inside coded
  dimensions with unapplied `crop_left`/`crop_top`), `semi_planar_from_sw_format` (`NV12`/`P010LE`), `map_drm_layers`
  (2-layer `R8`+`GR88`/`R16`+`GR32` and 1-layer 2-plane `NV12`/`P010` validation), `choose_hw_format`,
  `choose_fallback_sw_format`, `vulkan_frames_usage` (strips `STORAGE` and `VIDEO_ENCODE_SRC_KHR`),
  `vulkan_frames_img_flags` (`MUTABLE_FORMAT | EXTENDED_USAGE` without `ALIAS`), `skip_frame_value`,
  `extra_hw_frames_cint`, `should_retry_software`, and `PoolTracker` (fixed 4-slot allocation-free `pool_id` tracker
  across mid-stream format changes and address reuse; avoids `AVHWFramesContext.user_opaque`, which FFmpeg's
  `ff_vk_frame_params` uses for `FFVulkanDecodeProfileData`, `libavcodec/vulkan_decode.c`, lines 1154 to 1155, FFmpeg
  9.1, checked 2026-12-16).
- `ffi::hw_shim`: thin, logic-free Linux hardware FFI adapter (listed in
  [coverage-exclusions.md](../../docs/testing/coverage-exclusions.md)): wraps `VulkanDevice` in `AVVulkanDeviceContext`,
  opens VA-API devices, installs `get_format` under `guard::guarded`, maps VA-API frames to reusable `DRM_PRIME` frames
  via `av_hwframe_map(..., AV_HWFRAME_MAP_READ)` (which calls `vaSyncSurface` internally before `vaExportSurfaceHandle`,
  `libavutil/hwcontext_vaapi.c`, lines 1373 to 1390, FFmpeg 9.1, checked 2026-12-16), and exposes `HwSurface` tokens.
- `ffi::decode::Decoder`: the codec context every decoder kind shares (`VideoDecoder` passes its `thread_count` and
  optional `HardwareDevice`, `AudioDecoder` passes 1 and no hardware device). `open` / `open_from_parameters` checks the
  media type (read as a raw integer), finds the decoder (`avcodec_find_decoder_by_name` when named, else
  `avcodec_find_decoder`, `guard::present`, `UnsupportedCodec`), allocates the context (`avcodec_alloc_context3`, owned
  at once), copies the parameters (`avcodec_parameters_to_context`), attaches `hw_state` when hardware is configured,
  sets `pkt_timebase` and `thread_count`, and opens it (`avcodec_open2`). Dropping it frees `AVCodecContext` (joining
  worker threads) strictly before dropping `hw_state`. `VideoDecoder` keeps an owned `CodecParameters` copy until frame 1
  is emitted so a packet-1 hardware failure transparently swaps to software and replays that packet.
- `ffi::frame`: `Frame` owns one `AVFrame` (`av_frame_alloc`, freed by `av_frame_free`) and the time base of the decoder
  that last filled it; `pts` reads `best_effort_timestamp` in it through `time::media_time`, `duration` the frame's
  `duration` through `time::media_duration`. `raw_colour` reads the five colour codes (chroma siting included) as raw integers
  (`ffi::read_u32`, shared with `ffi::demux`), and `raw` lends the `AVFrame` for integer and pointer fields only (its
  enum fields can hold any value the file gave). `buffers` lists the address and size of each `AVFrame.buf` reference, then of each `extended_buf` one (an audio frame's
  planes past the eighth). `channel_position` reads the layout's order (raw), its mask for a native order and, for a
  custom order, the raw `id` of channel `index` when `index` is below `nb_channels`, and passes them to
  `formats::position_at`; it allocates nothing and never calls `av_channel_layout_channel_from_index`.
  `VideoFrame` wraps a `Frame` and reads `width`, `height` (`try_from`, 0 for a negative value), the keyframe flag
  (`AV_FRAME_FLAG_KEY`, `formats::has_flag`), the pixel format (`format`, through `formats::pixel_format`) and the
  colour (`formats::colour`). `plane` takes the rows from `PixelFormat::plane_rows`, the stride and length from the pure
  `plane_size` (`None` for a negative `linesize`) and gives the slice only when the pure `fits` finds those bytes inside
  one of the frame's buffers. `hdr` reads the payloads of the two side-data entries through `Frame::payload`:
  `side_data` finds an entry with `av_frame_get_side_data` and lends its `data` and `size` (read as plain fields), and
  `read_plain` copies the payload into `formats::RawMastering` or `formats::RawContentLight` (`None` when it is
  shorter), types the `unsafe` marker trait `Plain` admits because they are `#[repr(C)]` integers only. Nothing is
  allocated.
  `AudioFrame` wraps a `Frame` and reads `format` (through `formats::sample_format`), `sample_rate`, `nb_samples` and
  `ch_layout.nb_channels` (`try_from`, 0 for a negative value). `plane` takes the plane's pointer from
  `extended_data` (`samples::audio_planes` entries) and its length from `samples::audio_plane_len`, and gives the slice
  only when `fits` finds it inside one of the frame's buffers. `copy_to_f32_interleaved` checks that `plane` gives
  every plane, limits `out` to whole sample frames and calls `samples::write_interleaved` once per plane (start at the
  plane's channel, step the plane count).
- `ffi::packet::Packet`: owns one `AVPacket` (`av_packet_alloc`, freed by `av_packet_free`) and the time base of its
  stream, set by `read_packet` because `av_read_frame` leaves `AVPacket.time_base` unset (`as_ptr` lends it to
  `avcodec_send_packet`). Its accessors read the fields
  through a shared reference: times through `time::media_time` and `media_duration`, the keyframe flag through
  `formats::has_flag`, and `data` is empty for a null pointer or a negative size. `stream_index` falls back to
  `usize::MAX` (no stream) for a negative index, which FFmpeg never returns.
- `samples`: `sample_to_f32` (native-endian sample to float: U8 centred on 128 and scaled by 128, signed integers by 2^(bits-1),
  F64 narrowed), `write_interleaved` (sample `k` to `out[first + k * step]` while in range, whole samples only, returns the
  count), `audio_plane_len` (bytes of a plane, or of the packed buffer) and `audio_planes` (the channel count when
  planar, else 1); pure, for the audio frame.
- `time::{media_time, media_duration}` turn FFmpeg ticks and a time base into `MediaTime` (`None` for `AV_NOPTS_VALUE`, no
  base or overflow); `text::bounded_text` gives lossy UTF-8 cut at a character boundary.
- `formats`: value tables keyed by `ffmpeg-sys-next` discriminants. `pixel_format` maps the nine YUV formats (`LE` for
  10 and 12 bits) and everything else to `Other`; `sample_format` maps the 12 PCM sample formats to
  `SampleFormat { kind, planar }` and `NONE`, `DSD` and unknown values to `None` (FFmpeg's decoders deliver DSD as float
  PCM, ADR-0038; `AV_SAMPLE_FMT_DSD` appears only if raw DSD is requested, which Koma does not do); `colour` maps the
  five colour codes (`RawColour`) to a `ColourDescription`, unknown codes to `Other` (`chroma_location` maps an unknown
  siting to `Unspecified`); `hdr` turns the two side-data payloads into `HdrMetadata`: `RawMastering` and
  `RawContentLight` repeat FFmpeg's `AVMasteringDisplayMetadata` and `AVContentLightMetadata`
  (`libavutil/mastering_display_metadata.h`, FFmpeg 9.1, which the bindings do not include); the checks
  (listed under Invariants) are made in integers, without `av_q2d`; `channel_positions` reads at most
  64 positions from a native layout (the set bits of the mask) or a custom one (the raw `AVChannelCustom.id`s);
  other orders give `Unknown`; `has_flag` tests a flag word.
- `probe::map_probe(&ProbeData) -> Result<MediaInfo, FfmpegError>` (pure): maps the plain numbers the FFI layer copies out
  of FFmpeg. Container times are microseconds, stream and chapter times use their own time base; a duration must be
  positive. More than 1,000 chapters (`chapter_count`) is `TooManyChapters`; a chapter with an unusable start is
  dropped; a stream's `index` is its position; empty tags become `None`; language tags are cut at 32 bytes and titles
  at 1 KiB; non-positive sizes, rates and ratios become `None`; a negative channel count becomes 0.
- `live::{opened, closed}`: owners of FFmpeg allocations (and of the boxed `Interrupt` FFmpeg points to) call them
  when built and dropped; in tests they keep a
  thread-local count (`live::count`) so each owner's test checks that nothing leaks; elsewhere they do nothing.
- `test_media` (tests only): the clips of `tests/media/` through `include_bytes!`, `memory(bytes)` (a
  `MemoryRandomAccess` and its `Interrupt`), and the fakes `Unsized` (no size), `Panicking` (every call panics)
  and `FailingAfter` (at most 4 KiB per read; reads at or past a limit fail). The demuxer tests add `FailingReads`
  (while a shared count is above zero, each read fails with `TimedOut` and lowers it). `MAX_PACKETS` (1,000, above
  the 211 packets of the largest clip) caps every test loop that reads a file to its end, so a demuxer that never
  reports the end fails the test instead of hanging it. `MAX_FRAMES` (1,000) caps the loops that receive frames in the
  same way, and `memory` fails every read after the first 1,000, for a reader whose position never advances.
  Integer overflow does not count as a cap: a loop that ended only when an `i32` overflowed took 16 s on the
  development machine, inside the 20 s timeout of cargo-mutants, and timed out on the Linux and macOS runners
  (2026-12-11, capped since).

## Invariants
- The run-time major versions of libavutil, libavcodec and libavformat equal the compiled ones.
- The build is LGPL only: the tests assert the licence string of the loaded libavcodec.
- Every `unsafe` call has a `// SAFETY:` comment.
- `VideoFrame::hdr` takes a mastering-display block only whole: it is `None` when it lacks either its primaries or its
  luminances (`has_primaries`, `has_luminance`), a denominator is not positive, a primary or white-point coordinate is
  outside 0 to 1, its maximum luminance is outside 50 to 10 000 cd/m², or its minimum is negative or not below the
  maximum. The content light level is `None` when `MaxCLL` is outside 50 to 10 000 cd/m² (0, "unknown", included) or `MaxFALL` does not fit in 16 bits.
- `init()` must run before media is opened (`Demuxer::open` documents it and does not call it): a demuxer can report
  `TooManyStreams` only once the log callback is installed. The callback runs on the thread that logs (for the stream limit, the opening thread), drops every
  message (FFmpeg's log is not forwarded yet) and runs its body under `guard::guarded`, so no panic unwinds into C
  (ADR-0031). FFmpeg 9.1 keeps the log level and callback in atomics, so repeating `init()` is harmless.
- Every `extern "C"` callback is an `unsafe extern "C" fn` shim holding only `guard::guarded(fallback, ..)` around safe
  code. The log callback's `va_list` parameter has the type the bindings declare for the target: `*mut __va_list_tag`
  on x86-64 Unix, `va_list` elsewhere.
- Error messages carry no paths, titles or other user data (ADR-0028).
- FFmpeg reads only through Koma's `RandomAccess` (the AVIO context); it never opens files or the network itself.
- The format context drops before the AVIO context, which drops before the boxed `IoState` and its `Interrupt`;
  the boxed `Interrupt` the interrupt callback reads drops last.
- `Demuxer` is `Send` (it owns everything its pointers reach, and FFmpeg ties none of it to a thread) and not `Sync`:
  FFmpeg's contexts are not safe for concurrent use, and `Io::take_error` relies on no other thread calling into the
  AVIO context.
- Opening never succeeds after a source failure or once the interrupt is triggered: `avformat_find_stream_info`
  hides both (an interrupt seen only by the interrupt callback leaves no stored error), so the stored error decides,
  else the interrupt's state.
- FFmpeg 9.1 adds an audio stream's codec delay (`skip_samples`, from Matroska's `CodecDelay`) to its start time
  (`libavformat/demux.c`, lines 927 to 943, checked 2026-12-11): the MKV clip's AAC stream starts at 0 although its
  first packet is at -21 ms, so the file's start time is 0.
- `Packet` is `Send` (it owns its `AVPacket`; the bytes it refers to are reference-counted with atomic counts, because
  `av_read_frame` makes every packet it returns reference-counted, `ff_read_packet` and `parse_packet` in
  `libavformat/demux.c`, FFmpeg 9.1, as `av_new_packet` does) and `Sync` (every `&self` method only reads it, and every
  change needs `&mut`). Reading allocates nothing in Koma's code: a `Packet` is allocated once and each read releases its
  previous data.
- A `VideoDecoder` is `Send` (it owns its codec context, the copied parameters, the buffer pools and the worker threads
  FFmpeg starts and joins itself) and not `Sync`. A `VideoFrame` is `Send` (its buffers are reference-counted with
  atomic counts, and a decoder's pool takes them back under its own mutex, `pool_release_buffer` in
  `libavutil/buffer.c`, FFmpeg 9.1) and not `Sync`. Decoding allocates nothing in Koma's code: a `VideoFrame` is
  allocated once, and `avcodec_receive_frame` releases the frame's previous picture first, returning its buffers to
  the decoder's pool (`libavcodec/avcodec.c`, line 711, FFmpeg 9.1, checked 2026-12-12).
- An `AudioDecoder` and an `AudioFrame` are `Send` and not `Sync`, for the same reasons as their video counterparts. An
  audio plane's slice stays inside the frame's buffers too: `plane` checks it against `buf` and `extended_buf`.
- FFmpeg 9.1's decoders drop a stream's leading codec-delay samples and move the frame's time on by as much: the
  demuxer attaches the delay (Matroska's `CodecDelay`) to the first packet as `skip_samples` side data
  (`libavformat/demux.c`, lines 1569 to 1580), and `libavcodec/decode.c` (lines 367 to 400) cuts it from the frames
  (checked 2026-12-12). They do so only when the container records the delay (Matroska's `CodecDelay`, Ogg Opus's
  pre-skip, an MP4 edit list); `libavformat/mpegts.c` sets no `skip_samples`, so AAC in MPEG-TS keeps its priming
  samples. The MKV clip's AAC stream, whose first packet is at -21 ms, decodes from 0, and its AC3
  stream's first frame holds 1,280 samples instead of 1,536 (96,512 samples in all, not 63 × 1,536 = 96,768).
- A plane's slice (`stride` × (rows − 1) + a row's visible bytes) stays inside the frame's buffers. FFmpeg documents that every `data` pointer points
  inside one of the frame's `buf` references (`libavutil/frame.h`, line 646), and its default buffers hold whole padded rows
  (`libavcodec/get_buffer.c`, lines 93 to 122; `libdav1d.c`, line 81), but cropping can leave less, so the slice ends with the last visible byte: with a left crop,
  no bottom crop and a coded height already aligned (HEVC gets no extra rows, `avcodec_align_dimensions2` in
  `libavcodec/utils.c`), the last row would end up to the crop's width past the buffer, which has only 16 +
  `STRIDE_ALIGN` − 1 bytes of padding (`av_frame_apply_cropping`, `libavutil/frame.c`, lines 763 to 830; FFmpeg 9.1,
  checked 2026-12-12). `plane` therefore checks the slice against the frame's buffers and gives `None` when it does
  not fit.
- Known gap: the padding of a `libdav1d` picture may be uninitialised. The native decoders' buffer pools zero their
  memory (`av_buffer_allocz`, `libavcodec/get_buffer.c`, lines 122 to 125 and 145 to 148), but `libdav1d`'s pool
  passes no allocator (`av_buffer_pool_init(..., NULL)`, `libavcodec/libdav1d.c`, line 92), so it gets
  `av_buffer_alloc`, plain `av_malloc` (`libavutil/buffer.c`, lines 83 and 296; FFmpeg 9.1, checked 2026-12-12). The
  bytes between a row's visible width and the stride (the pool aligns the width to 128) are then uninitialised unless
  dav1d writes them, and `plane`'s `&[u8]` over whole rows would be undefined behaviour. **[Verify]** whether dav1d
  writes its row padding (V-85); step 4 or 5 decides between giving only the visible bytes of each row and zeroing the
  pool. The `plane` API is unchanged until then.
- The clips' pictures show `testsrc2`'s yellow, blue and cyan bars at fixed places in every frame (BT.601
  limited-range values 210/16/146, 41/240/110 and 170/166/16; four times that in 10 bits): the H.264 and AV1 pictures
  match within ±6, the HEVC Main 10 pictures within ±24.
- `VideoDecoder::open` never creates a hardware device; hardware decoding is opt-in through `VideoDecoder::open_with_hardware`. `avcodec_find_decoder` returns the first
  decoder registered for the codec, and `libavcodec/allcodecs.c` lists `libdav1d` (line 785) before the native AV1
  decoder (line 859, "hwaccel hooks only, so prefer external decoders"; FFmpeg 9.1, checked 2026-12-12), so software AV1
  decodes through `libdav1d` while hardware AV1 explicitly requests `"av1"` and falls back to `libdav1d` on packet-1
  failure.
- `avcodec_send_packet` treats a packet without data or side data as the end of the stream (`libavcodec/decode.c`,
  lines 753 to 760, FFmpeg 9.1, checked 2026-12-12), so sending a `Packet` that was never filled starts draining.
- The H.264 decoder conceals damage without reporting it: the MP4 clip with 64 bytes at 60 % of the file set to 0xFF
  (inside the video packet at 1.08 s) still decodes all 50 frames without an error.
- `avformat_find_stream_info` keeps the packets it reads, of every stream, unless `AVFMT_FLAG_NOBUFFER` is set, and
  `av_read_frame` returns them before reading on, whatever their stream's `discard` (`libavformat/demux.c`, lines 2843
  to 2846 and 1620 to 1623, FFmpeg 9.1, checked 2026-12-11): on the MKV clip with only stream 0 active, FFmpeg returns 53
  packets, three of them from other streams, so `read_packet` skips those itself.
- The MKV clip's attached picture is its first packet, without a timestamp; FFmpeg queues it again after every seek while
  its stream is active (`avformat_queue_attached_pictures`, `libavformat/seek.c`, lines 662 and 696, checked 2026-12-11).
- `avformat_seek_file` with `max_ts` equal to the target does not retry when the demuxer's seek fails (`seek.c`, line
  704), and formats that seek through FFmpeg's generic index refuse a target before its first entry
  (`seek_frame_generic`, `seek.c`, lines 538 to 540, checked 2026-12-11): the DSF clip fails a seek to -1 s with code
  -1 and loses its first packet, so `seek` retries with `min_ts` at the target when no read failed, which lands
  on its first packet.
- MPEG-TS has no index: FFmpeg seeks by a binary search over decoding times, and `mpegts_get_dts` indexes every packet it
  reads as a keyframe (`libavformat/mpegts.c`, lines 3816 to 3848, checked 2026-12-11). A seek can therefore land on a
  packet that is not a keyframe: the TS clip seeked to 2.5 s next gives a video packet decoded at 2.48 s that is not a
  keyframe. `koma-player` has to handle that when it seeks accurately (step 4).
- A demuxer can report a seek as done although reads it made failed (the MKV clip, with every read failing), and a
  failed read leaves the AVIO context's `error` set, after which every read that gets no bytes returns it (`avio_read`,
  `libavformat/aviobuf.c`, lines 667 to 668, checked 2026-12-11): without clearing after the seek, the MKV clip's end would be reported as the stale
  `Source(TimedOut)` and the TS clip's reads would fail with `AVERROR(EIO)` after a failed seek.
- The read callback never hands possibly uninitialised FFmpeg memory to safe code as `&mut [u8]`, and leaves FFmpeg's
  buffer untouched when it returns `AVERROR_EOF` or an error: FFmpeg keeps using what its buffer held, for example to
  seek back without reading again (`fill_buffer` in `libavformat/aviobuf.c`, FFmpeg 9.1, checked 2026-12-11), so
  zeroing the buffer before each read would corrupt it.
- The read callback never returns 0 and never more than FFmpeg's buffer: `Ok(0)` becomes `AVERROR_EOF` and a larger
  count from a misbehaving source is cut to the buffer's length. FFmpeg 9.1's `avio_read` loops forever on its
  direct path (reads larger than the buffer) when the callback returns 0, and trusts the count it gets
  (`libavformat/aviobuf.c`, `avio_read` and `fill_buffer`, checked 2026-12-10).

- `avcodec_decode_subtitle2` sets the subtitle's `pts` from the packet's, and the PGS decoder returns the
  presentation segment's `pts` with the display segment's subtitle (`libavcodec/decode.c`, `pgssubdec.c`, FFmpeg 9.1,
  checked 2026-12-22), so a display set split over several packets keeps its time. PGS gives no end time
  (`end_display_time = UINT32_MAX`) and ignores a damaged segment unless it is shorter than a segment header.
  VobSub stores its times in units of 1,024 ticks of 90 kHz (`dvdsubenc.c`, `dvdsubdec.c`), so a 600 ms cue reads as
  591 ms. FFmpeg's DVB encoder writes a page time-out of 30 s (`dvbsubenc.c`), which the decoder gives as the end of
  every subtitle, although the next page usually clears it sooner.
- A bitmap rectangle is left out when a side is 0 or above 16,384, `x` or `y` is negative, the stride is less than
  the width or a pointer is missing **[Call]**; rectangles of type text or none are left out too.

## How to test
Run `cargo xtask ffmpeg build` once, then `eval "$(cargo xtask ffmpeg env)"` and `cargo test -p koma-ffmpeg`, or simply
`cargo xtask ci`. The tests read the generated clips of `tests/media/` ([sample media](../../docs/testing/sample-media.md))
from memory. Without the `ffmpeg env` variables the test binary fails to load the libraries (it does not fall
back to a system FFmpeg of another major version).

Run time (Linux development machine, 2026-12-12, 131 tests): `cargo test -p koma-ffmpeg` takes 0.43 s after a source
change (the crate is recompiled) and 0.17 s with nothing to rebuild; the tests themselves finish in 0.09 s (the AC3
test, which checks every interleaved sample of 96,512 × 6, takes most of it). The plan's
budget is about 2 s.

The build runs bindgen (through `ffmpeg-sys-next`), which loads libclang, so install it first (sources: the
[bindgen requirements](https://rust-lang.github.io/rust-bindgen/requirements.html) and the
[clang-sys README](https://github.com/KyleMayes/clang-sys#environment-variables), checked 2026-12-10):
- Linux: `sudo apt install libclang-dev`.
- Windows: LLVM (`winget install LLVM.LLVM`); set `LIBCLANG_PATH` to its `bin` folder if bindgen does not find it.
- macOS: the Xcode command line tools; clang-sys searches the `xcode-select` toolchain directory. **[Verify]** that
  they alone suffice (V-84); `brew install llvm` is the documented alternative.

### How to fuzz
The fuzz targets live in [`fuzz/`](../../fuzz/README.md), a workspace of its own outside the gates: `demux` opens
arbitrary bytes and decodes the first frames of each stream, `probe_mapping` feeds arbitrary probe data to
`map_probe`. With the dated nightly and cargo-fuzz installed ([CONTRIBUTING](../../CONTRIBUTING.md#development-setup)), run
`eval "$(cargo xtask ffmpeg env)"` and `cargo +nightly-2026-12-10 fuzz run demux -- -max_total_time=60` from the
repository root. A crash becomes a regression test here, reading the crashing input from memory.
