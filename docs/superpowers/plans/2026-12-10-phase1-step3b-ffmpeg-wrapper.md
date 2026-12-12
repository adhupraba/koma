# Phase 1 step 3b — the FFmpeg wrapper and the local source — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `koma-ffmpeg` demuxes through `RandomAccess` with the stream's `Interrupt`, maps bounded probe results to Koma
types, reads packets, seeks to keyframes and software-decodes video and audio into reusable frames; `koma-sources` adds
the local-file `RandomAccess`; all under the normal gates on three OSes.

**Architecture:** Pure decision code (error, time, value and probe mapping, AVIO read and seek logic, sample conversion)
lives outside `ffi` and is unit-tested directly. `ffi` (`io`, `demux`, `packet`, `decode`, `frame`) holds owning wrappers and
thin callbacks, tested against the real FFmpeg build on synthetic clips held in memory, so coverage and mutants measure
it too. Value types that `koma-render` and `koma-audio` will read go to `koma-core`.

**Tech Stack:** Rust 1.95.0; FFmpeg 9.1 via `ffmpeg-sys-next` =9.1.1; `thiserror` 2.0.21; `tempfile` 3.27.0 (dev, locked);
a distribution `ffmpeg` CLI to make clips; `cargo-fuzz` 0.13.2, `libfuzzer-sys` 0.4.13 (crates.io, checked 2026-12-10).

**Spec:** [step 3 design](../specs/2026-12-09-koma-ffmpeg-step3-design.md) ("Design: 3b", goals, anti-goals, "Documentation
in the same changes"); ADR-0005, 0019, 0026, 0028, 0031, 0038; AGENTS.md. The controller commits this plan as
`docs/superpowers/plans/2026-12-10-phase1-step3b-ffmpeg-wrapper.md`, with ADR-0038 and the spec amendment of 2026-12-10
(libswresample, custom channel layouts, `TooManyStreams`), at the end of PR 3b-1.

## Global Constraints
- Anti-goals (spec, verbatim): "`unsafe` outside `koma-ffmpeg`'s FFI module; FFmpeg touching files or the network itself;
  a system or third-party prebuilt FFmpeg in CI or in the gate; per-frame allocation in Koma's code on the decode path;
  any Windows or macOS hardware-decode code before their S1 parts have run; a weakened gate."
- "100 % lines and regions, zero missed mutants on the diff" on all three OSes; "a file is listed in the coverage
  exclusions only if it has no decision logic at all" (none expected).
- "Every `extern "C"` callback runs inside `std::panic::catch_unwind` and returns an FFmpeg error code instead of
  unwinding (ADR-0031). Every `unsafe` block has a `// SAFETY:` comment."
- Error messages "carry no paths, titles or other user data (ADR-0028)". `thiserror`; no `unwrap`/`expect`/`panic!` outside
  tests; every `#[allow]`/`#[expect]` gives its reason; public items documented.
- `max_streams` 256 and at most 1,000 chapters (ADR-0026). **[Call]**s as written: AVIO buffer 64 KiB, language tags 32
  bytes, titles 1 KiB, clips about 1 MiB in total.
- `init()` sets FFmpeg's log level to quiet and installs a log callback that only notices the stream-limit message
  (Task 6); forwarding FFmpeg's log to `tracing` is a deferred item in progress.md.
- The FFmpeg build has four libraries: `avutil`, `avcodec`, `avformat` and `swresample` (ADR-0038, from PR 3b-2). Koma's code
  never calls libswresample; DSD decoders use it inside libavcodec.
- `Packet`, `VideoFrame`, `AudioFrame` allocate once in `new()` and are reused; conversions write into caller memory.
  No integer `as` casts Clippy pedantic rejects: `try_from`, and a value that does not fit makes the field `None`.
- FFI rules (checked 2026-12-10, sources in the step notes):
  1. `ffmpeg-sys-next` generates Rust enums; a C value outside the variants read as one is undefined behaviour. Read
     the colour fields of `AVCodecParameters` and `AVFrame` (file data; Matroska does not range-check) raw:
     `ptr::addr_of!(..).cast::<u32>().read()`. Never call `av_channel_layout_channel_from_index` (returns
     `AV_CHAN_AMBISONIC_BASE + n`).
  2. With Rust 1.95.0 and cargo-llvm-cov 0.8.7 a `?` or `if` whose error side no test takes leaves an uncovered region;
     an `and_then`/`map` chain does not. Calls tests cannot make fail (allocations, parameter copies) go through
     `guard::non_null`/`guard::present` in combinator chains; every other `?` has a test for its error side.
  3. cargo-mutants 27.1.0 skips `unsafe fn` but mutates `Drop::drop`. Callbacks are `unsafe extern "C" fn` shims holding
     only `guard::guarded(fallback, || state.method(..))`. Owners call `live::opened()`/`live::closed()` (a test-only
     thread-local counter) when built and dropped; a test per owner checks the count returns to its start.
  4. Every FFmpeg allocation is wrapped in its owner at once, so error paths need no cleanup. The format context drops
     before the AVIO context, which drops before the boxed `IoState` and `Interrupt`.
- Pure code merged before its consumer carries `#[cfg_attr(not(test), expect(dead_code, reason = "used by Task N"))]`,
  removed by Task N.
- Each pull request: branch from `main`; progress.md and plan checkboxes updated in it; `cargo xtask ci --base origin/main`
  before pushing; one whole-branch review; merged when `gate` is green on all three OSes. Commits per AGENTS.md §6.

**Task procedure:** write the tests named in the task; run them (`cargo test -p <crate>`, for `koma-ffmpeg` after
`eval "$(cargo xtask ffmpeg env)"`) and see them fail; implement and update the named docs; run `cargo xtask ci` (every
gate `[ok]`); commit with the given subject. A pull request's last task instead runs `cargo xtask ci --base origin/main`,
records the mutants time in progress.md, pushes and opens the pull request.

## Review Focus
1. **Missing timestamps and bad numbers** (`AV_NOPTS_VALUE`, zero time bases, negative sizes): the field is `None`, the
   file still opens. Pinned by Task 8 `media_time_treats_nopts_as_none`, Task 10 `missing_timestamps_become_none`, Task 12
   `matroska_packets_without_dts_or_pts`.
2. **A source failing or panicking mid-read** (SMB timeout; a buggy `RandomAccess`): `Source(<original>)`, even when the
   demuxer reports end of file; nothing unwinds into C. Pinned by Task 7 `a_panicking_source_does_not_unwind_into_ffmpeg`,
   Task 11 `a_failing_source_reports_its_error`, Task 12 `a_read_error_mid_file_reports_the_source_error`.
3. **Interrupt, then resume** (the player aborts a read to seek): `Interrupted`, never a silent end; after `clear()` and
   `seek()` packets flow although `AVIOContext.error` is sticky (`aviobuf.c` 560–564). Pinned by Task 11
   `interrupt_during_probe_returns_interrupted`, Task 12 `reading_resumes_after_an_interrupt_and_a_seek`.
4. **Damaged files** (truncated, overwritten, not media): errors, never a panic; decoding continues past damage. Pinned
   by Task 11 `garbage_is_invalid_data`, Task 12 `a_truncated_file_ends_without_panicking`, Task 13
   `a_damaged_clip_still_decodes_its_first_gop`.
5. **Seeking before the first keyframe** (0 on MPEG-TS, keyframe at 1.48 s; negative targets): `Ok`, next video packet is
   that keyframe; `avformat_seek_file` does not retry when `max_ts == ts` (`seek.c` 702–708). Pinned by Task 12
   `seeking_before_the_first_keyframe_lands_on_it`.

## Pull requests and the mutation budget
Measured 2026-12-10 (macOS runner): about 4.6 s per mutant; baseline 110–130 s without `ffmpeg-sys-next`, about 250 s
with it; budget 600 s. So about 50 mutants at most when `koma-ffmpeg` changes, about 90 otherwise. Value maps are const
tables read by one generic `lookup` (rows are not mutated).

| PR | Tasks | Content | Mutants |
|---|---|---|---|
| 3b-1 | 1–3 | `koma-core` value types, `InvalidPath`, `koma-sources` local source | ~40 (≈ 315 s) |
| 3b-2 | 4 | FFmpeg build adds libswresample (xtask, ADR-0038) | ~3 (≈ 145 s) |
| 3b-3 | 5–7 | clips, `init` and the log callback, errors, guards, AVIO adapter | ~40 (≈ 435 s) |
| 3b-4 | 8–9 | time and text helpers, value tables | ~33 (≈ 400 s) |
| 3b-5 | 10 | `MediaInfo` and the probe mapping | ~32 (≈ 400 s) |
| 3b-6 | 11–12 | `Demuxer`, `Packet`, seeking | ~47 (≈ 470 s) |
| 3b-7 | 13–14 | decoder core, `VideoDecoder`, `VideoFrame` | ~45 (≈ 460 s) |
| 3b-8 | 15–16 | sample conversion, `AudioDecoder`, `AudioFrame` | ~47 (≈ 470 s) |
| 3b-9 | 17 | fuzzing, scheduled job, closing docs | 0 |

**Amended 2026-12-11 (owner instruction):** CI takes 30 to 40 minutes and macOS runners are scarce, so large batches are pushed instead of many small pull requests. Tasks 11–17 (rows 3b-6 to 3b-9) go up as ONE pull request from `feat/step3b-6-ffmpeg-demux`, pushed once after a whole-branch review. The rows above keep the per-task estimates; the mutation count of that pull request is measured on its whole diff and compared with the macOS budget before the push. PRs 3b-1 to 3b-5 (Tasks 1–10) are merged as #17, #20, #21, #22 and #23.

Value tables and probe mapping are split (together over 50); the build change is its own small xtask pull request,
early, so every FFmpeg-backed test runs on the final four-library build; ADR-0005 and the glossary change with the frame types. Keep `cargo test -p koma-ffmpeg` under about 2 s; split
a pull request whose `cargo mutants --list --in-diff` count passes 50.

## Test media
`crates/koma-ffmpeg/tests/media/generate.sh` (POSIX `sh`, `set -eu`, inputs in `mktemp -d`) writes the files below and
`generated.txt` (`ffmpeg -version` first line, encoders). Encoders present here (FFmpeg 8.0.1): `libx264`, `libx265`,
`libaom-av1`, `aac`, `ac3`, `flac`, `srt`, `png`. Colour tags need `setparams` (the `-color_*` output options left them unknown).
Each command adds `-y -hide_banner -loglevel error`; `V` = `-f lavfi -i testsrc2=size=320x240:rate=25:duration=2`, `S(f)` =
`-f lavfi -i sine=frequency=f:sample_rate=48000:duration=2`.

```text
cover.png     -f lavfi -i testsrc2=size=64x64:rate=1 -frames:v 1
h264-aac.mp4  V S(440) -c:v libx264 -preset veryfast -crf 30 -g 25 -keyint_min 25 -sc_threshold 0 -pix_fmt yuv420p
              -vf setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv
              -c:a aac -b:a 96k -ac 2 -movflags +faststart
h264-aac.ts   -i h264-aac.mp4 -c copy -f mpegts
hevc10-features.mkv  V S(440) S(880) -i forced.srt (two cues) -i chapters.txt (ffmetadata: "Opening" 0-1000 ms,
              "Ending" 1000-2000 ms) -map 0:v -map 1:a -map 2:a -map 3:s -map_chapters 4
              -c:v libx265 -preset ultrafast -crf 32 -pix_fmt yuv420p10le -profile:v main10
              -x265-params keyint=25:min-keyint=25:log-level=error
              -filter:v setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv
              -c:a:0 ac3 -b:a:0 192k -filter:a:0 'aformat=channel_layouts=5.1(side)'
              -c:a:1 aac -b:a:1 64k -filter:a:1 aformat=channel_layouts=stereo -c:s srt
              -metadata:s:<stream> language= and title= (a:0 eng Main, a:1 jpn Commentary, s:0 eng Signs)
              -disposition: v:0 default, a:0 default, a:1 0, s:0 forced
              -attach cover.png -metadata:s:t:0 mimetype=image/png
av1-flac.mkv  testsrc2 320x240 25 fps 1 s; sines 1000 Hz and 500 Hz (1 s) through amerge=inputs=2;
              -c:v libaom-av1 -cpu-used 8 -crf 45 -g 25 -pix_fmt yuv420p -c:a flac
sine-1000-500-s16le.raw  the same amerge, -f s16le (192,000 bytes)
channels-fr-fl.mov  sine 440 Hz and 880 Hz at 8 kHz, 0.1 s, through
              -filter_complex '[0][1]amerge=inputs=2,channelmap=map=0|1:channel_layout=FR+FL' -c:a pcm_s16le
streams-257.mkv  -i one.srt (one cue) with 257 x '-map 0:s' -c:s srt
opus.ogg      -f lavfi -i sine=frequency=440:sample_rate=48000:duration=0.5 -c:a libopus -b:a 24k
square.dsf    written by the script itself (no FFmpeg CLI writes DSD): see below
```

`square.dsf` (16,476 bytes): POSIX `sh` helpers `byte()` (`printf` with an octal escape) and `le N BYTES` (little-endian),
blocks from `dd if=/dev/zero | tr '\000' '\377'`. Header: `DSD ` chunk (size 28, file size, metadata pointer 0); `fmt `
chunk (size 52, version 1, format 0, channel type 2, channels 2, 2,822,400 Hz, 1 bit per sample = LSB first, 65,536
samples per channel, block size 4096, reserved 0); `data` chunk (size 12 + 16,384). Data: two rounds of one 4096-byte
block per channel; channel 0 repeats 64 bytes 0xFF and 64 bytes 0x00 (2,756 Hz), channel 1 repeats 128 and 128
(1,378 Hz).

Facts from scratch copies (2026-12-10, about 480 KB); Task 5 re-measures the committed files:
- MP4: 2 s, start 0. h264 320×240 yuv420p, SAR 1:1, 25/1, time base 1/12800, 50 packets, keyframes at pts 0 and 12800,
  BT.709 ×3, limited, default, `und`; aac 48 kHz stereo fltp, 1/48000, 95 packets, first pts −1024.
- TS: start 1.458667 s; video 1/90000, keyframes at 133200 (1.48 s) and 223200.
- MKV: start 0 (measured 2026-12-11 under FFmpeg 9.1: the demuxer adds the AAC stream's codec delay to its start time, so it is not −0.021 s), duration 2.021 s, time bases 1/1000 (cover 1/90000). 0 hevc Main 10 yuv420p10le 320×240 25/1,
  BT.2020 NCL/BT.2020/PQ, limited, default, **no duration**; 1 ac3 5.1(side) (FL FR FC LFE SL SR) `eng` "Main" default;
  2 aac stereo `jpn` "Commentary"; 3 subrip `eng` "Signs" forced; 4 png 64×64 rgb24 attached_pic. Chapters 0 s "Opening",
  1 s "Ending". First packet: cover, no pts; first video packet: pts 0, **no dts**. AC-3: 96,512 samples per channel (not 96,768: the decoder trims the codec delay, see the note at Task 16),
  only the centre (index 2) non-zero (peak 0.125).
- AV1: 320×240 yuv420p, 25 frames; flac stereo 48 kHz s16, 11 packets, decoding exactly to the raw file.
- DSF (checked with FFmpeg 8.0.1): `dsd_lsbf_planar`, stereo, codec sample rate 352,800 (bytes per second per channel),
  0.02322 s; decodes to 8,192 float samples per channel at 352,800 Hz, finite, peak 1.082, mean square 0.99.
- MOV: pcm_s16le, 2 channels, layout "2 channels (FR+FL)" (custom order, read from the `chan` atom; FFmpeg 9.1's
  `mov_chan.c` builds an `AV_CHANNEL_ORDER_CUSTOM` layout), 3,925 bytes. 257-stream MKV: 44,699 bytes; with
  `-max_streams 256` FFprobe logs "Number of streams exceeds max_streams parameter (256)…" and fails with "Cannot
  allocate memory". Opus: mono 48 kHz, 1,929 bytes. All clips together about 550 KB.
- First picture (8-bit; ×4 for 10-bit): red bar x 8–40, y 200–232: Y 81, U 90, V 240; blue bar x 168–200, y 200–232:
  Y 41, U 240, V 110; tolerance ±6 (±24 for 10-bit).

---

## PR 3b-1: core value types and the local source (`feat/step3b-1-core-sources`)

### Task 1: picture, colour and channel types in `koma-core`
**Files:** Create `crates/koma-core/src/media.rs`. Modify `koma-core/src/{lib.rs,source.rs}`, README.

**Produces** (re-exported; `Clone, Copy, Debug, PartialEq, Eq, Hash`; enums `#[non_exhaustive]`; no FFmpeg values):
- `PixelFormat { Yuv420p, Yuv422p, Yuv444p, Yuv420p10, Yuv422p10, Yuv444p10, Yuv420p12, Yuv422p12, Yuv444p12, Other }`
  (planar; 10/12-bit little-endian in 16 bits); `const fn bytes_per_sample(self) -> Option<usize>`;
  `const fn plane_rows(self, plane: usize, height: u32) -> Option<u32>` (luma `height`; 4:2:0 chroma `height.div_ceil(2)`,
  other chroma `height`; `None` from plane 3 and for `Other`).
- `ColourDescription { matrix, range, primaries, transfer }` (pub fields, `Default` all `Unspecified`) of
  `ColourMatrix { Unspecified, Identity, Bt709, Bt601, Bt2020Ncl, Bt2020Cl, ICtCp, Other }`, `ColourRange { Unspecified,
  Limited, Full }`, `ColourPrimaries { Unspecified, Bt709, Bt601Pal, Bt601Ntsc, Bt2020, DciP3, DisplayP3, Other }`,
  `ColourTransfer { Unspecified, Bt709, Srgb, Linear, Pq, Hlg, Other }` (`Bt709` also covers the same BT.601/BT.2020 curve).
- `ChannelPosition`: one variant per FFmpeg `AV_CHAN_*` id 0–17, 29–44 and 61–62, its name in UpperCamelCase with "Centre"
  (`FrontLeft`, `FrontRight`, `FrontCentre`, `LowFrequency`, … `FrontLeftOfCentre`, … `StereoLeft`, … `LowFrequency2`, …
  `TopSurroundRight`, `BinauralLeft` (61), `BinauralRight` (62)), plus `Unknown`.
- `SourceError::InvalidPath`: "the path cannot be used on this system".

- [x] **Tests:** `bytes_per_sample_follows_bit_depth` (`Yuv420p` 1, `Yuv444p` 1, `Yuv420p10` 2, `Yuv422p12` 2, `Other` `None`);
  `plane_rows_follow_the_subsampling` (`Yuv420p`, 241: plane 0 → 241, plane 1 → 121; `Yuv420p10` plane 2 of 240 → 120;
  `Yuv422p` plane 1 of 241 → 241; `Yuv444p12` plane 2 of 7 → 7; plane 3 and `Other` → `None`); `unspecified_colour_is_the_default`;
  `InvalidPath` in `every_error_has_a_message`.
- [x] **Implement**; README. **Commit** `feat(core): add picture, colour and channel types`.

### Task 2: `koma-sources` and safe path joining
**Files:** Create `crates/koma-sources/{Cargo.toml,README.md,src/lib.rs,src/local.rs}`. Modify root `Cargo.toml`, `Cargo.lock`.

**Produces** (`#![forbid(unsafe_code)]`, `#![deny(missing_docs)]`, workspace lints):
- `pub fn check_windows_component(component: &str) -> Result<(), SourceError>` → `Err(InvalidPath)` for a colon anywhere;
  `< > " | ? *` or U+0000–U+001F; a trailing dot or space; a reserved name, case-insensitive, compared with the text before
  the first `.` with trailing spaces removed: `CON PRN AUX NUL`, `COM1`–`COM9`, `COM¹ COM² COM³`, `LPT1`–`LPT9`, `LPT¹ LPT² LPT³`
  (Microsoft "Naming Files, Paths, and Namespaces", updated 2025-04-11, checked 2026-12-10: same list, no COM0/LPT0).
- `pub(crate) fn join(root: &Path, path: &VPath, windows: bool) -> Result<PathBuf, SourceError>`: appends each `/`-separated
  component, checked when `windows` (callers pass `cfg!(windows)`, so both sides are tested everywhere).

- [x] **Tests:** `ordinary_windows_names_are_accepted` (`movie.mkv`, `.hidden`, `CONSOLE.mkv`, `COM10.mkv`, `NULL`, `a.b.c`,
  `名前.mp4`); `unsafe_windows_names_are_rejected` (`C:`, `a.mkv:s`, `CON`, `con.txt`, `Nul.tar.gz`, `AUX`, `PRN`, `COM1`,
  `lpt9.mkv`, `COM¹`, `lpt³.txt`, `CON .txt`, `a<b`, `a>b`, `a"b`, `a|b`, `a?b`, `a*b`, `"a\u{1}b"`, `"a\u{1f}b"`, `name.`,
  `"name "`); `join_appends_components` (`/media` + `a/b.mkv` = `/media` joined with `a` then `b.mkv`, both flags);
  `join_checks_components_only_for_windows` (`Shows/CON/x.mkv`, `Title: 2/x.mkv`: `Err(InvalidPath)` / `Ok`).
- [x] **Implement**; README (AGENTS.md §8). **Commit** `feat(sources): add koma-sources path joining`.

### Task 3: the local file source
**Files:** Modify `koma-sources/{src/local.rs,Cargo.toml,README.md}`, `docs/architecture/overview.md`, progress.md.

**Produces:** `pub struct LocalSource`: `new(root: impl Into<PathBuf>)`, `open(&self, path: &VPath, interrupt: Interrupt) ->
Result<LocalFile, SourceError>` (not a regular file → `NotFound`; choosing by `path.source()` is the caller's job).
`pub struct LocalFile`: `RandomAccess` with positional reads (unix `FileExt::read_at`, windows `FileExt::seek_read`), `size()`
from current metadata. `read_retrying(interrupt: &Interrupt, read: impl FnMut() -> io::Result<usize>) -> Result<usize,
SourceError>` (checks the flag before each attempt, retries `ErrorKind::Interrupted`, maps others with `From`).

- [x] **Tests** (`tempfile`): `read_retrying_retries_a_signal` (`Interrupted` then `Ok(4)` → `Ok(4)`, two calls);
  `read_retrying_stops_when_interrupted` (flag set: no call; the closure sets it and fails with `Interrupted`: one call;
  both `Err(Interrupted)`); `read_retrying_maps_errors` (`NotFound`); `reads_a_file_at_any_offset` (bytes 0..100: at 10 →
  `Ok(4)` `[10, 11, 12, 13]`; at 98 → `Ok(2)`; at 100 → `Ok(0)`; size 100); `size_follows_a_growing_file` (append 50 → 150);
  `a_missing_file_is_not_found`; `a_folder_is_not_found`; `an_interrupted_file_stops_reading` (trigger, then clear);
  `windows_names_are_refused_only_on_windows` (`CON.mkv`: `InvalidPath` on Windows, else `NotFound`).
- [x] **Implement.** Docs and README: a read hanging inside the OS (dead mount) cannot be interrupted, so ADR-0031's bound
  does not hold and `koma-player` must not block stop, seek or shutdown on it. Overview; remove the step 2 Windows finding.
- [x] **Commit** `feat(sources): add the local file source`; PR 3b-1.

## PR 3b-2: FFmpeg build adds libswresample (`feat/step3b-2-ffmpeg-swresample`)

### Task 4: build libswresample (ADR-0038)
**Files:** Modify `xtask/ffmpeg.toml` (drop `--disable-swresample` from `common`), `xtask/src/ffmpeg/recipe.rs`,
`xtask/src/ffmpeg/build.rs` (test fixture), `xtask/README.md` (libraries built), `CONTRIBUTING.md` if it names the
libraries, progress.md. `revision` stays 2: the pin file's rule raises it only when `xtask/src/ffmpeg/` changes the build
output, and editing `ffmpeg.toml` already changes the stamp and the CI cache key (every cache rebuilds once).

Unchanged (checked 2026-12-10): the Linux link check reads only libavcodec's RUNPATH and libswresample gets the same
`--extra-ldsoflags`; the macOS check accepts any `@rpath/` dependency and `--install-name-dir=@rpath` covers the new
dylib; the Windows import-library copy stays `avutil`, `avcodec`, `avformat`, because `ffmpeg-sys-next` links only its
enabled features plus avutil (its `build.rs` `link_to_libraries`) and Koma leaves its `swresample` feature off; the DLL
sits in `bin`, which `ffmpeg env` already puts on `PATH`. The linker resolves libavcodec's new `NEEDED` entry the way it
resolves libdav1d today.

- [x] **Tests:** `config_problems_name_a_missing_swresample` (`CONFIG_SWRESAMPLE 0` in `config.h` → one problem naming
  it); `config_problems_name_a_missing_opus_decoder` (`CONFIG_OPUS_DECODER` absent from `config_components.h` → one
  problem); an unreadable `config_components.h` is a build error; the `good(os)` and `config_h(os)` fixtures gain
  `CONFIG_SWRESAMPLE 1`, and a `config_components_h()` fixture holds `CONFIG_OPUS_DECODER 1`.
- [x] **Implement:** add `("CONFIG_SWRESAMPLE", "libswresample")` to the `config.h` required list, and check
  `("CONFIG_OPUS_DECODER", "the Opus decoder")` in `config_components.h`, which the build reads next to `config.h`
  (FFmpeg writes every component define there; `config.h` has none, checked 2026-12-10, pre-flight R7). Run `cargo xtask ffmpeg build`: `.ffmpeg/install/lib` holds libswresample, `readelf -d libavcodec.so`
  lists it as `NEEDED`, `config_components.h` has `CONFIG_OPUS_DECODER 1`, and `cargo test -p koma-ffmpeg` passes.
- [x] **Commit** `build(ffmpeg): add libswresample for dsd and opus`; PR 3b-2 (the gate rebuilds FFmpeg on all three OSes).

## PR 3b-3: clips, errors and the AVIO adapter (`feat/step3b-3-ffmpeg-io`)

### Task 5: generated test clips
**Files:** Create `crates/koma-ffmpeg/tests/media/{generate.sh,generated.txt}` and the ten files. Modify `.gitignore`
(`!/crates/koma-ffmpeg/tests/media/*` after the media patterns), `docs/testing/sample-media.md`, `CONTRIBUTING.md`.

- [x] Write and run `generate.sh`; check "Test media" with `ffprobe` (format, streams, chapters, packets); fix this plan
  where the files differ. Under 1 MiB in total.
- [x] sample-media.md "Generated test clips (committed)": file, content, size, SHA-256; synthetic, MIT with the repository,
  FFmpeg used only as a tool. CONTRIBUTING: regenerating needs those encoders. **Commit** `test(ffmpeg): add generated test clips`.

### Task 6: `init`, errors and guards
**Files:** Create `src/{guard.rs,live.rs,log.rs,test_media.rs}`, `src/ffi/log.rs` in `crates/koma-ffmpeg`; move `src/ffi.rs` to `src/ffi/mod.rs`. Modify
`src/{lib.rs,error.rs}`, `Cargo.toml` (`koma-core`; dev `koma-core` with `fakes`), README, progress.md.

**Produces:**
- `FfmpegError` gains `Clone, Copy, PartialEq, Eq`, `#[non_exhaustive]` and: `Source(SourceError)` "the source failed: {0}";
  `Interrupted` "interrupted"; `InvalidData` "the data is invalid or damaged"; `UnsupportedCodec` "no decoder for this
  codec"; `TooManyStreams` "the file has more than 256 streams"; `TooManyChapters` "the file has more than 1000 chapters";
  `OutOfMemory` "out of memory"; `Ffmpeg { code: i32 }`
  "FFmpeg error {code}: {text}" (`av_strerror` via `ffi::error_text(code) -> String`).
- `from_code(code: c_int) -> FfmpegError` (`AVERROR_EXIT` → `Interrupted`, `AVERROR_INVALIDDATA` → `InvalidData`,
  `AVERROR_DECODER_NOT_FOUND` → `UnsupportedCodec`, `AVERROR(ENOMEM)` → `OutOfMemory`, else `Ffmpeg`);
  `failure(code, stored: Option<SourceError>) -> FfmpegError` (stored `Interrupted` → `Interrupted`, other stored →
  `Source`, none → `from_code`); `check(code) -> Result<c_int, FfmpegError>`. All `pub(crate)`.
- `guard::guarded<T>(fallback: T, body: impl FnOnce() -> T) -> T` (`catch_unwind(AssertUnwindSafe(body))`);
  `guard::present<T>(ptr: *const T, error: FfmpegError) -> Result<NonNull<T>, FfmpegError>`; `guard::non_null<T>(ptr: *mut T)`
  (null → `OutOfMemory`).
- `pub fn init() -> Result<Versions, FfmpegError>`: `check_runtime()`, then `av_log_set_level(AV_LOG_QUIET)` and
  `av_log_set_callback(Some(ffi::log::callback))`; idempotent.
- Stream limit (FFmpeg frees the context when `avformat_open_input` fails, and demuxers turn the refused stream into
  `AVERROR(ENOMEM)`, which damaged files also cause, or drop it silently; the only reliable sign is the error-level message
  of `avformat_new_stream`, `libavformat/options.c` 253–257; amended 2026-12-11: the Matroska demuxer also checks the limit itself and logs "Number of tracks exceeds max_streams", which counts as `TooManyStreams` too): pure `log::is_stream_limit(level: c_int, fmt: &[u8]) -> bool`
  (`level <= AV_LOG_ERROR` and `fmt` starts with `b"Number of streams exceeds max_streams parameter"`); `ffi::log`: a
  thread-local flag with `watch_stream_limit()` (clears it) and `stream_limit_hit() -> bool`, and
  `unsafe extern "C" fn callback(avcl, level, fmt, args)` whose last parameter has the type the bindings'
  `av_log_set_callback` declares on each target (`*mut __va_list_tag` on x86-64 Linux), body only `guarded((), ..)` around
  setting the flag; everything else is dropped (quiet). The callback runs on the thread that logs, which is the opening
  thread for `avformat_new_stream`.
- Test-only: `live::{opened, closed, count}`; `test_media`: one `include_bytes!` per clip, `memory(bytes) -> (Box<dyn
  RandomAccess>, Interrupt)`, fakes `Unsized` (size `None`), `Panicking` (`read_at`, `size` panic), `FailingAfter::new(bytes, limit, error)`
  (at most 4 KiB per read; reads at or past `limit` fail, reads crossing it are cut short).

- [x] **Tests:** `codes_map_to_errors` (the four codes; `AVERROR(EIO)` → `Ffmpeg { code: -5 }`); `stored_source_errors_win`
  (`failure(AVERROR_INVALIDDATA, _)`: `Some(TimedOut)` → `Source(TimedOut)`, `Some(Interrupted)` → `Interrupted`, `None` →
  `InvalidData`); `check_passes_non_negative_codes` (0, 5 → `Ok`; −1 → `Err`); `messages_carry_no_user_data` (`Ffmpeg { code:
  AVERROR_EXTERNAL }` → "FFmpeg error -542398533: Generic error in an external library"; `Source(TimedOut)` → "the source
  failed: timed out"); `guarded_returns_the_fallback_on_panic` (5 → 5; panic → −1); `null_pointers_become_errors`;
  `init_checks_versions_and_silences_ffmpeg` (`Ok(compiled_versions())`; `av_log_get_level` = `AV_LOG_QUIET`);
  `stream_limit_messages_are_recognised` (ERROR and FATAL with the text → true; WARNING with the text, ERROR with other
  text → false); `the_log_callback_notices_the_stream_limit` (after `init`: watch, `av_log(null, AV_LOG_ERROR, <the text>,
  256)` → hit; watch, another message → not hit; a message logged on another thread → not hit here);
  `TooManyStreams` in `messages_carry_no_user_data`.
- [x] **Implement**; README; progress deferred item "forward FFmpeg's log to `tracing` with redaction (ADR-0028)".
  **Commit** `feat(ffmpeg): add init and the error mapping`.

### Task 7: reading through `RandomAccess` (AVIO)
**Files:** Create `src/io.rs`, `src/ffi/io.rs`. Modify README, `docs/testing/strategy.md`, progress.md.

**Produces:**
- `pub(crate) struct IoState` (source, interrupt, position, stored error): `new(source: Box<dyn RandomAccess>, interrupt)`;
  `read(&mut self, buf: &mut [u8]) -> c_int` (flag set or `Err(Interrupted)` → store `Interrupted`, `AVERROR_EXIT`; `Ok(0)` →
  `AVERROR_EOF`; other `Err` → store, `AVERROR(EIO)`; `Ok(n)` advances); `seek(&mut self, offset: i64, whence: c_int) -> i64`
  (`AVSEEK_SIZE` → size, or `AVERROR(ENOSYS)` if unknown, position kept; else `new_position` or `AVERROR(EINVAL)`);
  `take_error(&mut self) -> Option<SourceError>`.
- `new_position(whence: c_int, offset: i64, position: u64, size: Option<u64>) -> Option<u64>` (`AVSEEK_FORCE` masked off;
  `SEEK_SET/CUR/END`; `None` below 0, above `i64::MAX`, `SEEK_END` with no size, other `whence`).
- `ffi::io::Io`: `new(state) -> Result<Io, FfmpegError>` (boxed state, `av_malloc(65536)`, `avio_alloc_context(buf, 65536, 0,
  opaque, Some(read), None, Some(seek))`); `as_ptr`; `take_error`; `clear_error` (drops the stored error; `error` and `eof_reached` to 0); `Drop`:
  `av_freep(&mut (*ctx).buffer)`, `avio_context_free`, the box. Callbacks `read`, `seek` (fallback `AVERROR_EXTERNAL`).

- [x] **Tests** (bytes 0..10): `reads_advance_and_end_with_eof` (buffers of 4: 4 `[0, 1, 2, 3]`, 4, 2, `AVERROR_EOF`);
  `a_triggered_interrupt_exits` (`AVERROR_EXIT`, stored `Interrupted`); `source_errors_are_kept` (`failing_at(4, TimedOut)`: 4,
  `AVERROR(EIO)`, `take_error()` `Some(TimedOut)` then `None`; with `Interrupted`: `AVERROR_EXIT`); `seek_answers_size_and_moves`
  (`AVSEEK_SIZE` → 10, next read from 0; `SEEK_SET` 6 → 6, reads `[6, 7, 8, 9]`; `SEEK_CUR` −2 → 8; `SEEK_END` −3 → 7;
  `SEEK_SET | AVSEEK_FORCE` 1 → 1); `an_unknown_size_is_an_error` (`Unsized`: `AVSEEK_SIZE`, `SEEK_END` negative);
  `new_position_rejects_bad_targets` (`None`: `(SEEK_SET, -1, 0, None)`, `(SEEK_CUR, 1, i64::MAX as u64, None)`,
  `(SEEK_CUR, i64::MIN, 0, None)`, `(SEEK_END, 0, 0, None)`, `(3, 0, 0, None)`; `(SEEK_END, 5, 0, Some(10))` → 15). Through
  `avio_read`/`avio_seek`/`avio_size`: `avio_reads_through_the_source` (100,000 patterned bytes equal, size 100,000);
  `a_panicking_source_does_not_unwind_into_ffmpeg` (`Panicking`: negative results, process alive); `io_is_freed`.
- [x] **Implement** (`ffi::io` dead-code `expect` naming Task 11). strategy.md §3–§4: the FFmpeg wrapper test layer, the four
  FFI rules. **Commit** `feat(ffmpeg): read through RandomAccess via AVIO`; PR 3b-3.

## PR 3b-4: time, text and value tables (`feat/step3b-4-ffmpeg-values`)

### Task 8: time and text conversions
**Files:** Create `src/time.rs`, `src/text.rs`. Modify `src/lib.rs`, progress.md (remove the `AV_NOPTS_VALUE` finding).

**Produces** (`pub(crate)`): `MICROSECONDS: Option<TimeBase> = TimeBase::new(1, 1_000_000)`;
`media_time(ticks: i64, base: Option<TimeBase>) -> Option<MediaTime>` (`None` for `AV_NOPTS_VALUE`, no base, overflow);
`media_duration(ticks, base)` (also `None` unless `ticks > 0`); `LANGUAGE_MAX = 32`, `TITLE_MAX = 1024`;
`bounded_text(bytes: &[u8], max: usize) -> String` (lossy UTF-8 of at most `max + 4` bytes, cut at the last character
boundary ≤ `max`).

- [x] **Tests:** `media_time_converts_ticks` (90,000 at 1/90000 → 1 s; −21 at 1/1000 → −21 ms; 1,458,667 µs →
  1,458,667,000 ns); `media_time_treats_nopts_as_none` (`AV_NOPTS_VALUE`; no base; `i64::MAX` at 1/1);
  `durations_must_be_positive` (40 at 1/1000 → 40 ms; 0, −5, NOPTS → `None`); `text_is_cut_at_a_character` (`b"eng"`;
  "ä"×20 at 32 → 16 "ä", at 31 → 15; 2,000 `x` at 1024 → 1,024; `b"a\xffb"` → "a\u{FFFD}b"; empty → "").
- [x] **Implement** (`expect` naming Task 10). **Commit** `feat(ffmpeg): add time and text conversions`.

### Task 9: FFmpeg value tables
**Files:** Create `src/formats.rs`. Modify `src/lib.rs`, README, progress.md.

**Produces** (keys are `sys` discriminants, e.g. `AVPixelFormat::AV_PIX_FMT_YUV420P10LE as i32`, never bare numbers):
`lookup<K: PartialEq + Copy, T: Copy>(table: &[(K, T)], key: K, fallback: T) -> T`; `pixel_format(raw: i32) -> PixelFormat` (nine
YUV formats, `LE` for 10/12-bit); `pub enum SampleKind { U8, S16, S32, S64, F32, F64 }` with `const fn bytes(self) -> usize`;
`pub struct SampleFormat { pub kind: SampleKind, pub planar: bool }`; `sample_format(raw: i32) -> Option<SampleFormat>` (12
PCM formats; `None` for `NONE`, `DSD`, unknown); `pub struct RawColour { pub matrix, pub range, pub primaries, pub transfer: u32 }`;
`colour(raw: RawColour) -> ColourDescription` — matrix RGB → Identity, BT709, UNSPECIFIED, BT470BG and SMPTE170M → Bt601,
BT2020_NCL, BT2020_CL, ICTCP; range UNSPECIFIED, MPEG → Limited, JPEG → Full (else Unspecified); primaries BT709,
UNSPECIFIED, BT470BG → Bt601Pal, SMPTE170M and SMPTE240M → Bt601Ntsc, BT2020, SMPTE431 → DciP3, SMPTE432 → DisplayP3;
transfer BT709, SMPTE170M, BT2020_10, BT2020_12 → Bt709, UNSPECIFIED, IEC61966_2_1 → Srgb, LINEAR, SMPTE2084 → Pq,
ARIB_STD_B67 → Hlg; anything else `Other`; `channel_position(id: i32) -> ChannelPosition`;
`position_at(order: u32, mask: u64, custom_id: Option<i32>, index: usize) -> ChannelPosition` (`AV_CHANNEL_ORDER_NATIVE`:
the `index`-th set bit; `AV_CHANNEL_ORDER_CUSTOM`: `custom_id`, the raw `AVChannelCustom.id` of that channel, through
`channel_position`; unspecified and ambisonic orders `Unknown`); `MAX_CHANNELS = 64`;
`channel_positions(order, count, mask, ids: &[i32]) -> Vec<ChannelPosition>` (at most `MAX_CHANNELS` entries); `has_flag(bits: i32, flag: i32) -> bool`.

- [x] **Tests:** `pixel_formats_map` (YUV420P, YUV420P10LE, YUV444P12LE; RGB24 and −1 → `Other`); `sample_formats_map` (U8 →
  `{U8, false}`, FLTP → `{F32, true}`, S64P → `{S64, true}`; DSD, −1 → `None`; `bytes` 1, 2, 4, 8, 4, 8); `colours_map`
  ((1,1,1,1) → Bt709/Limited/Bt709/Bt709; (9,1,9,16) → Bt2020Ncl/Limited/Bt2020/Pq; (0,2,2,13) → Identity/Full/
  Unspecified/Srgb; (6,0,6,18) → Bt601/Unspecified/Bt601Ntsc/Hlg; (200,7,200,200) → Other/Unspecified/Other/Other);
  `native_layouts_give_positions` (`0x60F`, 6 → FL FR FC LFE SL SR; `0x3` index 2 → `Unknown`; bit 29 → `StereoLeft`; bit 61 → `BinauralLeft`; bit 62 → `BinauralRight`; bit 63
  → `Unknown`); `custom_layouts_map_each_channel` (CUSTOM, ids `[1, 0]` → FR FL; ids 61 and 62 → `BinauralLeft`, `BinauralRight`; id 1024 (ambisonic), −1 and 999 →
  `Unknown`; ids shorter than the count → `Unknown` for the rest); `positions_stop_at_64` (count 100 → 64 entries);
  `other_orders_are_unknown` (UNSPEC, AMBISONIC); `flags_are_tested_bit_by_bit` (`(64 | 1024, 64)`
  true, `(64, 128)` false).
- [x] **Implement** (`expect` naming Task 10). README: maps; DSD arrives as float PCM from FFmpeg's decoders (ADR-0038);
  `AV_SAMPLE_FMT_DSD` appears only if raw DSD is requested, which Koma does not do. **Commit** `feat(ffmpeg): map ffmpeg formats to koma types`; PR 3b-4.

## PR 3b-5: the probe mapping (`feat/step3b-5-ffmpeg-probe`)

### Task 10: `MediaInfo` from plain probe data
**Files:** Create `src/info.rs` (public types), `src/probe.rs`. Modify `src/lib.rs`, README, progress.md.

**Produces** (public, fields `pub`, `Debug, Clone, PartialEq`): `MediaInfo { start_time, duration: Option<MediaTime>,
chapters: Vec<ChapterInfo>, streams: Vec<StreamInfo> }`; `ChapterInfo { start: MediaTime, title: Option<String> }`;
`StreamInfo { index: usize, kind: StreamKind, codec: String, time_base: Option<TimeBase>, start_time, duration:
Option<MediaTime>, language, title: Option<String>, disposition: Disposition }`; `StreamKind { Video(VideoInfo),
Audio(AudioInfo), Subtitle, Other }`; `Disposition { default, forced, hearing_impaired, visual_impaired, attached_pic: bool }`;
`VideoInfo { width, height: Option<u32>, sample_aspect_ratio, frame_rate: Option<Rational>, pixel_format: PixelFormat,
raw_pixel_format: i32, colour: ColourDescription }`; `AudioInfo { sample_rate: Option<u32>, channel_count: usize,
channel_positions: Vec<ChannelPosition> }`; `Rational { num, den: u32 }` (both > 0).
Plain data (public only under Task 17's `fuzz` feature): `ProbeData { start_time, duration: i64 (µs), chapter_count: usize,
chapters: Vec<ChapterData>, streams: Vec<StreamData> }`; `ChapterData { time_base: (i32, i32), start: i64, title:
Option<Vec<u8>> }`; `StreamData { media_type: i32, codec: String, time_base: (i32, i32), start_time, duration: i64,
disposition: i32, language, title: Option<Vec<u8>>, width, height: i32, sample_aspect_ratio, frame_rate: (i32, i32),
format: i32, colour: RawColour, sample_rate: i32, channel_order: u32, channel_count: i32, channel_mask: u64, channel_ids: Vec<i32> }` (`channel_ids`: raw custom ids,
at most 64).
`MAX_CHAPTERS = 1000`; `pub fn map_probe(data: &ProbeData) -> Result<MediaInfo, FfmpegError>` (`TooManyChapters` when
`chapter_count > MAX_CHAPTERS`; chapters with an unconvertible start dropped; empty strings `None`; index = position).

- [x] **Tests** (`sample()` mirrors the MKV's streams 0–1 and chapters): `a_full_probe_maps_every_field` (start −21 ms,
  duration 2.021 s; video 320×240, SAR 1/1, 25/1, `Yuv420p10` raw 62, Bt2020Ncl/Limited/Bt2020/Pq, "hevc", 1/1000,
  default; audio 48,000 Hz, FL FR FC LFE SL SR, "eng", "Main"; chapters (0, "Opening"), (1 s, "Ending"));
  `missing_timestamps_become_none` (NOPTS starts and durations, time base (0, 0): `None`, still `Ok`);
  `bad_numbers_become_none` (width −5, height 0, SAR (0, 1), frame rate (25, 0), sample rate −1; channel count −2 → 0, no
  positions); `dispositions_are_read_bit_by_bit` (FORCED | ATTACHED_PIC; HEARING_IMPAIRED | VISUAL_IMPAIRED; DEFAULT);
  `media_types_map_to_kinds` (SUBTITLE; DATA, ATTACHMENT, UNKNOWN → `Other`); `long_titles_and_tags_are_cut` (2,000 `x` →
  1,024; "ä"×20 language → 16; empty → `None`); `more_than_1000_chapters_is_an_error` (1001 → `Err`, 1000 → `Ok`);
  `a_chapter_with_a_bad_time_base_is_dropped`; `custom_layouts_use_their_ids` (CUSTOM, count 2, ids `[1, 0]` → FR FL).
- [x] **Implement**; drop Tasks 8–9's `expect`s; `probe` gets one naming Task 11. **Commit** 
  `feat(ffmpeg): map probe results to MediaInfo`; PR 3b-5.

## PR 3b-6: the demuxer, decoders and fuzzing (Tasks 11–17, one pull request, `feat/step3b-6-ffmpeg-demux`)

> Tasks 11–17 below were planned as PRs 3b-6 to 3b-9; they go up as this one pull request (2026-12-11, see "Pull requests and the mutation budget"). The headings of 3b-7 to 3b-9 are task groups, not separate pull requests.

### Task 11: `Demuxer::open` and `info`
**Files:** Create `src/ffi/demux.rs`. Modify `src/{lib.rs,ffi/mod.rs}`, README.

**Produces:** `pub struct Demuxer` (`Send` by `unsafe impl` with a SAFETY reason; not `Sync`): `open(source: Box<dyn
RandomAccess>, interrupt: Interrupt) -> Result<Demuxer, FfmpegError>`; `info(&self) -> &MediaInfo`; `pub(crate)
stream_parameters(&self, stream) -> Option<(*const AVCodecParameters, AVRational)>`. Open: `avformat_alloc_context`; set
`pb`, `flags |= AVFMT_FLAG_CUSTOM_IO`, `max_streams = 256`, `interrupt_callback` (opaque: the boxed `Interrupt`);
`avformat_open_input(&mut ctx, null, null, null)` (frees `ctx` on failure: own it after success);
`avformat_find_stream_info(ctx, null)`; `log::watch_stream_limit()` before `avformat_open_input`, and
`Err(TooManyStreams)` whenever `stream_limit_hit()` afterwards, success or failure (the context is dropped); copy
`ProbeData` (chapters only within the limit; for a custom order the first 64 `u.map[i].id` values read raw,
`ptr::addr_of!((*map.add(i)).id).cast::<i32>().read()`; `av_dict_get(metadata,
"language"/"title", null, 0)`, at most `TITLE_MAX + 4` bytes; `avcodec_get_name`; colours raw); `map_probe`. Errors:
`failure(code, io.take_error())`. `Drop`: `avformat_close_input`, then `Io`. FFmpeg's probe defaults stay (probesize
5,000,000 bytes, `max_analyze_duration` 0).

- [x] **Tests:** `an_mp4_is_described` (h264 320×240 25/1 `Yuv420p` BT.709 Limited default "und"; aac 48,000 Hz FL FR; 2 s,
  start 0); `a_matroska_file_is_described` (five streams' tags, dispositions, chapters; video duration `None`; cover `Video`,
  `attached_pic`, raw RGB24; start 0, not −21 ms: FFmpeg 9.1 adds the AAC codec delay to the start time (2026-12-11)); `an_mpeg_ts_file_starts_late` (1.4 s < start < 1.5 s); `av1_and_flac_are_found`;
  `garbage_is_invalid_data` (4,096 zeros); `a_failing_source_reports_its_error` (`failing_at(1000, TimedOut)` →
  `Source(TimedOut)`); `interrupt_during_probe_returns_interrupted` (flag set before; `failing_at(1000, Interrupted)`);
  `more_than_256_streams_is_an_error` (`streams-257.mkv` → `TooManyStreams`; the next open of the MP4 on the same thread
  succeeds); `a_custom_channel_order_is_kept` (MOV → FR FL); `dsd_and_opus_are_found` (DSF: "dsd_lsbf_planar", 352,800 Hz,
  FL FR; Opus: "opus", 48,000 Hz, 1 channel); `a_demuxer_is_freed` (after success and failure); `demuxer_is_send`.
- [x] **Implement**; drop the `ffi::io` and `probe` `expect`s. **Commit** `feat(ffmpeg): open a demuxer over RandomAccess`.

### Task 12: packets, active streams and seeking
**Files:** Create `src/ffi/packet.rs`, `src/demux.rs` (pure). Modify `src/ffi/demux.rs`, README, overview, progress.md.

**Produces:**
- `pub struct Packet` (`Send`): `new() -> Result<Packet, FfmpegError>`; `stream_index() -> usize`; `pts()`, `dts()`,
  `duration()` → `Option<MediaTime>` (stream time base stored by `read_packet`; `av_read_frame` leaves `AVPacket.time_base`
  unset); `is_keyframe()` (`AV_PKT_FLAG_KEY`); `data() -> &[u8]`; `Drop`: `av_packet_free`.
- `end_or_error(code: c_int, stored: Option<SourceError>) -> Result<bool, FfmpegError>` (negative code: `AVERROR_EOF` with
  nothing stored → `Ok(false)`, else `Err(failure(code, stored))`); `seek_micros(target: MediaTime) -> i64` (`div_euclid(1000)`).
- `Demuxer::read_packet(&mut self, packet: &mut Packet) -> Result<bool, FfmpegError>`: flag set → `Err(Interrupted)`
  (buffered data would hide it); `av_packet_unref`, `av_read_frame`; `Ok(true)` or `end_or_error(code, io.take_error())`.
- `Demuxer::set_active_streams(&mut self, streams: &[usize])`: listed `AVDISCARD_DEFAULT`, others `AVDISCARD_ALL`.
- `Demuxer::seek(&mut self, target: MediaTime) -> Result<(), FfmpegError>`: `io.clear_error()`, then
  `avformat_seek_file(ctx, -1, i64::MIN, ts, ts, 0)`. Only if the keyframe test fails on a clip, retry on error with
  `(ctx, -1, ts, ts, i64::MAX, 0)`. Targets are file time; accurate seeking is `koma-player`'s.

- [x] **Tests:** `end_or_error_keeps_source_errors` (EOF, `None` → `Ok(false)`; EOF, `Some(TimedOut)` → `Source(TimedOut)`;
  EOF, `Some(Interrupted)` → `Interrupted`; `AVERROR(EIO)`, `None` → `Ffmpeg { code: -5 }`); `seek_micros_rounds_down`
  (1,500,000,999 ns → 1,500,000; −1 ns and −1,000 ns → −1; 0 → 0); `an_mp4_reads_every_packet` (50 video, 95 audio, then
  `Ok(false)` twice; first video keyframe at 0; first audio −1024/48000 s); `matroska_packets_without_dts_or_pts` (cover
  first, pts `None`; first video pts 0, dts `None`, duration 40 ms); `inactive_streams_are_skipped` (MKV `&[0]`: 50 packets,
  stream 0 only); `seeking_lands_on_the_keyframe_before` (MP4 1.5 s → keyframe 1.0 s);
  `seeking_before_the_first_keyframe_lands_on_it` (TS 0 → keyframe 1.48 s; MP4 and MKV −1 s → 0);
  `reading_resumes_after_an_interrupt_and_a_seek` (MP4 behind `FailingAfter::new(MP4, 40_000, Interrupted)`: opens,
  a read gives `Err(Interrupted)`, never `Ok(false)`; seek 0 → `Ok(true)`; and flag set after 10 packets → `Err(Interrupted)`,
  clear, seek 0 → packets); `a_read_error_mid_file_reports_the_source_error` (same with `TimedOut`, MP4 and MKV);
  `a_truncated_file_ends_without_panicking` (half the MKV: opens; `Ok(false)` or an error within 1,000 reads);
  `an_unsized_source_still_demuxes` (TS behind `Unsized`); `packets_are_freed`; `packet_is_send`.
- [x] **Implement**; README; overview. Record the `cargo test -p koma-ffmpeg` time. **Commit** 
  `feat(ffmpeg): read packets and seek`; PR 3b-6.

## 3b-7 (task group in PR 3b-6): video decoding

### Task 13: the decoder core and `VideoDecoder`
**Files:** Create `src/decode.rs` (pure), `src/ffi/decode.rs`, `src/ffi/frame.rs`. Modify `src/lib.rs`, README.

**Produces:**
- `pub enum SendOutcome { Accepted, Full }`; `pub enum ReceiveOutcome { Frame, NeedsInput, EndOfStream }`;
  `send_outcome(code)` (0, `AVERROR(EAGAIN)`, else `from_code`); `receive_outcome(code)` (0, EAGAIN, `AVERROR_EOF`, else `from_code`).
- `ffi::decode::Decoder` (`Send`): `open(demuxer, stream, video: bool, threads: c_int)` via `stream_parameters` — wrong kind or index →
  `Ffmpeg { code: AVERROR(EINVAL) }`; `avcodec_find_decoder` via `present(.., UnsupportedCodec)` (libdav1d precedes the
  native AV1 decoder); `avcodec_alloc_context3`, `avcodec_parameters_to_context`, `pkt_timebase`, `thread_count`,
  `avcodec_open2`; no hardware device. `send`, `send_end` (null packet), `receive` (`avcodec_receive_frame` unreferences the
  old frame, returning buffers to the pool), `flush` (`avcodec_flush_buffers`), `name`.
- `pub struct VideoDecoder`: `open(demuxer: &Demuxer, stream: usize, threads: Option<NonZeroU32>) -> Result<VideoDecoder,
  FfmpegError>` (`None` = automatic); `decoder_name(&self) -> &str`; `send_packet(&mut self, &Packet) -> Result<SendOutcome,
  FfmpegError>` (`Full`: not taken); `send_end_of_stream(&mut self) -> Result<(), FfmpegError>`; `receive_frame(&mut self,
  &mut VideoFrame) -> Result<ReceiveOutcome, FfmpegError>`; `flush(&mut self)` (after each seek).
- `pub struct VideoFrame` (`Send`): `new()`; `width()`, `height()` (`u32`); `pts()` (`best_effort_timestamp` in the decoder's
  `pkt_timebase`, stored at receive); `is_keyframe()` (`AV_FRAME_FLAG_KEY`); `Drop`: `av_frame_free`.

- [x] **Tests:** `send_outcomes_map` (0, EAGAIN, INVALIDDATA → `Err(InvalidData)`); `receive_outcomes_map` (0, EAGAIN, EOF,
  ENOMEM → `Err(OutOfMemory)`); helper `decode_all(clip, stream)`; `h264_decodes_every_frame` (50 frames 320×240, first pts 0
  keyframe, pts increasing, "h264"); `hevc_main10_decodes` (50, "hevc"); `av1_decodes_with_libdav1d` (25, "libdav1d");
  `threads_are_accepted` (`Some(2)`: 50); `flush_after_seek_drops_old_frames` (10 frames, seek 1.5 s, flush: next pts 1.0 s);
  `a_damaged_clip_still_decodes_its_first_gop` (MP4, 64 bytes at 60 % set to 0xFF: no panic, ≥ 20 frames);
  `wrong_streams_are_refused` (audio stream, index 9); `decoders_and_frames_are_freed`; `decoder_and_frame_are_send`.
- [x] **Implement.** **Commit** `feat(ffmpeg): add the video decoder`.

### Task 14: video pictures
**Files:** Modify `src/ffi/frame.rs`, README, `docs/adr/0005-zero-copy-hw-decode-into-wgpu.md` (Proposed), `docs/glossary.md`,
progress.md.

**Produces** on `VideoFrame`: `pixel_format() -> PixelFormat`; `raw_pixel_format() -> i32`; `plane(&self, index: usize) ->
Option<Plane<'_>>` with `pub struct Plane<'a> { pub data: &'a [u8], pub stride: usize }` (length `stride × plane_rows`; `None`
for `Other`, a missing plane, a negative stride); `duration()`; `colour() -> ColourDescription` (raw reads).

- [x] **Tests:** `h264_pictures_have_planes_and_colours` (`Yuv420p`; plane 0 stride ≥ 320, length stride × 240; plane 1 120
  rows; plane 3 `None`; BT.709 Limited; 40 ms; regions ±6); `hevc_pictures_are_ten_bit_pq` (`Yuv420p10`; regions ×4 ±24 as
  little-endian `u16`; Bt2020Ncl/Limited/Bt2020/Pq); `av1_pictures_match`; `cover_art_has_no_planes` (64×64, `Other`, raw
  RGB24, `plane(0)` `None`).
- [x] **Implement.** ADR-0005: the software frames are `VideoFrame` and `AudioFrame` (the `DecodedFrame` **[Call]**); the
  hardware type is named in step 5. Glossary: "VideoFrame, AudioFrame / GpuFrame". **Commit** 
  `feat(ffmpeg): expose video frame pictures`; PR 3b-7.

## 3b-8 (task group in PR 3b-6): audio decoding

### Task 15: sample conversion
**Files:** Create `src/samples.rs`. Modify `src/lib.rs`.

**Produces:** `sample_to_f32(kind: SampleKind, bytes: &[u8]) -> f32` (native endian; U8 `(v − 128) / 128`; signed / 2^(bits−1);
F32 as is; F64 narrowed); `write_interleaved(kind, src: &[u8], first: usize, step: usize, out: &mut [f32]) -> usize` (sample
`k` to `out[first + k × step]` while in range, whole samples only, returns the count); `audio_plane_len(format:
SampleFormat, channels: usize, samples: usize) -> usize`.

- [x] **Tests:** `samples_scale_to_unit_range` (U8 0 → −1.0, 128 → 0.0, 255 → 0.9921875; S16 −32768 → −1.0, 16384 → 0.5; S32
  `i32::MIN` → −1.0, 2^30 → 0.5; S64 `i64::MIN` → −1.0, 2^62 → 0.5; F32 0.25; F64 −0.75); `packed_samples_are_copied` (S16 1000,
  −1000, 2000, −2000 → / 32768); `planes_are_interleaved` (S16 `[a0, a1]`, `[b0, b1]`, first 0/1, step 2 → `[a0, b0, a1, b1]`;
  F64 too); `writes_stop_at_the_end` (4 samples into 3 → 3; 5 bytes of S16 → 2); `plane_lengths` (S16 packed 2 ch 10 → 40;
  F32 planar 6 ch 10 → 40).
- [x] **Implement** (`expect` naming Task 16). Drop the `expect` on `SampleKind::bytes` (Task 9 names Task 16 in it): its first caller is here. **Commit** `feat(ffmpeg): convert audio samples to f32`.

### Task 16: `AudioDecoder` and `AudioFrame`
> **Measured 2026-12-11 (FFmpeg 9.1), replacing the numbers below:** the demuxer attaches a stream's codec delay (Matroska `CodecDelay`) to its first packet as `skip_samples` side data, and the decoder cuts those samples and moves the pts on. So the MKV AC3 clip decodes to 96,512 samples per channel (first frame 1,280 samples, not 96,768) and the MKV AAC clip's first decoded pts is 0, not negative; no clip gives a negative first pts. The same codec delay is added to the audio stream's start time, which is why the MKV clip starts at 0 (Task 11). See the `koma-ffmpeg` README.

**Files:** Modify `src/ffi/{decode.rs,frame.rs}`, `src/lib.rs`, README, ADR-0005, glossary, progress.md.

**Produces:** `pub struct AudioDecoder` (as `VideoDecoder`; `open(demuxer: &Demuxer, stream: usize)`); `pub struct AudioFrame`
(`Send`): `new()`, `sample_format() -> Option<SampleFormat>`, `sample_rate() -> u32`, `channel_count() -> usize`,
`channel_position(&self, index) -> ChannelPosition` (`position_at`; for a custom order the raw id of channel
`index` when `index < nb_channels`; no allocation), `sample_count() -> usize`, `plane(&self,
index) -> Option<&[u8]>` (`extended_data`, `audio_plane_len`), `pts()`, `copy_to_f32_interleaved(&self, out: &mut [f32]) ->
usize` (frames = min(samples, `out.len()` / channels); returns frames × channels; 0 if format unknown or no channels).

- [x] **Tests:** `flac_decodes_exactly` (S16 packed, 48,000 Hz, FL FR, 48,000 per channel; bytes equal the raw file, f32 =
  value / 32768); `ac3_planar_is_interleaved` (F32 planar; FL FR FC LFE SL SR; 96,512 per channel (not 96,768; 2026-12-11, see the note below); index 2 peaks 0.125 ±
  0.01, others < 0.01); `aac_decodes_to_two_channels` (F32 planar, first pts 0, not negative; 2026-12-11, see the note below); `short_buffers_take_whole_frames` (6
  channels into 13 floats → 12); `dsd_decodes_to_pcm` (DSF: F32 planar, 352,800 Hz, 2 channels, 8,192 samples per channel
  in total, all finite, mean square above 0.1 per channel; exact values are not asserted, FFmpeg 9.1 converts with
  libswresample); `opus_decodes_natively` (decoder name "opus", F32 planar, 48,000 Hz, finite, non-silent);
  `custom_layout_frames_keep_positions` (MOV: S16 packed, FR FL); `audio_decoders_and_frames_are_freed`.
- [x] **Implement**; drop Task 15's `expect`. Make `SampleFormat` and `SampleKind` `pub` and re-export them (`AudioFrame::sample_format` returns them), and make `position_at` `pub(crate)`. **Commit** `feat(ffmpeg): add the audio decoder`; PR 3b-8.

## 3b-9 (task group in PR 3b-6): fuzzing and closing docs

### Task 17: fuzz targets and the scheduled job
**Files:** Create `fuzz/{Cargo.toml,Cargo.lock,fuzz_targets/demux.rs,fuzz_targets/probe_mapping.rs}`. Modify root `Cargo.toml`
(`exclude = ["spikes", "fuzz"]`), `.gitignore` (`/fuzz/{target,corpus,artifacts}/`), `koma-ffmpeg` manifest, `lib.rs` and README,
`.github/workflows/scheduled.yml`, `CONTRIBUTING.md`, strategy.md, `docs/roadmap.md`, progress.md.

- [x] Feature `fuzz` re-exports `map_probe`, `ProbeData`, `ChapterData`, `StreamData`, `RawColour` (no new dependency). `RawColour`, `map_probe`, `ProbeData`, `ChapterData` and `StreamData` (and their fields) are `pub(crate)` today (the crate's convention) and must become `pub` under `fuzz` first.
- [x] `fuzz/` (own workspace; `libfuzzer-sys = "0.4.13"`; `koma-ffmpeg` with `fuzz`, `koma-core` with `fakes`): `demux` — bytes
  in `MemoryRandomAccess`, `Demuxer::open`, ≤ 10,000 packets, a decoder per video and audio stream fed to 8 frames;
  `probe_mapping` — `ProbeData` from `arbitrary::Unstructured` (≤ 64 streams, ≤ 2,000 chapters), then `map_probe`. Each
  runs 60 s locally without a crash (`cargo +nightly fuzz run demux -- -max_total_time=60`).
- [x] Weekly `fuzz` job in `scheduled.yml` (Linux, not blocking): the `mutants` job's FFmpeg cache and build; dated nightly;
  `cargo-fuzz@0.13.2` via `taiki-e/install-action`; clips seed the corpus; each target `-max_total_time=600`; `fuzz/artifacts/`
  uploaded on failure by `actions/upload-artifact` pinned by SHA (ADR-0030).
- [x] Docs: strategy.md fuzz row (a crash becomes a regression test); CONTRIBUTING, README (how to fuzz); verify
  register rows for any new **[Verify]** (V-43's subset was closed in 3a; V-44 notes that libswresample ships with
  libavcodec); roadmap step 3 done; progress (next: step 4; plan closed). **Commit** `test(ffmpeg): add fuzz targets and a fuzz job`; PR 3b-9 (in the one pull request, see above); run
  the job once by `workflow_dispatch`.
