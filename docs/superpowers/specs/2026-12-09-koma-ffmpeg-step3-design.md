# Phase 1 step 3: `koma-ffmpeg`, the FFmpeg build and the local source — design

- **Status:** Approved by Claude with the owner's delegation (2026-12-09: "do which is best", on the approaches below)
- **Roadmap:** [phase 1 step 3](../../roadmap.md#phase-1--core-player-and-library-local--smb)
- **Related:** [ADR-0002](../../adr/0002-rust-first-ffi-policy.md), [ADR-0004](../../adr/0004-own-playback-engine-on-ffmpeg.md), [ADR-0005](../../adr/0005-zero-copy-hw-decode-into-wgpu.md), [ADR-0008](../../adr/0008-testing-and-coverage.md), [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md), [ADR-0026](../../adr/0026-security-model.md), [ADR-0030](../../adr/0030-supply-chain-and-release-engineering.md), [ADR-0031](../../adr/0031-concurrency-and-lifecycle.md), [ADR-0032](../../adr/0032-ffmpeg-build-and-shipping.md), [ADR-0033](../../adr/0033-ffmpeg-raw-bindings.md), [step 2 spec](2026-12-07-koma-core-playback-types-design.md), [ADR-0038](../../adr/0038-ffmpeg-build-adds-libswresample.md)
- **Amended:** 2026-12-10 (owner decisions: libswresample in the build, ADR-0038; custom channel layouts mapped;
  `TooManyStreams` error)

## Intent
Step 4 (`koma-player` headless with `koma-audio` PCM output) needs to open a file, read its streams and decode
audio and video. ADR-0004 puts all FFmpeg access in one thin safe wrapper, `koma-ffmpeg`, reading through Koma's
`RandomAccess`; ADR-0032 says how FFmpeg itself is built. Step 3 delivers both, plus the local-file `RandomAccess`
that the wrapper's consumers and tests need (step 2 spec), so that step 4 can start on tested ground.

The Windows and macOS parts of spikes S1 and S4 are deferred by the owner (2026-12-09,
[roadmap](../../roadmap.md#phase-0--spikes)). Nothing in this step may depend on their outcome.

## Goals, non-goals, anti-goals
- **Goals:**
  - FFmpeg and dav1d built from pinned, checksum-verified sources on Linux, Windows and macOS by one `xtask`
    command that CI and developers share, cached in CI, with the LGPL-only configuration of ADR-0032 as superseded
    by ADR-0038 (amended 2026-12-10, owner decision).
  - `koma-ffmpeg`: demuxing through `RandomAccess` with the stream's `Interrupt`, bounded probe results mapped
    to Koma types, packet reading, keyframe seeking, and software decoding of video and audio into reusable frames,
    with no allocation per packet or frame in Koma's code.
  - `koma-sources` with its first module: the local-file `RandomAccess`, joining a `VPath` safely on each OS.
  - All of it under the normal gates on all three OSes: 100 % lines and regions, zero missed mutants on the diff.
- **Non-goals:** hardware decoding on any OS and the `GpuFrame` descriptor (step 5, next to `koma-render`, which
  owns the shared GPU device; Windows and macOS only after their S1 parts); subtitle decoding and attachments
  (step 6); resampling and channel mixing (step 4, `koma-audio`); bundling FFmpeg into the packages (phase 1
  packaging, V-44: `koma-app` does not link `koma-ffmpeg` until step 11); SMB and other sources (step 10);
  forwarding FFmpeg's log to `tracing` (with the diagnostics work of ADR-0028).
- **Anti-goals:** `unsafe` outside `koma-ffmpeg`'s FFI module; FFmpeg touching files or the network itself;
  a system or third-party prebuilt FFmpeg in CI or in the gate; per-frame allocation in Koma's code on the decode
  path; any Windows or macOS hardware-decode code before their S1 parts have run; a weakened gate.

## Approaches
1. **Split step 3 into 3a and 3b, software decoding only (chosen).** 3a builds FFmpeg per OS and proves linking
   with a minimal `koma-ffmpeg`; 3b builds the wrapper's demux and decode API and `koma-sources`. Hardware
   decoding moves to step 5: FFmpeg's Linux hardware contexts sit on the Vulkan device Koma creates for wgpu and
   Slint (ADR-0005, S1), which `koma-render` owns, and hosted CI runners have no GPU to test it on.
2. **The same split with Linux hardware decoding in step 3** on a device FFmpeg creates itself. Rejected: that
   path is thrown away when the shared device exists, and CI cannot test it.
3. **Skip to steps the deferred spikes do not touch** (subtitles, database, library). Rejected: most of step 3 is
   not blocked, and step 4 needs it.

The owner delegated the choice (2026-12-09, "do which is best").

## Design: 3a — the FFmpeg build
### Pins
`xtask/ffmpeg.toml` holds everything that defines the build, so its hash identifies a build:
- FFmpeg **9.1** (`ffmpeg-9.1.tar.xz` from `https://ffmpeg.org/releases/`; the newest release, 2026-11-20, per
  endoflife.date and the release listing, checked 2026-12-09), dav1d **1.5.5** (`downloads.videolan.org`,
  listing checked 2026-12-09) and, for Windows only, zlib **1.4** (the GitHub release of `madler/zlib`, since
  zlib.net keeps only the newest archive; checked 2026-12-09). Linux and
  macOS use the system zlib (the SDK's on macOS).
- Each archive's SHA-256. When a pin is added or changed, the archive's detached signature is checked once against
  the project's published release key (FFmpeg's `.asc` with the key on ffmpeg.org's download page; dav1d's `.asc`;
  zlib's `.asc`), and the date of that check is written next to the hash. The build itself checks only the hash.
  Done on 2026-12-09 for the three pins: good signatures by FFmpeg's release signing key
  (`FCF9 86EA 15E6 E293 A564 4F10 B432 2F04 D676 58D8`, the fingerprint on ffmpeg.org's download page), the VideoLAN
  release signing key (`65F7 C6B4 206B D057 A7EB 7378 7180 713B E58D 1ADC`) and zlib's maintainer key
  (`5ED4 6A67 21D3 6558 7791 E2AA 783F CD8E 58BC AFBA`).
- `ffmpeg-sys-next` is pinned to `=9.1.1` (ADR-0033), which supports FFmpeg 9.1.
- The configure options, common and per OS, and dav1d's meson options.

### Configuration (ADR-0032 as superseded by ADR-0038; flags checked against FFmpeg 9.1's `configure` when written, closing V-43 for this subset)
- Shared libraries only (`--enable-shared --disable-static`); no programs, docs, network, protocols, devices,
  encoders, muxers or filters; libraries built: `avutil`, `avcodec`, `avformat` and `swresample` (no
  `avdevice`, `avfilter`, `swscale`). Every decoder, demuxer, parser and bitstream filter stays enabled.
  `libswresample` is built because libavcodec needs it: FFmpeg 9.1's DSD, DST and WavPack DSD decoders convert to
  PCM with it, and its native Opus decoder depends on it (`opus_decoder_deps="swresample"`); Koma's code does not
  call it. The build check requires `CONFIG_SWRESAMPLE 1` in `config.h` and `CONFIG_OPUS_DECODER 1` in
  `config_components.h` (amended 2026-12-10, owner decision).
- `--disable-autodetect`, so a machine's installed libraries never change the build; then explicitly
  `--enable-libdav1d`, `--enable-zlib` (Matroska tracks compressed with zlib, the PNG decoder) and the thread
  library: `--enable-pthreads` on Linux and macOS, `--enable-w32threads` on Windows. In FFmpeg 9.1's `configure` the
  thread libraries are part of `AUTODETECT_LIBS`, so `--disable-autodetect` alone would build a single-threaded
  FFmpeg (checked 2026-12-09). After configuring, the build reads FFmpeg's generated `config.h` and fails unless
  libdav1d, zlib and the thread library are enabled.
- Never `--enable-gpl`, `--enable-version3` or `--enable-nonfree`. The build checks that FFmpeg's
  `configure` reports "LGPL version 2.1 or later" and fails otherwise.
- Hardware decoders are **not** enabled in step 3. Step 5 adds the Linux ones (Vulkan, VA-API, NVDEC); Windows
  (D3D11VA, D3D12VA) and macOS (VideoToolbox) are added after their S1 parts. Each addition changes the pin file
  and so the cache key.
- Per OS: Linux and macOS use the system C compiler; Windows uses MSVC (`--toolchain=msvc`, matching Rust's
  `x86_64-pc-windows-msvc` target) driven from an MSYS2 shell, which provides `make`, `bash` and
  `pkgconf`. dav1d is built with meson and ninja as a shared library; nasm is needed on x86-64.
- The libraries find each other at run time without environment variables, as they will when shipped (ADR-0032):
  `$ORIGIN` run paths on Linux, `@rpath` install names with an `@loader_path` run path on macOS, DLLs in one folder
  on Windows. FFmpeg's `configure` evaluates its arguments and its makefiles expand flags twice, so the Linux option
  is passed as `--extra-ldsoflags=-Wl,-rpath,\\\$\$\$\$ORIGIN` (characters as written; a build on 2026-12-09 gave
  `RUNPATH [$ORIGIN]` on all three libraries, while fewer escapes gave an empty or mangled path; the same flag
  covers `libswresample`, amended 2026-12-10, owner decision).

### Command
- `cargo xtask ffmpeg build` downloads the archives (with `curl`), checks their SHA-256 (the `sha2` crate
  `xtask` already uses), unpacks them, builds dav1d, zlib on Windows and FFmpeg into `.ffmpeg/install` at the
  workspace root (git-ignored), and writes a stamp holding the hash of the pin file. The pin file has a `revision`
  number that is raised whenever a change to the build code changes what it produces. The command does nothing when
  the stamp matches. Before starting it checks that the required tools exist and names the missing
  ones with the command that installs them (CONTRIBUTING).
- `cargo xtask ffmpeg env` prints the environment for using the build outside `xtask`: `FFMPEG_DIR` and the
  run-time library path (`LD_LIBRARY_PATH`; `DYLD_LIBRARY_PATH`, which dyld searches by leaf name also for `@rpath`
  libraries; or `PATH`), as POSIX `export` lines,
  or PowerShell assignments on Windows.
- Every cargo command `xtask` runs for the gates and `mutants-full` gets the same environment with
  absolute paths, so cargo-mutants' copy of the workspace (which leaves out git-ignored folders) still finds FFmpeg.
  When `.ffmpeg/install` is missing, `cargo xtask ci` fails at once and names `cargo xtask ffmpeg build`.
- `.cargo/config.toml` sets `FFMPEG_DIR` relative to the workspace (`[env]`, `relative = true`), so plain
  `cargo build`, Clippy and editors compile without extra setup; an explicit `FFMPEG_DIR` wins.
- All decisions (pin parsing, options per OS, stamp, environment, tool checks, command lines) are pure functions
  tested with `xtask`'s fake `System`; process and file calls go through `System` as in the other commands.

### CI
- The `gate` job on each OS installs the build tools (Linux: `nasm`, `meson`, `ninja`; macOS: `meson`,
  `ninja`, `pkgconf`; Windows: the MSVC environment, MSYS2 with `make`, `pkgconf` and `nasm`, and `meson`
  and `ninja` from `pip`), restores `.ffmpeg/install` from `actions/cache` keyed by OS, architecture and the
  hash of `xtask/ffmpeg.toml`, runs `cargo xtask ffmpeg build` (a no-op on a hit), then
  `cargo xtask ci` as today. New actions are pinned by commit SHA (ADR-0030). The job's timeout is raised if a
  cold build needs it.
- The scheduled `mutants` job does the same on Linux. `package` and `flatpak` are unchanged: `koma-app` does
  not depend on `koma-ffmpeg` yet.

### `koma-ffmpeg` in 3a
The crate is created with `ffmpeg-sys-next` (`default-features = false`, features `avcodec` and `avformat`),
`#![deny(unsafe_code)]` and one FFI module with a justified `#[allow(unsafe_code)]` (ADR-0019). It offers only
`runtime_versions()` and the pure `check_versions(compiled, runtime)`: the run-time major versions of
`avutil`, `avcodec` and `avformat` must equal those of the headers it was compiled against, because a different
major version breaks the ABI. Its tests run on all three OSes and so prove that the build links and loads.
`deny.toml` gets the WTFPL exception for `ffmpeg-sys-next` only (ADR-0033).

## Design: 3b — the wrapper and the local source
### Module layout and coverage
- `koma-ffmpeg` keeps `unsafe` in one module, `ffi`, with submodules for I/O, demuxing, decoding, packets and
  frames. Everything that decides something without touching FFmpeg lives outside it as pure code: mapping probe
  results, limits, seek-offset arithmetic, error mapping, sample conversion, pixel and sample format tables.
- Tests call the real FFmpeg build on small synthetic clips held in memory (`include_bytes!` and
  `koma-core`'s `MemoryRandomAccess`), so the FFI code is measured by the coverage and mutation gates instead of
  being excluded; they do no file or network IO and are deterministic. Error paths are driven through the fakes
  (failing reads, interrupts) and damaged copies of the clips. Allocation failures, which tests cannot provoke, are
  funnelled through one tested helper that turns a null pointer into an error, so call sites carry no untested
  branch. A file is listed in the coverage exclusions only if it has no decision logic at all.
  [Testing strategy](../../testing/strategy.md) is updated to describe this layer.
- Every `extern "C"` callback runs inside `std::panic::catch_unwind` and returns an FFmpeg error code instead of
  unwinding (ADR-0031). Every `unsafe` block has a `// SAFETY:` comment.

### Start-up
`koma_ffmpeg::init()` checks the versions as in 3a and sets FFmpeg's log level to quiet, so FFmpeg writes
nothing to standard error. Forwarding its messages to `tracing` with redaction is left to the diagnostics work
(ADR-0028) and recorded as a deferred item.

### I/O through `RandomAccess` (ADR-0004, ADR-0031)
- A custom `AVIOContext` reads from a `Box<dyn RandomAccess>` with a 64 KiB buffer **[Call]**. Its context keeps
  the stream position, the `Interrupt` and the last `SourceError`.
- Read: if the interrupt is set, return `AVERROR_EXIT`; `Ok(0)` becomes `AVERROR_EOF`; `Interrupted` becomes
  `AVERROR_EXIT`; any other error is stored and becomes `AVERROR(EIO)`, so the public call returns the original
  `SourceError` rather than a generic code.
- Seek: `AVSEEK_SIZE` answers `size()` or an error when unknown; `SEEK_SET`, `SEEK_CUR` and `SEEK_END` (with
  `AVSEEK_FORCE` ignored) are computed by a pure function that rejects negative and overflowing targets.
- `AVFormatContext.interrupt_callback` reads the same `Interrupt`, so blocking calls inside FFmpeg return.

### Demuxer
- `Demuxer::open(source: Box<dyn RandomAccess>, interrupt: Interrupt) -> Result<Demuxer, FfmpegError>` sets
  `max_streams` to 256 before opening, so FFmpeg itself stops at the ADR-0026 limit, then reads the stream
  information. A file with more than 256 streams is `TooManyStreams`: FFmpeg's `avformat_new_stream` refuses the
  257th stream with an error-level log message ("Number of streams exceeds max_streams parameter"), which a log
  callback installed by `init()` notices for the opening thread; demuxers then return `AVERROR(ENOMEM)` or drop
  the stream, and `open` returns `TooManyStreams` either way (amended 2026-12-10, owner decision). More than 1,000
  chapters is an error (ADR-0026). `Demuxer` is `Send`, not `Sync`.
  - Note, 2026-12-11: FFmpeg 9.1's Matroska demuxer enforces the stream cap itself, while it reads the track entries,
    and logs its own error-level message ("Number of tracks exceeds max_streams"); it drops the extra tracks and
    opens the file. Koma's log callback counts that message as `TooManyStreams` too, so a Matroska file with more
    than 256 tracks fails to open like any other.
  - Note, 2026-12-11: FFmpeg 9.1 adds an audio stream's codec delay to its start time and trims it at decoding (the
    demuxer marks it as `skip_samples` on the first packet). The Matroska test clip therefore starts at 0, not
    −21 ms, its first decoded audio frame is at 0, and its AC-3 stream decodes to 96,512 samples per channel. Spec
    behaviour is unchanged; only the measured values differ.
- `info() -> &MediaInfo`, built once at open by a pure mapping from plain data that the FFI layer copies out of
  FFmpeg: duration and start time (`AV_NOPTS_VALUE` becomes `None` before `MediaTime::from_ticks`, closing the
  step 2 finding), chapters (start in `MediaTime`, optional title), and per stream: index, kind (video, audio,
  subtitle, other), codec name, time base, start time, duration, language tag, title, the dispositions `default`,
  `forced`, `hearing_impaired`, `visual_impaired` and `attached_pic` (cover art, which is not a video track),
  and:
  - video: coded width and height, sample aspect ratio, average frame rate, pixel format, colour description
    (matrix, range, primaries, transfer);
  - audio: sample rate, channel count and channel positions (front left, front right, centre, LFE and so on): a
    native-order layout maps by its channel mask, a custom-order layout maps channel by channel from its channel
    ids (read as raw integers, like the colour fields), and unordered or ambisonic layouts give "unknown"
    positions; at most 64 positions are kept (amended 2026-12-10, owner decision).
- Untrusted strings (titles, language tags) are decoded as lossy UTF-8 and cut at a character boundary: language
  tags at 32 bytes, titles at 1 KiB **[Call]**. Invalid numbers (zero time bases, negative sizes) make the field
  `None` rather than an error, so one bad stream does not make a file unplayable.
- `read_packet(&mut self, packet: &mut Packet) -> Result<bool, FfmpegError>` fills a caller-owned packet (`false`
  at the end). `set_active_streams(&[usize])` discards all other streams inside FFmpeg.
- `seek(&mut self, target: MediaTime) -> Result<(), FfmpegError>` moves to the last keyframe at or before the
  target (`avformat_seek_file` with `max_ts = target`); accurate seeking by decoding and dropping frames is
  `koma-player`'s job (step 4).
  - Note, 2026-12-11: under FFmpeg 9.1 a seek on MPEG-TS can land on a packet that is not a keyframe, because the
    TS demuxer indexes every packet it reads as a keyframe (`mpegts_get_dts`). A test pins this and the crate README
    documents it. After a seek on MPEG-TS, `koma-player` (step 4) must drop frames until a keyframe.
- Probing uses FFmpeg's default probe size and analysis duration; both are bounded and interruptible.

### Packets and frames (no allocation per frame, ADR-0005)
- `Packet` owns one `AVPacket`, allocated once by `Packet::new()`; reading a new packet unreferences the old
  data. It offers the stream index, `pts` and `dts` as `Option<MediaTime>`, duration, the keyframe flag and the
  data bytes. Its time base is copied from the stream when it is filled. `Packet` is `Send`, so `koma-player`
  can cycle a fixed set of packets between the demux and decode threads.
- `VideoFrame` and `AudioFrame` each own one `AVFrame`, allocated once; receiving a new frame unreferences the
  old one, which returns its buffers to the decoder's pool. They are `Send`. These are the `DecodedFrame` of
  ADR-0005 for software frames (its type name was a **[Call]**); ADR-0005 and the glossary are updated.
  - `VideoFrame`: width, height, pixel format, plane slices with their strides, `pts` (FFmpeg's best-effort
    timestamp) as `Option<MediaTime>`, duration, keyframe flag, colour description.
  - `AudioFrame`: sample format, sample rate, channel count and positions, sample count, plane slices, `pts`.
    A pure `copy_to_f32_interleaved(&self, out: &mut [f32])` converts every sample format FFmpeg's decoders output
    (8-, 16- and 32-bit integer, 32- and 64-bit float, packed or planar) into what `koma-audio` plays, without
    calling `libswresample`; DSD arrives already converted to float PCM by FFmpeg's decoders (ADR-0038; amended
    2026-12-10, owner decision).
- Where the types live (ADR-0005, ADR-0019): `koma-render` and `koma-audio` must not depend on `koma-ffmpeg`, so
  the value types they will read are added to `koma-core` in this step, test-first: `PixelFormat` (the formats
  `koma-render` will upload, plus `Other`), `ColourDescription` with its matrix, range, primaries and transfer
  enums, and `ChannelPosition`. They carry no FFmpeg values; `koma-ffmpeg` maps FFmpeg's and keeps the raw value of
  an unknown format for diagnostics. `MediaInfo`, its stream and chapter records, `SampleFormat`, packets, frames
  and decoders stay in `koma-ffmpeg`, whose consumer in step 4 (`koma-player`) depends on it. Its chapter record is
  separate from `koma-core`'s `Chapter`, which is in Playable time. When `koma-library` needs probing in step 8, a
  probe trait in `koma-core` maps `MediaInfo` to core types (Claude's call, from the builder check).

### Decoders
- `VideoDecoder::open(&Demuxer, stream: usize, threads: Option<NonZeroU32>)` and `AudioDecoder::open(&Demuxer,
  stream: usize)` copy the stream's codec parameters and time base, so a decoder can move to its own thread and
  does not borrow the demuxer. AV1 decodes through `libdav1d`.
- `send_packet(&mut self, &Packet) -> Result<SendOutcome, FfmpegError>` (`Accepted`, or `Full` when the
  decoder wants frames taken first), `send_end_of_stream()`, `receive_frame(&mut self, &mut VideoFrame or
  AudioFrame) -> Result<ReceiveOutcome, FfmpegError>` (`Frame`, `NeedsInput`, `EndOfStream`) and `flush()`
  for seeks.
- No hardware decoding: a decoder never creates a hardware device. Step 5 adds that path behind the same API.

### Errors
`FfmpegError` (`thiserror`, non-exhaustive): `Source(SourceError)`, `Interrupted`, `InvalidData`,
`UnsupportedCodec`, `TooManyStreams` ("the file has more than 256 streams"; amended 2026-12-10, owner decision),
`TooManyChapters`, `VersionMismatch`, `OutOfMemory` and `Ffmpeg { code }` for other codes, whose message comes
from `av_strerror`. Messages carry no paths, titles or other user data (ADR-0028).

### `koma-sources`: the local source
- New crate `crates/koma-sources`, `#![forbid(unsafe_code)]`, depending on `koma-core`. Module `local`:
  `LocalSource::new(root)` and `open(&self, path: &VPath, interrupt: Interrupt) -> Result<LocalFile, SourceError>`.
- Joining: the `VPath` components are appended one by one to the root. On Windows a component is rejected if it
  has a drive or other prefix (`C:`), a colon anywhere (alternate data streams such as `a.mkv:s`), a reserved
  device name with or without an extension (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9` and their
  superscript-digit forms, case-insensitive), a character Windows forbids in names (`< > " | ? *` and control
  characters), or a trailing dot or space (closing the step 2 finding). The rule is a pure function compiled and
  tested on every OS and applied on Windows. A rejected path is a new `SourceError::InvalidPath` in `koma-core`.
- `LocalFile` implements `RandomAccess` with positional reads (`FileExt::read_at` on Unix, `seek_read` on
  Windows), retries reads interrupted by a signal, checks the `Interrupt` before each read, and reports `size()`
  from the file's current metadata, so a growing file is seen growing.
- A local read that hangs inside the operating system (a dead mount behind a local path) cannot be interrupted
  mid-call. ADR-0031's bounded time therefore cannot be guaranteed here; `koma-player` (step 4) must not block
  stop, seek or shutdown on a demux thread stuck in such a call. This is written on `LocalFile` and in the crate
  README.
- Tests use real files in a temporary folder (`tempfile`), which keeps them deterministic and lets the gates
  measure the adapter.

### Test media
- A script in the repository generates the clips from FFmpeg's built-in test sources (`testsrc2`, `sine`), so
  they contain no third-party material and are redistributable under the repository's licence. Koma's own build has
  no encoders, so the script runs a full FFmpeg command-line tool on the developer's machine, such as the
  distribution's. That tool may include GPL encoders (`libx264`, `libx265`): it is run once as a tool, is never
  linked or shipped, and the videos it writes carry no obligation of the encoder's licence, so no GPL code enters
  the repository or the binaries (AGENTS.md §7; Claude's call, from the builder check). They are a few
  seconds long at small sizes, about 1 MiB in total **[Call]**, committed under `crates/koma-ffmpeg/tests/media/`
  with a `.gitignore` exception, and listed in [sample media](../../testing/sample-media.md).
- Coverage: H.264 8-bit, HEVC Main 10 and AV1 video; AAC, AC-3 and FLAC audio; Matroska with chapters, two
  audio tracks with language tags and titles, a forced subtitle track and cover art; MP4; MPEG-TS.
  Also a hand-written two-channel DSF file (DSD64, fixed square-wave bit patterns; no FFmpeg command-line tool
  writes DSD), a 0.1 s PCM QuickTime file with the custom channel order FR+FL, a Matroska file with 257 subtitle
  streams, and a 0.5 s Opus file (amended 2026-12-10, owner decision). FLAC lets
  audio tests compare decoded samples exactly with the generated sine.
- The script records the FFmpeg version and encoders it was run with. Encoders are not bit-exact across versions,
  so the committed files are the fixtures; tests assert structure and coarse content (sizes, counts, timestamps,
  colour of known regions within a tolerance), not checksums of decoded pictures.

### Fuzzing (ADR-0026)
A `fuzz/` folder outside the workspace holds `cargo-fuzz` targets: `demux` (arbitrary bytes through
`Demuxer::open`, all packets read and the first frames of each stream decoded) and `probe_mapping` (arbitrary
plain probe data through the pure mapping). A scheduled CI job runs each for a fixed time on the nightly toolchain
on Linux, outside the blocking gates, seeded from the test clips; a crash becomes a regression test. The targets
fuzz Koma's wrapper against the normal build: FFmpeg's parsers run on the crafted bytes but are not instrumented,
since FFmpeg is fuzzed upstream; a sanitizer build of FFmpeg is not part of this step (Claude's call, from the
builder check).

## Documentation in the same changes
Crate READMEs (`koma-ffmpeg`, `koma-sources`, `koma-core`), CONTRIBUTING (the build tools and `cargo xtask ffmpeg`), the
architecture overview, ADR-0005 and the glossary (frame type names), the testing strategy, sample media,
coverage exclusions if any, the verify register (V-43 for this subset, new rows for new **[Verify]** marks),
progress, and the roadmap's step 3 status.

## Left to the builder
Exact module and file names; the Koma enum members for pixel and sample formats beyond those named; the
`MediaInfo` field types; how `xtask` locates MSYS2 and the MSVC environment on a developer's Windows machine;
the cache action's inputs; the fuzzing time per target; the exact clip parameters.
