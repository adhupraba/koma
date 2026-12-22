# Subtitle playback (Phase 1 Step 6c) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `koma-player` plays embedded ASS, text and bitmap subtitles and sidecar files into a ready-made RGBA canvas that follows the picture, with track selection, delay and style.

**Architecture:** `koma-ffmpeg` gains a subtitle decoder and access to codec headers and attachments. The demux thread reads every subtitle stream into a bounded packet store. A `koma-subtitles` thread owns libass, the FFmpeg subtitle decoders and sidecar loading, renders ahead of the frame queue, hands finished canvases to the UI thread through a small queue and asks for a redraw with `PlayerEvent::Subtitles`.

**Tech Stack:** Rust 2024, FFmpeg 9.1 (`ffmpeg-sys-next`), libass 0.17.5 through `koma-subs`, `koma-render` colour and layout functions.

**Spec:** [docs/superpowers/specs/2026-12-20-koma-subs-step6-design.md](../specs/2026-12-20-koma-subs-step6-design.md), sections 6.2 to 6.5, 6.7, 7 and 9. Read it with this plan.

## Scope

In 6c: everything in spec §6.7, the parts of §6.2 to §6.5 that need no GPU (decoding, libass feeding, render-ahead, canvas composition including bitmap scaling, selection, delay, style, sidecar loading), and the §7 items for the player, the test media and the subtitle render-time measurement.

Left to 6d: the `koma-render` subtitle pass and `Output.subtitles` (§6.6), uploading the dirty rectangle, stretching a stale canvas during a resize, the viewer keys and sidecar discovery (§6.8), calling `Player::set_subtitle_output` from the viewer, the subtitle pass cost measurement and the visual check V-97. 6d must also make the viewer redraw on `PlayerEvent::Subtitles` (the `matches!` in `crates/koma-viewer/src/window.rs`); without that a subtitle change while paused is not drawn. In 6c the new variant breaks no match: `viewer.rs` and `examples/play.rs` have catch-all arms and `window.rs` uses `matches!`.

## Ownership, merge order and shared files

Merge the eight pull requests in order; each starts from `main` after the previous merge. PR 6c-1 uses the current branch `feat/subs-decode`.

| Shared file | Changed in | Rule |
|---|---|---|
| `docs/progress.md`, `docs/roadmap.md`, `docs/verify-register.md` | every PR | Each PR records its own status and findings |
| `crates/koma-player/src/engine.rs` | tasks 3, 6, 10, 11 | Sequential |
| `crates/koma-player/src/core.rs`, `core/film.rs` | tasks 3, 10 | Sequential |
| `crates/koma-player/src/subtitles/` | tasks 6 to 9, 12 | Sequential |
| `crates/koma-subs/src/canvas.rs` | task 4 | Later tasks only call it |

## Global Constraints

- AGENTS.md binds every task: tests first; 100 % line and region coverage; no missed mutants; no `unwrap`, `expect` or `panic!` outside tests except documented invariants; every public item documented.
- `unsafe` only in `crates/koma-ffmpeg/src/ffi/` and `crates/koma-subs/src/ffi/`, each block with a `// SAFETY:` comment. `koma-player` keeps `#![forbid(unsafe_code)]`.
- No allocation per frame: canvases are reused; a canvas is allocated only when one is missing or the output size changes; bitmap conversion allocates once per subtitle.
- No libass or FFmpeg call and no file read on the UI thread. `Player::frame_at` only uses `try_lock`.
- Limits, each a **[Call]** recorded in the crate README: packet store 32 MiB over all tracks of a film; copied font attachments 64 MiB in total; one bitmap rectangle 3840 x 2160 pixels; decoded bitmap cues 64 MiB.
- Every pull request passes all gates alone. No public API of the player is left half wired at the end of a pull request. Code that only a later pull request uses is marked `#[cfg_attr(not(test), expect(dead_code, reason = "used from plan task N"))]`, only where the compiler would warn; task N removes the mark.
- Run `eval "$(cargo xtask ffmpeg env)"` before `cargo` on FFmpeg crates, with `TMPDIR` on disk.
- No personal data, media names or home paths in files, tests or commits. Commit messages follow AGENTS.md §6.

## Review Focus

1. **Changing subtitles while paused, with a viewer that redraws only when told.** Selecting, delay, style and the first cue after a paused seek reach the screen. Tests: `a_viewer_that_draws_only_on_events_sees_subtitles` (task 11), `a_delay_change_redraws_while_paused` (task 8).
2. **Seeking back and forth, or a demux thread that hangs.** No line appears twice or disappears, and the selection survives. Tests: `re_read_packets_are_not_stored_twice` (task 6), `evicted_and_read_again_lines_are_fed_once` (task 8), `a_hung_demux_thread_keeps_the_subtitles` (task 11).
3. **Damaged or hostile subtitle data** (truncated segment, huge rectangle, invalid UTF-8, an undecodable codec, too many fonts). The cue, font or track is dropped, playback goes on. Tests: `a_damaged_display_set_is_an_error_and_the_decoder_goes_on` (task 2), `a_rectangle_over_the_limit_is_dropped` (task 4), `a_track_that_cannot_be_decoded_is_reported_once` (task 8), `a_cue_over_the_timeline_limit_shows_nothing` (task 12).
4. **A window that is hidden, or whose shape or size differs from the video.** The subtitle is right when the window comes back and stays inside the picture rectangle. Tests: `a_hidden_window_does_not_stall_the_worker` (task 8), `layout_places_margins_around_the_letterboxed_picture`, `layout_clamps_a_huge_display_size` (task 7).
5. **A sidecar that is missing, too large or in a legacy encoding.** The track reports one `TrackFailed` or decodes; the film plays. Tests: `a_missing_sidecar_fails_only_its_track`, `a_cp1251_sidecar_is_decoded` (task 9).

## Verified facts the tasks rely on

Checked on 2026-12-22 against `.ffmpeg/src/ffmpeg-9.1`, `.ffmpeg/src/libass-0.17.5` and the repository.

- `avcodec.h`: `AVSubtitle { format, start_display_time, end_display_time, num_rects, rects, pts }` with display times in milliseconds relative to `pts` (in `AV_TIME_BASE` units); `AVSubtitleRect { x, y, w, h, nb_colors, data[4], linesize[4], flags, type, text, ass }`; `SUBTITLE_BITMAP` 1, `TEXT` 2, `ASS` 3; `avcodec_decode_subtitle2` and `avsubtitle_free`.
- `avcodec_decode_subtitle2` sets `pts` from the packet's PTS when the packet has one (`decode.c`). The PGS decoder keeps the presentation segment's PTS and returns it with the subtitle of the display segment (`pgssubdec.c`). A `.sup` file demuxes to one segment per packet (`supdec.c`); Matroska merges a display set into one packet.
- A bitmap rectangle holds `linesize[0] * h` palette indices in `data[0]` and `u32` colours `a<<24 | r<<16 | g<<8 | b` (straight alpha) in `data[1]` (`pgssubdec.c`, `dvbsubdec.c`).
- PGS gives `end_display_time = UINT32_MAX` and clears with a display set of zero rectangles (`pgssubdec.c`).
- Text decoders produce ASS lines `ReadOrder,Layer,Style,Name,0,0,0,,Text`; ReadOrder restarts at 0 after a flush (`ass.c`). Their header's `PlayResX/Y` is the scale of the positions and sizes in the lines (`srtdec.c` emits `\pos` in that scale).
- Matroska ASS packets are already in `ass_process_chunk` form; libass drops events whose ReadOrder it has seen; missing `PlayResX/Y` means 384x288 (`ass.c` of libass).
- Matroska font attachments arrive as streams of type `AVMEDIA_TYPE_ATTACHMENT` with the bytes in `extradata` and the metadata `filename` and `mimetype`; image attachments arrive as attached pictures (`matroskadec.c`).
- The MPEG-TS demuxer adds stream-id side data to its packets (`mpegts.c`), which `Packet::size` counts.
- The viewer redraws only on `PlayerEvent::Picture` or `State`, while busy or while playback is active (`window.rs`, `viewer.rs`); `Picture` also ends a scrub.
- `Core::tick` replaces a hung demux thread by calling `Core::replace` without `begin` (`core.rs`); `DemuxWorker::place` reuses the open file of the same segment (`demux.rs`); `FrameQueue::trim` drops overdue pictures while a hidden window takes none (`frames.rs`).
- The system FFmpeg 8.0.1 muxes a hand-built `.sup` file into Matroska as PGS and transcodes it to VobSub and DVB subtitles. With later segments 10 ms after the presentation segment, the `.sup` file keeps each segment's own time and the Matroska packet takes the presentation time. The pinned build has the `sup` demuxer and the `pgssub` decoder (`config_components.h`). All run or read on 2026-12-22.

## Files and Pull Request Batches

| PR | Tasks | Content | Mutants, all (of them `koma-player`) |
|---|---|---|---|
| 6c-1 `feat/subs-decode` | 1 to 3 | `koma-ffmpeg` APIs, test clips, `koma-core` types | about 100 (5) |
| 6c-2 `feat/subs-tracks` | 4, 5 | `koma-subs` bitmap and header functions, sidecar tracks | about 155 (20; `koma-subs` runs under `cargo test`) |
| 6c-3 `feat/subs-store` | 6 | packet store and demux routing | 111 (108); kept whole because the store is one unit |
| 6c-4 `feat/subs-canvas` | 7 | canvas queue, frame times, layout | 64 (64) |
| 6c-5 `feat/subs-worker` | 8 | subtitle thread for ASS and decoded text | 101 (101), kept in one pull request |
| 6c-6 `feat/subs-sidecar` | 9 | sidecar files | 32 (32) |
| 6c-7 `feat/subs-player` | 10, 11 | selection, engine wiring, player API | 49 (49) |
| 6c-8 `feat/subs-bitmap` | 12, 13 | bitmap subtitles, measurement, docs | about 45 (45) |

The cap is about 75 `koma-player` mutants per pull request, set from #61, whose macOS shards took 824 s of the 900 s budget for 37 mutants each of `koma-render`, `koma-player` and `koma-viewer`. The spec estimated 120 mutants for 6c; the design is about 600, about 365 of them in `koma-player`. Two neighbouring pull requests may be merged when `cargo mutants --list` shows at most 75 player mutants for both together.

### PR checkpoints

For every pull request:

- [ ] `git add` the new files, then `cargo mutants --list --in-diff <(git diff origin/main) | wc -l` and count the `koma-player` lines; above about 75, split the pull request.
- [ ] `cargo xtask ci --base origin/main` passes; report its output.
- [ ] Update `docs/progress.md`, the touched crate READMEs, `docs/roadmap.md` status and `docs/verify-register.md`.
- [ ] Open the pull request with the template and gate summary, post the independent review as a comment (ADR-0036), squash-merge when the ten checks are green.

---

### Task 1: `koma-ffmpeg` attachments, codec headers and packets from bytes

**Files:**
- Modify: `crates/koma-ffmpeg/src/info.rs`, `probe.rs`, `ffi/demux.rs`, `ffi/packet.rs`, `lib.rs`, `README.md`

**Interfaces (Produces):**

```rust
#[non_exhaustive]
pub enum StreamKind { Video(VideoInfo), Audio(AudioInfo), Subtitle, Attachment, Other }

/// A file attached to the container, such as a font.
pub struct Attachment<'a> { pub name: String, pub mime: String, pub data: &'a [u8] }

impl Demuxer {
    pub fn attachments(&self) -> impl Iterator<Item = Attachment<'_>>;
    /// The stream's codec header (extradata); empty when there is none or no such stream.
    pub fn codec_private(&self, stream: usize) -> &[u8];
}

impl Packet {
    /// A packet holding a copy of `data`, without times.
    pub fn from_data(data: &[u8]) -> Result<Packet, FfmpegError>;
}
// ffi/packet.rs, with its own // SAFETY: comment: every &self method only reads and every change needs &mut.
unsafe impl Sync for Packet {}
```

- [x] **Step 1: Write the failing tests.**
  - `attachment_streams_are_mapped` (`probe.rs`): media type `AVMEDIA_TYPE_ATTACHMENT` maps to `StreamKind::Attachment`; the existing "other" test uses `AVMEDIA_TYPE_DATA`.
  - `the_attached_font_is_listed` (`ffi/demux.rs`, `subs-ass-font.mkv`): exactly one attachment, name `InstrumentSans-Medium.ttf`, mime `application/x-truetype-font`, data equal to `assets/fonts/InstrumentSans-Medium.ttf`.
  - `a_file_without_attachments_lists_none` (`h264-aac.mp4`); `an_image_attachment_is_not_listed` (`hevc10-features.mkv`, whose PNG is a video stream).
  - `codec_private_of_an_ass_stream_is_its_header`: starts with `[Script Info]` and contains `[Events]`; `codec_private_of_a_missing_stream_is_empty` (index 99).
  - `a_packet_from_bytes_holds_a_copy`: data equal, `pts()`, `dts()` and `duration()` are `None`; an empty slice gives an empty packet.
  - `packets_are_shared_between_threads`: a compile-time `Sync` assertion.
- [x] **Step 2:** `cargo test -p koma-ffmpeg -- attach codec_private from_bytes` fails to compile.
- [x] **Step 3:** Implement. `name` and `mime` use the existing bounded tag reader with `TITLE_MAX`; absent tags are empty strings. `from_data` uses `av_new_packet`; a length above `c_int::MAX` is `FfmpegError` from `AVERROR(EINVAL)`, decided in a pure function with its own test. Add `_` arms or `matches!` where the new `non_exhaustive` breaks other crates.
  Because `Packet` becomes `Sync`: remove the `NotSync` check from `packet_is_send` (`ffi/packet.rs`), rewrite the `Send` SAFETY comment and the type's "cannot be shared between threads" doc, and update the `Packet` entry of the public API and the `Packet` is `Send` bullet of the invariants in `crates/koma-ffmpeg/README.md`. The new `impl` gets its own `// SAFETY:` comment.
- [x] **Step 4:** `cargo test -p koma-ffmpeg` passes.
- [x] **Step 5:** Commit `feat(ffmpeg): expose attachments and codec headers`.

### Task 2: `SubtitleDecoder` and the subtitle test clips

**Files:**
- Create: `crates/koma-ffmpeg/src/ffi/subtitle.rs` (unsafe), `crates/koma-ffmpeg/src/subtitle.rs` (decisions), `tests/media/subs-pgs.sup`, `tests/media/subs-bitmap.mkv`, `tests/media/subs-movtext.mp4`
- Modify: `ffi/mod.rs`, `ffi/decode.rs`, `lib.rs`, `test_media.rs`, `tests/media/generate.sh`, `generated.txt`, `README.md`, `docs/testing/sample-media.md`, `docs/verify-register.md`

**Interfaces (Produces):**

```rust
pub struct SubtitleDecoder;   // Send
impl SubtitleDecoder {
    pub fn open(demuxer: &Demuxer, stream: usize) -> Result<SubtitleDecoder, FfmpegError>;
    pub fn subtitle_header(&self) -> &[u8];
    /// The coded size of a bitmap subtitle picture, once the stream has given one.
    pub fn frame_size(&self) -> Option<(u32, u32)>;
    pub fn decode(&mut self, packet: &Packet) -> Result<Option<Subtitle>, FfmpegError>;
    /// Bitmap decoders are reopened; on error the old decoder stays and must not be fed further.
    pub fn flush(&mut self) -> Result<(), FfmpegError>;
}
pub struct Subtitle;          // owns the AVSubtitle; Drop calls avsubtitle_free
impl Subtitle {
    /// The presentation time in the file, from the decoder; `None` when the packets had none.
    pub fn pts(&self) -> Option<MediaTime>;
    pub fn start_offset(&self) -> MediaTime;
    /// `None` when the subtitle stays until the next one (0 or u32::MAX milliseconds).
    pub fn end_offset(&self) -> Option<MediaTime>;
    pub fn rects(&self) -> impl Iterator<Item = SubtitleRect<'_>>;
}
pub enum SubtitleRect<'a> { Ass(&'a [u8]), Bitmap(BitmapRect<'a>) }
pub struct BitmapRect<'a> {
    pub x: u32, pub y: u32, pub width: u32, pub height: u32,
    pub stride: usize, pub indices: &'a [u8], pub palette: &'a [u32],
}
```

`Decoder::open` and `stream_of_kind` take a kind (video, audio or subtitle) instead of `video: bool`, and `alloc` and `start` become `pub(super)` so `ffi/subtitle.rs` can use them.

`rect.type` is read raw (the `read_u32` pattern). `SUBTITLE_TEXT`, `NONE` and unknown values are skipped. A bitmap rectangle is skipped when a side is 0 or above 16,384, a pointer is null, `linesize[0] < w`, or `x` or `y` is negative. `palette` has `nb_colors` entries, capped at 256.

**Test clips** (added to `generate.sh`, with `-fflags +bitexact -bitexact`):
- A Python heredoc writes `subs-pgs.sup` (480 bytes, committed): 320x240; segments are `"PG"`, u32 PTS (90 kHz), u32 0, type, u16 length, body; palette entry 1 = (Y 235, Cr 128, Cb 128, A 255). Show a 64x16 object of index 1 at (40,180) at PTS 18000; clear at 72000; show a forced (flag `0x40`) 32x8 object at (100,20) at 90000; clear at 162000. In the two sets that show an object, the window, palette, object and end segments are 900 ticks (10 ms) after the presentation segment.
- `subs-bitmap.mkv`: `ffmpeg -copyts -fix_sub_duration -i subs-pgs.sup -copyts -f lavfi -i testsrc2=size=320x240:rate=25:duration=2 -map 1:v -map 0:s -map 0:s -map 0:s` with the video options of `subs-ass-font.mkv`, `-c:s:0 copy -c:s:1 dvdsub -c:s:2 dvbsub -s:s 320x240`, languages `eng`, `fre`, `ger`. Expected streams: `hdmv_pgs_subtitle`, `dvd_subtitle`, `dvb_subtitle` with cues at 0.2 to 0.8 s and 1.0 to 1.8 s.
- `subs-movtext.mp4`: the same video and `subs-srt.srt` with `-c:s mov_text -metadata:s:s:0 language=fre`.

- [x] **Step 1: Write the failing tests** (`ffi/subtitle.rs`, all through the clips unless stated).
  - `srt_gives_ass_lines_and_a_header` (`hevc10-features.mkv`): one `Ass` rect ending in `,,Sign one`; header contains `PlayResX: 384` and `PlayResY: 288`.
  - `mov_text_gives_ass_lines_and_empty_samples_give_nothing`.
  - `pgs_gives_a_bitmap_and_then_a_clear`: first set one rect (40,180,64,16), every index 1, `palette[1] >> 24 == 255`, `end_offset() == None`, `frame_size() == Some((320, 240))`; second set has no rects.
  - `vobsub_and_dvb_give_bitmaps`: one non-empty rect each at the first cue; VobSub `end_offset() == Some(591 ms)`.
  - `a_damaged_display_set_is_an_error_and_the_decoder_goes_on`: `Packet::from_data` with a truncated PGS object segment (V-102, hand-built) gives `Err` or `Ok(None)`, and the clip's next real packet still decodes.
  - `a_display_set_in_several_packets_keeps_the_presentation_time` (hand-built, one segment per packet as in MPEG-TS): `subs-pgs.sup` through its own demuxer and decoder; of the first five packets only the end segment at 210 ms gives a subtitle, and its `pts() == Some(200 ms)`.
  - `opening_a_video_stream_as_subtitles_fails`; `flush_keeps_the_decoder_usable`; `dropping_frees_every_object` (`live::count`).
  - `subtitle.rs`: table tests `end_offsets_map` (0, 600, u32::MAX) and `rect_kinds_map` (0 to 4), `bitmap_geometry_is_checked`.
- [x] **Step 2:** The tests fail to compile.
- [x] **Step 3:** Run `generate.sh`, check the streams with `ffprobe`, add the clips to `test_media.rs` with their exact sizes (`every_clip_is_included`), add `dvdsub`, `dvbsub`, `mov_text` to the encoder list.
- [x] **Step 4:** Implement the wrapper; `decode` zeroes an `AVSubtitle`, calls `avcodec_decode_subtitle2` and returns `None` when `got_sub` is 0.
- [x] **Step 5:** `cargo test -p koma-ffmpeg` passes; close V-102 (date, evidence, including the multi-packet set) in the register and progress.
- [x] **Step 6:** Commit `feat(ffmpeg): decode subtitles`.

### Task 3: `koma-core` track sources, subtitle selection event and commands

**Files:**
- Modify: `crates/koma-core/src/playable.rs`, `playback.rs`, `lib.rs`, `README.md`, `tests/properties.rs`
- Modify (compile only): `crates/koma-player/src/resolve.rs`, `demux.rs`, `core.rs`, `core/film.rs` and their tests

**Interfaces (Produces):**

```rust
pub enum TrackSource { Embedded(Vec<Option<u32>>), Sidecar(VPath) }
pub struct Track { id, kind, language /* BCP 47 */, title, default, forced, hearing_impaired: bool, source: TrackSource }
impl Track {
    /// The container stream in this segment; `None` for a sidecar.
    pub fn stream(&self, segment: usize) -> Option<u32>;
}
// PlayableError gains:
SidecarSegments { id: TrackId }      // "... a sidecar needs a playable of one segment"
// Command gains:
SetSubtitleDelay(MediaTime)          // positive shows subtitles later
SetSubtitleStyle(TextStyle)
// PlayerEvent::Tracks { video, audio, subtitle: Option<TrackId> }   (still Copy)
// PlayerEvent gains:
Subtitles                            // the subtitle to show has changed: draw once, also while paused
```

Until task 11 the player accepts the two commands without effect, reports `subtitle: None` and never sends `Subtitles`; no shipped code sends the commands before 6d.

- [x] **Step 1: Write the failing tests:** `a_track_tells_its_stream_per_segment`, `a_sidecar_track_has_no_stream`, `a_sidecar_needs_one_segment` (two segments give `Err(SidecarSegments { id })`, one gives `Ok`); extend the message table with the new error; keep `StreamCountMismatch` for `Embedded`.
- [x] **Step 2:** `cargo test -p koma-core` fails to compile.
- [x] **Step 3:** Implement. In the player: `resolve` builds `Embedded` and copies `disposition.hearing_impaired`; the demux worker uses `Track::stream`; `Film::tracks` sends `subtitle: None`; the new commands fall through the existing `_` arm.
- [x] **Step 4:** `cargo test -p koma-core -p koma-player` passes.
- [x] **Step 5:** Commit `feat(core): add subtitle track sources and commands`. Open PR 6c-1.

### Task 4: `koma-subs` header for decoded text, track reset and bitmap composition

**Files:**
- Create: `crates/koma-subs/src/bitmap.rs`
- Modify: `ass_writer.rs`, `canvas.rs`, `ffi/mod.rs`, `lib.rs`, `README.md`

**Interfaces (Produces):**

```rust
// ass_writer: everything up to and including the [Events] Format line, scaled to `play_res`.
pub fn stream_header(style: TextStyle, play_res: (u32, u32)) -> String;
/// PlayResX and PlayResY of an ASS header; 384 and 288 for what is missing or zero.
pub fn play_res(header: &[u8]) -> (u32, u32);

impl Session { pub fn reset_track(&mut self) -> Result<(), FfiError>; }  // empty track, ReadOrder check on

pub mod bitmap {
    pub const MAX_BITMAP_PIXELS: u64 = 3840 * 2160;
    pub struct BitmapImage { pub x: u32, pub y: u32, pub width: u32, pub height: u32, /* premultiplied RGBA8 */ rgba: Vec<u8> }
    impl BitmapImage {
        pub fn from_indexed(x: u32, y: u32, width: u32, height: u32, stride: usize,
                            indices: &[u8], palette: &[u32]) -> Option<BitmapImage>;
    }
}
impl SubtitleCanvas {
    /// Like `compose`, for bitmaps placed in a picture of `source` size that is scaled into `video`.
    pub fn compose_bitmaps(&mut self, images: &[BitmapImage], source: (u32, u32), video: Rect) -> Option<Rect>;
}
```

Rules: `write(cues, style)` equals `stream_header(style, (1920, 1080))` followed by the dialogue lines. Font size, outline and the vertical margin are multiplied by `play_res.1 / 1080`, the horizontal margins by `play_res.0 / 1920`; font size and outline are written with two decimals when not whole, margins rounded. `from_indexed` gives `None` for more than `MAX_BITMAP_PIXELS`. A palette index outside the palette is transparent; premultiplication is `(c * a + 127) / 255`. Sampling is bilinear over premultiplied values: for a canvas pixel `(px, py)` inside `video`, `u = (px - video.x + 0.5) * source.0 / video.width - 0.5 - image.x` (`v` alike), samples outside the image are transparent, blending is premultiplied source-over, output is clipped to the canvas and `video`, and a zero `source` or `video` side draws nothing.

- [x] **Step 1: Write the failing tests.**
  - `a_header_at_the_reference_size_is_what_write_starts_with`, `a_header_scales_with_its_play_res` (384x288: `Fontsize` 11.47 for Medium, outline 1.33, margins 10, 10, 21), `play_res_is_read_or_defaulted`.
  - `a_reset_track_forgets_events_and_read_order`: feed a chunk, reset, render shows nothing, the same ReadOrder is accepted again.
  - `indexed_pixels_become_premultiplied_rgba` (palette `0x80FF0000` gives `[128, 0, 0, 128]`), `a_rectangle_that_does_not_fit_its_data_is_dropped` (`stride < width`, short `indices`, zero side), `a_rectangle_over_the_limit_is_dropped`.
  - `bitmaps_at_scale_one_are_copied_exactly`, `bitmaps_scale_into_the_video_rectangle` (2x2 image, `video` offset (10, 20) at twice the size; every pixel against an `f64` reference in the test; nothing outside `video`), `bitmaps_blend_over_each_other_and_report_the_dirty_union`.
- [x] **Step 2:** `cargo test -p koma-subs` fails to compile.
- [x] **Step 3:** Implement as above.
- [x] **Step 4:** `cargo test -p koma-subs` passes, including the existing `ass_writer` tests.
- [x] **Step 5:** Commit `feat(subs): compose bitmap subtitles`.

### Task 5: Sidecar tracks and BCP 47 languages in `resolve`

**Files:**
- Modify: `crates/koma-player/Cargo.toml` (add `koma-subs`), `src/resolve.rs`, `src/lib.rs`, `crates/koma-viewer/src/main.rs` and `crates/koma-player/examples/play.rs` (pass `&[]`)

**Interfaces (Produces):**

```rust
/// A subtitle file the caller found next to the film.
pub struct Sidecar { pub path: VPath, pub language: Option<String>, pub title: Option<String>, pub forced: bool, pub hearing_impaired: bool }
pub fn playable(parts: &[(VPath, MediaInfo)], sidecars: &[Sidecar]) -> Result<Playable, PlayableError>;
```

Sidecars follow the embedded tracks with the next ids, `kind: Subtitle`, `default: false`. Language rule for both sources: empty or `und` becomes `None`; the part before the first `-` is mapped by `koma_subs::sidecar::language_from_token` (it also accepts English names) and the rest is kept; an unknown tag is kept in lower case.

Callers pass no sidecars until 6d; a listed sidecar track plays from task 11 on.

- [x] **Step 1: Write the failing tests:** `sidecars_follow_the_embedded_tracks`, `a_sidecar_for_two_parts_is_refused`, `languages_become_bcp_47` (`fre` to `fr`, `ger-CH` to `de-CH`, `und` and `""` to `None`, `FIL` to `fil`). Update existing expectations (`eng` to `en`, `jpn` to `ja`).
- [x] **Step 2:** fails. **Step 3:** implement; add `Sidecar` to `lib.rs`. **Step 4:** `cargo test -p koma-player` passes.
- [x] **Step 5:** Commit `feat(player): add sidecar tracks and BCP 47 tags`.
- [ ] **Step 6:** Open PR 6c-2.

### Task 6: Packet store and demux routing

**Files:**
- Create: `crates/koma-player/src/subtitles.rs` (module), `src/subtitles/store.rs`
- Modify: `src/demux.rs`, `demux/file.rs`, `demux/reading.rs`, `demux/tests.rs`, `engine.rs`, `lib.rs`

**Interfaces (Produces):**

```rust
pub(crate) const STORE_LIMIT: usize = 32 * 1024 * 1024;
pub(crate) const FONT_LIMIT: usize = 64 * 1024 * 1024;
pub(crate) const BATCH: usize = 64;
pub(crate) enum SubtitleSource {
    Ass(Arc<[u8]>),                       // codec header of "ass" and "ssa"
    Text(Box<SubtitleDecoder>),
    Bitmap(Box<SubtitleDecoder>),         // hdmv_pgs_subtitle, dvd_subtitle, dvb_subtitle, xsub
    Unsupported(PlaybackError),           // the decoder did not open
}
pub(crate) struct Font { pub name: String, pub data: Arc<[u8]> }
pub(crate) struct VideoGeometry { pub width: u32, pub height: u32, pub sample_aspect: (u32, u32),
                                  pub colour: VideoColour, pub frame_rate: Option<f64> }
pub(crate) struct StoredPacket {
    pub start: MediaTime,                 // Playable decode time: DTS, else PTS
    pub shift: i64,                       // Playable time minus file time, in nanoseconds
    pub duration: Option<MediaTime>, pub segment: usize, pub packet: Packet,
    pub number: u64, pub hash: u64,       // filled by push
}
impl SubtitleStore {
    pub(crate) fn new(limit: usize) -> Self;
    pub(crate) fn push(&self, track: TrackId, packet: StoredPacket) -> bool;   // false: a duplicate
    pub(crate) fn watch(&self, selected: Option<TrackId>, playhead: MediaTime);
    pub(crate) fn set_wake(&self, wake: Wake);                                 // woken after every change
    pub(crate) fn set_fonts(&self, fonts: Vec<Font>);                          // the first call counts
    pub(crate) fn fonts(&self) -> Vec<Font>;
    pub(crate) fn describe(&self, track: TrackId, segment: usize, source: SubtitleSource);  // the first call counts
    pub(crate) fn take_source(&self, track: TrackId, segment: usize) -> Option<SubtitleSource>;  // once
    pub(crate) fn set_video(&self, segment: usize, start: MediaTime, video: VideoGeometry);      // replaces
    pub(crate) fn video_at(&self, time: MediaTime) -> Option<VideoGeometry>;   // latest start <= time, else first
    /// Up to BATCH packets of `track` that arrived after number `after`; returns the last number copied.
    pub(crate) fn arrived(&self, track: TrackId, after: u64, out: &mut Vec<Arc<StoredPacket>>) -> u64;
    /// Up to BATCH packets with `from <= (start, number)` and `start <= to`, in that order; returns where to go on.
    pub(crate) fn window(&self, track: TrackId, from: (MediaTime, u64), to: MediaTime,
                         out: &mut Vec<Arc<StoredPacket>>) -> (MediaTime, u64);
}
// DemuxWorker::new(playable, opener, interrupt, limits, hardware, store: Arc<SubtitleStore>, tell)
```

Store rules:
- Entries per track are ordered by (start, arrival number), with an index by arrival number. A duplicate has the same track and start and the same `hash` of the data (compared first), then the same duration and bytes.
- An entry costs `packet.size()` plus 512, so side data counts. Over the limit, remove the entry whose start is farthest from the playhead, from unselected tracks first and from the selected one only when nothing else is left.
- Locking: packets, sources and the fonts and geometry each have their own mutex. No method holds two at once, the wake is notified after unlocking, and nothing calls FFmpeg, libass or the opener under a lock: readers copy `Arc`s in batches and decoders leave with `take_source`.

Demux rules:
- On opening a file: font attachments (`koma_subs::fonts::is_font_attachment`) are copied in order while their total stays within `FONT_LIMIT`, by a pure `fonts(attachments, limit) -> Vec<Font>`, and go to `set_fonts`; one `describe` follows per subtitle track with a stream in this segment.
- On every `place` (each `Go` and each following part, also when the open file is reused): the geometry of the selected video stream (`koma_render::colour::resolve` then matrix and `full_range`) goes to `set_video(segment, segment's Playable start, ...)`. The next part opens up to about 10 s early, hence the start time. A switched or re-enabled video track arrives with its own `Go`.
- `File::activate` adds all subtitle streams. While `place` or `read_to` search, subtitle packets go to a separate `File::subtitles` queue: they are never held back, never dropped and never end the search through `is_far`.
- `Reading` converts them with a copy of `Times` (so they never move the jump correction), sets `start` and `shift` and pushes them; a packet without a time, or starting at or after the part's end, is dropped. `must_wait` does not look at subtitles.
- The engine creates a new store on every `Action::Replace`, also when a hung demux thread is replaced; the old thread keeps only the old store.

- [x] **Step 1: Write the failing tests.**
  - `store.rs`: `re_read_packets_are_not_stored_twice`, `events_at_one_time_with_other_bytes_are_kept`, `the_farthest_packet_of_an_unselected_track_goes_first`, `the_selected_track_goes_last`, `side_data_counts_against_the_limit` (a packet of the `h264-aac.ts` clip: `size() > data().len()` and the cost is `size() + 512`), `batches_are_bounded_and_resume` (100 packets: 64, then 36), `a_source_is_handed_out_once`, `the_first_description_and_fonts_count`, `the_geometry_of_the_part_at_a_time_is_given`, `a_later_geometry_of_a_part_replaces_the_first`.
  - `demux/tests.rs`: `every_subtitle_track_is_read` (all three tracks of `subs-bitmap.mkv` have packets, first at 200 ms), `fonts_video_and_sources_are_described` (`subs-ass-font.mkv`: one font, 320x240, `Ass`), `fonts_over_the_total_limit_are_left_out` (limit 1), `geometry_is_set_again_for_a_reused_file`, `subtitle_packets_found_while_seeking_are_stored` (seek to 1.5 s), `a_sparse_subtitle_track_never_makes_reading_wait`.
- [x] **Step 2:** fails. **Step 3:** implement (mark the read side for task 8; `window` and the decoder inside `Bitmap` for task 12, `frame_rate` for task 9, `set_wake` for task 11). **Step 4:** `cargo test -p koma-player` passes.
- [x] **Step 5:** Commit `feat(player): store subtitle packets`.
- [ ] **Step 6:** Open PR 6c-3.

### Task 7: Canvas queue, upcoming picture times and layout

**Files:**
- Create: `crates/koma-player/src/subtitles/queue.rs`, `subtitles/layout.rs`
- Modify: `src/frames.rs`

**Interfaces (Produces):**

```rust
pub(crate) const READY: usize = 2;
/// From `from` on, in `epoch`, this is what shows; `None` shows nothing.
pub(crate) struct CanvasChange { pub epoch: u32, pub from: MediaTime, pub canvas: Option<SubtitleCanvas> }
pub(crate) struct Visible { pub canvas: Option<SubtitleCanvas>, pub epoch: u32, pub fresh: bool }
impl CanvasQueue {
    pub(crate) fn has_room(&self) -> bool;
    pub(crate) fn spare(&self) -> Option<SubtitleCanvas>;
    pub(crate) fn push(&self, change: CanvasChange);
    pub(crate) fn reset(&self);                       // waiting changes go, their canvases become spares
    pub(crate) fn collapse(&self, epoch: u32, first_waiting: MediaTime);
    pub(crate) fn free(&self);                        // drops every spare
    pub(crate) fn set_wake(&self, wake: Wake);
    /// `true` when the queue was in use: ask again. Uses try_lock only.
    pub(crate) fn take(&self, visible: &mut Visible, picture: Option<(u32, MediaTime)>) -> bool;
}
pub(crate) struct Upcoming { pub epoch: u32, pub shown: Option<MediaTime>, pub waiting: [MediaTime; ROOM], pub len: usize }
impl FrameQueue {
    pub(crate) fn upcoming(&self) -> Upcoming;
    pub(crate) fn set_follower(&self, wake: Wake);    // woken on push and take
}
pub(crate) fn layout(video: &VideoGeometry, output: Option<(u32, u32)>) -> Option<(RendererConfig, Rect)>;
```

Rules:
- `take` applies, in order, every waiting change of the picture's epoch with `from <= media`, drops changes of older epochs, and returns replaced and dropped canvases to the spares; it wakes the worker when it returns a canvas or frees room. When the picture's epoch differs from `visible.epoch` and no change applies, nothing shows. `fresh` is true only when what shows has changed.
- `collapse` drops the first waiting change while the second one is of the same epoch and has `from < first_waiting`: a hidden window has taken neither, and only the later one can still show. The dropped canvas goes back to the spares.
- `FrameQueue::take` records the shown picture's time in the queue's state. `upcoming` gives the queue's epoch, that time (only when it belongs to the epoch) and the waiting ones. `restart` keeps the follower, as it keeps the producer.
- `layout`: display size = width times sample aspect, rounded, by height, computed in `u64`. Without an output the output is the display size, scaled down with its aspect kept when a side is above `MAX_CANVAS_SIDE`, and the video rectangle is all of it, with zero margins. The video rectangle is `koma_render::layout::letterbox((width, height), sample_aspect, output)`; margins are the space around it; storage size is the display size, clamped the same way.

- [x] **Step 1: Write the failing tests:** `a_change_shows_from_its_time_on`, `late_changes_are_applied_in_order`, `an_older_epoch_shows_nothing`, `taking_never_waits` (lock held elsewhere: nothing changes and `true`), `replaced_canvases_return_and_wake_the_worker`, `passed_changes_collapse_to_the_last_one`, `a_change_for_the_shown_picture_stays_while_the_next_one_waits`, `upcoming_times_start_with_the_shown_picture`, `the_follower_is_woken_and_survives_a_restart`, `layout_places_margins_around_the_letterboxed_picture` (1920x1080 into 2560x1600: top and bottom 80), `layout_uses_the_display_size_of_anamorphic_video` (720x576 at 64:45: 1024x576), `layout_clamps_a_huge_display_size` (1000x10 at 100:1: 16384x2), `layout_of_an_empty_output_is_none`.
- [x] **Step 2:** fails. **Step 3:** implement (mark for task 8; `set_follower` and `CanvasQueue::set_wake` for task 11). **Step 4:** `cargo test -p koma-player` passes.
- [x] **Step 5:** Commit `feat(player): add the subtitle canvas queue`.
- [ ] **Step 6:** Open PR 6c-4.

### Task 8: The subtitle worker for ASS and decoded text

**Files:**
- Create: `crates/koma-player/src/subtitles/worker.rs`, `subtitles/text.rs`, `subtitles/tests.rs`
- Modify: `src/test_media.rs` (new clips), `subtitles.rs`

**Interfaces:**
- Consumes: `SubtitleStore` (task 6), `CanvasQueue`, `FrameQueue::upcoming`, `layout` (task 7), `Session`, `stream_header`, `play_res` (task 4).
- Produces:

```rust
pub(crate) enum SubtitleCommand {
    Film { number: u32, playable: Arc<Playable>, store: Arc<SubtitleStore> },
    Select(Option<TrackId>), Delay(MediaTime), Style(TextStyle), Output((u32, u32)), Close,
}
pub(crate) enum SubtitleNote {
    Changed,                                   // a forced publication is in the queue
    Failed { number: u32, track: TrackId, error: PlaybackError },
}
impl SubtitleWorker {
    pub(crate) fn new(frames: Arc<FrameQueue>, canvases: Arc<CanvasQueue>,
                      tell: impl Fn(SubtitleNote) + Send + 'static) -> Self;
}
```

Behaviour:
- `Film` drops the selection, the `Session`, the decoders and the fed set, and publishes nothing. `Delay`, `Style` and `Output` are kept across films.
- *Cue time* is the picture time minus the delay. Every comparison with packet or cue times uses it: the late-packet rule below, the store's playhead and, in task 12, the bitmap window and `at`. Only `video_at` and `CanvasChange.from` take picture times.
- Each step calls `store.watch(selection, cue time of the first upcoming picture)`. The engine wires the wake-ups in task 11: `frames.set_follower` and `canvases.set_wake` when it starts the thread, `store.set_wake` on each new store; the tests here set them by hand.
- Nothing is drawn until a track is selected and the store has a geometry. Then a `Session` is made from `layout` and the fonts are added (a font libass refuses is skipped). Before each render `video_at(time)` is asked; a changed geometry reconfigures the session, replaces the canvases and forces.
- Sources are taken with `take_source` and kept per (track, segment). A decoded packet uses its segment's decoder; ASS keeps the header of the first segment loaded.
- `Ass`: `reset_track`, `codec_private(header)`, one `chunk(data, start_ms, duration_ms)` per packet, start = packet PTS + `shift` (else `start`), duration = the packet's, else 5 s. ReadOrder is left as it is.
- `Text`: `reset_track`, `flush`, `codec_private(stream_header(style, play_res(decoder header)))`; per packet `decode`, and per `Ass` rect replace the ReadOrder field with the worker's counter (`renumber(line: &[u8], order: u64) -> Option<Vec<u8>>`). Start as for ASS plus `start_offset`; duration = `end_offset - start_offset`, else the packet's duration, else 5 s. A packet that fails to decode is skipped.
- A `Text` track remembers the (start, hash) pairs it has fed, so a line that was evicted and read again is not added twice. The set is cleared when the track is loaded again.
- Packets come through `arrived` in batches; no store lock is held while decoding or feeding.
- A style change reloads `Text` tracks; ASS keeps its own styles.
- Each step: `upcoming()`, then `collapse(epoch, first waiting)`. A new epoch, selection, delay, style, output or geometry resets the queue, forces the next publication and renders all upcoming times again; so do new packets starting at or before the cue time of the last rendered picture. Otherwise render the first time later than the last one, at `time - delay` in milliseconds, only when the queue has room; take a spare canvas or allocate one before rendering.
- Publish when forced or `Change` is not `None`: a render without images publishes `canvas: None`; otherwise `canvas.compose(frame.images(), frame.matrix(), video.colour)`. After a forced publication send `SubtitleNote::Changed`. With nothing to do, wait until woken.
- `Select(None)` and `Close` publish `canvas: None` as forced; with nothing selected every step calls `free()`, so the canvases go, also the one the UI returns later. At most four canvases exist.
- A failure of `Session::new`, `configure`, `reset_track`, `codec_private` or `SubtitleCanvas::new` tells `Failed(PlaybackError::Failed)` once per selection and publishes nothing for it; a new `Output` tries again, without telling a second failure. An `Unsupported` source tells its error once.
- Until task 12 a `Bitmap` source tells `Failed(PlaybackError::UnsupportedCodec)` once.

- [x] **Step 1: Write the failing tests** (`subtitles/tests.rs`: real clips, real libass, the worker stepped by hand with frames pushed into a `FrameQueue` as `frames.rs` tests do).
  - `an_embedded_ass_cue_is_drawn_and_cleared` (`subs-ass-font.mkv`: visible content at 400 ms, `canvas: None` at 900 ms), `an_srt_track_is_drawn_with_the_viewers_style` (yellow gives yellow pixels), `a_mov_text_track_is_drawn`.
  - `switching_tracks_draws_the_other_one_at_once`, `seeking_back_draws_the_same_canvas_again` (equal pixels), `selecting_while_paused_draws_the_cue_and_says_so`, `a_delay_change_redraws_while_paused` (delay +500 ms hides the cue at 400 ms), `unchanged_content_is_published_once`, `no_render_without_room`, `a_hidden_window_does_not_stall_the_worker` (push and `trim` without `take` across both cues; the next `take` shows the current one), `a_new_output_size_replaces_the_canvases`, `switching_off_frees_the_canvases`, `evicted_and_read_again_lines_are_fed_once`, `the_end_of_the_stream_clears_the_last_cue`.
  - `a_canvas_that_cannot_be_made_fails_the_track_once` (output 20000x20), `a_new_output_size_retries_after_a_canvas_failure`, `a_bitmap_track_is_not_supported_yet` (removed in task 12), `a_track_that_cannot_be_decoded_is_reported_once`, `renumbering_replaces_only_the_read_order`.
- [x] **Step 2:** fails. **Step 3:** implement (the module carries the `dead_code` mark until task 11; remove each mark of tasks 6 and 7 whose code is now used, and keep the others, such as the one on `window`, until first use). **Step 4:** `cargo test -p koma-player` passes.
- [x] **Step 5:** Commit `feat(player): render text subtitles ahead`.
- [ ] **Step 6:** Open PR 6c-5.

### Task 9: Sidecar files

**Files:**
- Modify: `crates/koma-player/src/subtitles/worker.rs`, `subtitles/text.rs`, `subtitles/tests.rs`

**Interfaces:** `SubtitleWorker::new(frames, canvases, opener: Opener, interrupt: Interrupt, tell)`; consumes `TrackSource::Sidecar` (task 3).

Behaviour: a selected sidecar is read whole through the opener (more than `koma_subs::text::MAX_TEXT_BYTES` is `InvalidData`) and decoded with `text::decode`. `.ass` and `.ssa` go to `load_script`; SRT, WebVTT, TTML and MicroDVD (with the video frame rate) are parsed and written with `ass_writer::write(cues, style)`. An interrupted read is tried again at the next step. Failures map to `Source`, `InvalidData` or `UnsupportedCodec` and are told once with the film number. Sidecar times are already Playable times; nothing shifts them. A style change reloads the non-ASS ones.

- [x] **Step 1: Write the failing tests:** one per format (`subs-srt.srt`, `subs-webvtt.vtt`, `subs-ass.ass`, `subs-ttml.ttml`, `subs-microdvd.sub`), `a_cp1251_sidecar_is_decoded`, `a_missing_sidecar_fails_only_its_track`, `a_too_large_sidecar_is_invalid`, `an_interrupted_sidecar_is_read_again`, `a_style_change_rewrites_a_sidecar`.
- [x] **Step 2:** fails. **Step 3:** implement. **Step 4:** `cargo test -p koma-player` passes.
- [ ] **Step 5:** Commit `feat(player): load sidecar subtitles`. Open PR 6c-6.

### Task 10: Subtitle selection, delay and style in the core

**Files:**
- Modify: `crates/koma-player/src/core.rs`, `core/film.rs`, `core/tests.rs`, `engine.rs` (arms for the new actions, filled in task 11), `player/tests.rs`

**Interfaces (Produces):** `Film.subtitle: Option<TrackId>`; actions `Action::Subtitle(Option<TrackId>)`, `Action::SubtitleDelay(MediaTime)`, `Action::SubtitleStyle(TextStyle)`; input `Input::SubtitleFailed { id: TrackId, error: PlaybackError }`.

Default selection, after the audio track is chosen: the first forced subtitle track whose language equals the audio track's (both known); else the first one marked default; else none. `SelectTrack` for subtitles tells `Tracks` and `Action::Subtitle` and never starts a new epoch. Delay and style persist across films. `Core::replace` itself pushes `Replace`, `SubtitleDelay`, `SubtitleStyle` and `Subtitle(film.subtitle)`, so the replacement of a hung demux thread in `tick` sends them too. `SubtitleFailed` tells `TrackFailed` once per selection and keeps the selection.

- [x] **Step 1: Write the failing tests:** `a_forced_track_in_the_sound_language_is_selected`, `else_the_default_subtitle_is_selected`, `else_no_subtitle_is_selected`, `choosing_subtitles_does_not_seek` (no `Go`), `subtitle_settings_reach_each_new_film`, `a_hung_demux_thread_is_replaced_with_the_subtitle_settings`, `a_failed_subtitle_track_is_told_once`. In `player/tests.rs` the `features` clip now reports its forced track as selected.
- [x] **Step 2:** fails. **Step 3:** implement. **Step 4:** `cargo test -p koma-player` passes.
- [x] **Step 5:** Commit `feat(player): select subtitle tracks`.

### Task 11: Engine wiring and the player API

**Files:**
- Modify: `crates/koma-player/src/engine.rs`, `player.rs`, `player/tests.rs`, `lib.rs`, `README.md`, `docs/architecture/overview.md`, `docs/glossary.md`

**Interfaces (Produces):**

```rust
pub struct Picture<'a> { /* existing fields */
    pub media: Option<MediaTime>,                  // the shown picture's Playable time
    pub subtitles: Option<&'a SubtitleCanvas>,
    pub fresh_subtitles: bool,                     // also true when they vanished
}                                                  // busy is also true when the canvas queue was in use
impl Player {
    /// The size of the surface the picture is shown in, in physical pixels; the video's display size until called.
    pub fn set_subtitle_output(&self, size: (u32, u32));
}
pub use koma_subs::{Rect, SubtitleCanvas};
```

The engine gains `Thread::Subtitles` (`koma-subtitles`), started with the others. On every `Replace` it sends `Film` with the new number and store before the three actions of task 10 arrive; it keeps `Output` for a restarted thread and sends `Close` on `Halt`. `SubtitleNote::Changed` becomes `PlayerEvent::Subtitles` (not `Picture`, which ends a scrub); `Failed` becomes `Input::SubtitleFailed` only when the film number is current. A crash is handled like the other workers' (ADR-0031). The README records that a text event without a duration shows for 5 s.

- [x] **Step 1: Write the failing tests** (`player/tests.rs`, add the clips to `FILES` and `koma-subtitles` to the thread names): `subtitles_follow_the_picture`, `a_film_with_a_forced_track_shows_it_without_asking`, `a_viewer_that_draws_only_on_events_sees_subtitles` (the helper calls `frame_at` only after `Picture`, `State` or `Subtitles`, while busy or while the state is active: paused, then select, then delay, then seek; the canvas is right after each), `switching_subtitles_off_clears_them`, `a_seek_never_shows_the_old_subtitle`, `stop_and_open_clear_subtitles`, `a_hung_demux_thread_keeps_the_subtitles` (`hang("koma-demux")`, past the answer time, the cue is drawn from the new store), `a_subtitle_failure_is_told_and_playback_goes_on`, `a_failure_of_the_last_film_is_ignored`, `a_crashed_subtitle_thread_is_an_error`.
- [x] **Step 2:** fails. **Step 3:** implement; remove the remaining `dead_code` marks. **Step 4:** `cargo test -p koma-player -p koma-viewer` passes.
- [ ] **Step 5:** Commit `feat(player): show subtitles with the picture`. Open PR 6c-7.

The squash message of PR 6c-7 says "send selection, delay and style again with each new demux thread".

### Task 12: Bitmap subtitles

**Files:**
- Create: `crates/koma-player/src/subtitles/bitmap.rs`
- Modify: `subtitles/worker.rs`, `subtitles/tests.rs`, `player/tests.rs`, `docs/verify-register.md`

**Interfaces:**
- Consumes: `SubtitleSource::Bitmap`, `window`, `Subtitle::pts`, `BitmapImage`, `compose_bitmaps`.
- Produces:

```rust
pub(crate) const LOOK_BACK: i64 = 60_000_000_000;     // nanoseconds of decode time
pub(crate) const LOOK_AHEAD: i64 = 1_000_000_000;     // past the latest upcoming picture time
pub(crate) const TIMELINE_LIMIT: usize = 64 * 1024 * 1024;   // bytes of RGBA
pub(crate) struct BitmapCue { pub start: MediaTime, pub end: Option<MediaTime>, pub source: (u32, u32), pub images: Vec<BitmapImage> }
impl Timeline {
    pub(crate) fn new(limit: usize) -> Self;
    pub(crate) fn push(&mut self, cue: BitmapCue, at: MediaTime);  // prunes to `at`, then applies the limit
    pub(crate) fn active(&self, at: MediaTime) -> Option<&BitmapCue>;
    pub(crate) fn clear(&mut self);
}
```

A cue is active from its start until its end, or until the next cue starts. Its start is the decoder's `pts()` plus the packet's `shift` (without one, the packet's `start`) plus `start_offset`; the end comes from `end_offset`, else the packet's duration, else none. The decode time only orders packets and bounds the window; it is never the display time. `source` is `frame_size()`, else the video's coded size. `push` forgets every cue that ended before `at`, so the look-back holds no dead images; a cue that would take the images over the limit is kept without them. `at` is the cue time of the picture being drawn (picture time minus delay). The worker decodes the packets with decode time in `[at - LOOK_BACK, cue time of the latest upcoming picture + LOOK_AHEAD]`, each once; a new epoch or an `at` before the last one flushes the decoder, clears the timeline and decodes the window again. A change is published when the active cue differs from the one last drawn, or when forced; no active cue publishes `canvas: None`. Add V-109 to the register: "60 s of packets before the playhead are enough to rebuild PGS, VobSub and DVB cues after a seek in real Matroska and MPEG-TS files **[Verify]**", resolved with the owner's files in 6d.

- [ ] **Step 1: Write the failing tests:** `bitmap.rs`: `a_cue_lasts_until_its_end_or_the_next`, `an_empty_cue_clears`, `ended_cues_are_forgotten_at_once`, `a_cue_over_the_timeline_limit_shows_nothing`. Worker: `pgs_vobsub_and_dvb_tracks_are_drawn_and_cleared` (white pixels inside (40,180,64,16) at 400 ms, none at 900 ms), `a_display_set_in_several_packets_shows_at_its_presentation_time` (the packets and decoder of `subs-pgs.sup` put into a store), `a_bitmap_cue_scales_with_the_output` (output 640x480: (80,360,128,32) within one pixel), `decoding_stops_shortly_after_the_last_upcoming_picture`, `a_negative_delay_shows_a_later_bitmap_cue` (the `subs-pgs.sup` packets stored 2 s later, delay -2 s: drawn at picture time 400 ms, not at 900 ms), `a_seek_back_rebuilds_the_bitmap`, `a_damaged_bitmap_packet_is_skipped`.
- [ ] **Step 2:** fails. **Step 3:** implement; replace the `UnsupportedCodec` answer of task 8 and remove the last marks on `window` and `Bitmap`. **Step 4:** `cargo test -p koma-player` passes.
- [ ] **Step 5:** Commit `feat(player): show bitmap subtitles`.

### Task 13: Render-time measurement and closing documents

**Files:**
- Create: `crates/koma-subs/tests/render_time.rs`
- Modify: `docs/testing/performance.md`, `crates/koma-player/README.md`, `crates/koma-subs/README.md`, `docs/progress.md`, `docs/roadmap.md`

- [ ] **Step 1:** Write the ignored test `typeset_render_time`: a generated script of 20 simultaneous events at 1920x1080 with `\pos`, `\blur2`, `\t(\frz360)` and `\k`, rendered and composed for 240 frames at 24 fps; it prints mean, 95th percentile and maximum milliseconds and asserts that content was drawn. A second ignored case, `bitmap_render_time`, composes bitmap cues into a 3840x2160 canvas with `compose_bitmaps` (a 1200x140 caption and a full 1920x1080 rectangle of noise, 240 frames each) and prints the same figures; task 4 review measured up to 118 ms for a full-frame noise rectangle, so record whether a full-frame image that changes every frame meets 41.7 ms.
- [ ] **Step 2:** `cargo test --release -p koma-subs --test render_time -- --ignored --nocapture`; record the figures, machine and date in `performance.md` and the pull request, and compare them with the 41.7 ms of a 24 fps frame. Record the ring size that spec §6.4 leaves to measurement: two waiting canvases, the memory of four canvases at 1920x1080 and 3840x2160, and that two frame intervals cover the maximum render time (else raise `READY`).
- [ ] **Step 3:** Record in `progress.md` under deferred findings: after a seek into unread parts of a file, a cue that began before the seek's keyframe is missing until the next cue; subtitle times after an MPEG-TS time jump use the correction of the sound and picture read so far; a negative delay longer than the demuxer's read-ahead shows cues late; a multi-part film uses the fonts of the first part opened. Set 6c done in `progress.md` and `roadmap.md`.
- [ ] **Step 4:** Commit `docs(subs): record step 6c results`. Open PR 6c-8.

### Rulings from the task 6 reviews (binding for tasks 8, 11 and 12)

These replace the (start, hash) fed-set and the `watch` signature where the task text differs.

- **Replaced lines (tasks 8 and 12).** The store may replace a line, or take back an evicted one at another start. The worker keeps a map from identity (segment, `start - shift`, duration, hash) to the start it fed, for text and ASS. Unknown identity: feed it and record the start. Same start: skip. Different start: mark the track stale and, after draining `arrived`, reload once (`reset_track`, clear the map, feed again from number 0, reset the canvas queue, force a render). Bitmap keeps the same map for packets decoded since the last flush and reads `arrived` as well as `window`; a known identity at another start flushes the decoder, clears the timeline and decodes the window again. Tests: a replaced line shows only at its new start (text, ASS, bitmap); an evicted line read again at another start shows once.
- **Playhead epoch (tasks 8 and 11).** `set_playhead(epoch, to)` records the epoch of the `Go`. `watch(selected, at: Option<(u32, MediaTime)>)` always updates the selection and moves the playhead only when the epoch is not older than the recorded one. The worker passes `upcoming().epoch` with the cue time, or `None` with no picture waiting. Test: `set_playhead(2, 10 s)` then `watch` with `(1, 0 s)` changes the selection and keeps 10 s.

### Rulings from the task 7 review (binding for tasks 8 and 11)

- **Canvas of another epoch (task 11).** `CanvasQueue::take` changes nothing while the queue is in use, so `visible` can still hold the canvas of an earlier epoch. `frame_at` passes the canvas on only when `visible.epoch` equals the shown picture's epoch, and reports its disappearance as fresh. Test with the lock held.
- **Change for the shown picture (task 8).** After a push, the worker reads `upcoming()` again and sends `SubtitleNote::Changed` also when the change's `from` is at or before `upcoming().shown`. Test while paused.
- **Spare of another size (task 8).** A canvas returns to the spares with the size it was made with, also after `free()`. The worker compares a spare's width and height with the configuration and drops a mismatch. Test with a visible canvas returned after an output change.
- **Far-ahead picture time (task 8).** When the newest waiting time is earlier than the last rendered one in the same epoch, the worker resets the queue and renders again, so that one wrong time does not stall the subtitles.

### Ruling from the task 8 review (binding for task 8)

This replaces "ReadOrder is left as it is" in the `Ass` bullet of task 8.

- **ASS in a film of several parts.** All parts share one `libass` track, which drops a `ReadOrder` that it has seen, and each part counts from 0. Segment 0 is fed unchanged. A later segment is fed `segment * 2^20` plus the original `ReadOrder` cut to 20 bits; a field that is no number is fed unchanged. The arrival counter of decoded text is not used, so that the repeats within a part are still dropped. Test: the same packets as segments 0 and 1, the second shifted, show both cues.

## Rulings

The plan review of 2026-12-22 found all nine sound; the tasks above follow them.

| # | Question | Ruling |
|---|---|---|
| 1 | Spec §6.7 deduplicates stored packets by (track, pts), but ASS files hold many events at one time | A duplicate is the same track, start, duration and bytes (task 6) |
| 2 | libass drops repeats by ReadOrder, but FFmpeg's text decoders restart ReadOrder after a flush | The worker renumbers decoded lines and feeds each stored line once (task 8) |
| 3 | §6.2 says to load the decoder's `subtitle_header` and also that the viewer's style overrides its default style | Take only `PlayResX/Y` from the decoder's header and write Koma's style at that scale (tasks 4 and 8) |
| 4 | §7 expects PGS to be testable only by unit tests; the system FFmpeg can build PGS, VobSub and DVB clips from a hand-built `.sup` | Generate all three clips and close V-102 (task 2) |
| 5 | §6.7 lists BCP 47 under `koma-core`, but the language table is in `koma-subs` | Normalise in `koma-player::resolve`; unknown codes stay. FFmpeg reports Matroska's implicit `eng` and does not read `LanguageBCP47` (task 5) |
| 6 | Should a crash of the subtitle thread stop the film | Yes, like every worker: ADR-0031 already says so (ADR-0031, task 11) |
| 7 | The canvas needs the output size, which the spec does not route | A `Player` method, not a `koma-core` command: it is presentation state (task 11) |
| 8 | §6.4 speaks of a ring of 2 to 3 canvases | Two waiting changes plus the visible and the drawn one: at most four canvases, about 133 MB at 3840x2160 (tasks 7 and 13) |
| 9 | A text event without any duration | Show it for 5 s; the player README says so (tasks 8 and 11) |
