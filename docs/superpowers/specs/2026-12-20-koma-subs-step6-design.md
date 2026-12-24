# Phase 1 step 6: `koma-subs` and subtitles in the player — design

- **Date:** 2026-12-20
- **Status:** approved by the owner on 2026-12-20 ("go ahead with step 6", including the 6a–6d split); the owner left the "how"
  to Claude. The calls Claude made are marked **[Call]** and listed in section 12.
- **Roadmap:** [phase 1 step 6](../../roadmap.md#phase-1--core-player-and-library-local--smb), "`koma-subs` (embedded, sidecar, ASS)"
- **Builds on:** [ADR-0015](../../adr/0015-subtitle-stack.md) (subtitle stack; partly superseded by ADR-0052, section 4),
  [ADR-0026](../../adr/0026-security-model.md) (untrusted input, 16 MiB text limit, fuzzing),
  [ADR-0025](../../adr/0025-video-and-ui-composition.md) (subtitles drawn into the picture in linear light),
  [ADR-0002](../../adr/0002-rust-first-ffi-policy.md) and [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md)
  (FFI and `unsafe` places), [ADR-0032](../../adr/0032-ffmpeg-build-and-shipping.md) (pinned native builds),
  [ADR-0045](../../adr/0045-gpu-code-tested-against-a-reference.md) (GPU reference tests),
  [ADR-0050](../../adr/0050-mutation-budget-900-s-and-in-place-ci.md) (mutation budget),
  [design doc §7.1, §7.4, §7.6](2026-12-01-koma-design.md#76-subtitles--adr-0015), [UI spec, player](../../design/ui-spec.md),
  [step 4 design](2026-12-12-koma-player-step4-design.md), [step 5 design](2026-12-13-koma-render-step5-design.md)
- **Research (2026-12-20):** versions, licences and hashes below were checked by Claude against the upstream release
  pages and the downloaded tarballs; see section 11 for what is still **[Verify]**.

## 1. Intent
Films play with picture and sound, but no subtitle is shown: `koma-player` drops subtitle packets
(`File::activate` activates video and audio only) and `Film::select` refuses subtitle tracks. Step 6 makes subtitles
appear in the picture with the fidelity the owner expects from a premium player: embedded text and bitmap tracks,
sidecar files found next to the film by the patterns in the owner's library, and styled ASS (anime typesetting,
signs, karaoke) rendered as its authors intended, with the user's size, colour, background and delay settings for plain
text formats. `koma-viewer` gets keys to try it on real files; the Settings and player menus arrive with the interface
(steps 7 and 11).

## 2. Goals, non-goals, anti-goals
**Goals**
- Embedded text tracks (SubRip, ASS/SSA, WebVTT, mov_text, MicroDVD and the other text decoders in Koma's FFmpeg
  build) and bitmap tracks (PGS, VobSub, DVB) show at the right time, at every speed, after seeks and pauses.
- Sidecar files: SRT, WebVTT, SSA/ASS, TTML and MicroDVD, found by the design doc's patterns (section 6.3), with
  language, forced and SDH flags; legacy encodings (Windows-1252, CP1251, Shift_JIS, GBK, Big5, UTF-16) decoded.
- ASS rendered through libass with its full feature set, including fonts attached to Matroska files.
- Switching between subtitle tracks, or turning them off, is instant: no seek, no audio gap, no missed cue.
- Subtitle delay (positive and negative), and the UI spec's style settings for non-ASS text: size Small, Medium,
  Large (`type-subtitle` 24 / 32 / 42 logical px), white or yellow, 5 px outside stroke or a dark box.
- Text is drawn at the output resolution (sharp at any window size), composited in linear light at SDR white.
- No frame drop or late frame caused by subtitles in the 4K playback test; no libass, decode or file work on the UI thread.

**Non-goals (later steps or phases)**
- OpenSubtitles search and download, "Get more…" (phase 2, client in `koma-metadata`).
- Settings screen, player menus and the Slint preview (steps 7 and 11; the view-model data they need is built here).
- Closed captions carried inside the video stream (EIA-608/708), teletext, secondary (dual) subtitles, automatic sync.
- Remembering the chosen track and delay per title (needs `koma-db`, step 9).
- Shipping native libraries in installers: packaging bundles no native library yet, FFmpeg included (V-44). The libass
  stack joins FFmpeg when shipping is built; step 6 builds and tests it in CI and the development tools.

**Anti-goals**
- Subtitles that flicker, jump on track change, lag the picture by a frame or appear blurred or aliased.
- A second text renderer to maintain next to libass, or a second copy of FreeType in the process on Linux.
- Any GPL code; FriBidi (LGPL-2.1) linked statically.
- Parsing untrusted SRT, WebVTT, TTML or MicroDVD text in C (ADR-0026). ASS is the exception by design: libass parses
  it, as it must for embedded ASS anyway; Koma fuzzes the bridge and the 16 MiB limit applies before libass sees a file.

## 3. Constraints (verified 2026-12-20)
- **libass 0.17.5** (ISC; 2026-06-24) is the newest release. It needs FreeType, HarfBuzz and FriBidi, and a system font
  provider: fontconfig on Linux, DirectWrite on Windows, Core Text on macOS. Without a provider there is no per-glyph
  fallback (CJK, Arabic and emoji show as boxes), so Koma keeps the providers. libass has no internal locking and
  documents no thread safety: one library, renderer and its tracks belong to one thread. An `ASS_Image` list stays
  valid only until the next `ass_render_frame` call, which also reports whether the output changed.
- **Licences:** libass ISC, FreeType under the FreeType Licence (credit in the documentation), HarfBuzz "Old MIT"
  (plus MIT for its `ms-use` tables), FriBidi LGPL-2.1-or-later (shared library only, licence text and source offer,
  like FFmpeg), fontconfig HPND-style. All MIT-compatible under ADR-0010 when FriBidi is dynamic. This closes V-29.
- **Build systems:** libass supports Meson since 0.17.2, but a shared Meson build on Linux and macOS exports internal
  symbols (upstream warns it is "not suitable for distribution"); on Windows Meson writes a `.def` file and is the only
  MSVC build. FreeType, HarfBuzz 15 and FriBidi build with Meson; HarfBuzz no longer ships autotools. x86_64 needs NASM
  for libass's assembly (`-Dasm=enabled` makes a missing NASM fail instead of silently building a slower library).
- **Linux:** Koma's Linux binary already loads the system fontconfig and FreeType through Skia (CI installs
  `libfontconfig1-dev` and `libfreetype-dev`). The Flatpak runtime ships fontconfig, FreeType, HarfBuzz and FriBidi but
  not libass; the AppImage exclude list treats all four as host libraries.
- **FFmpeg** (Koma's build): 22 subtitle decoders are enabled, including ass, ssa, subrip, srt, webvtt, movtext,
  microdvd, pgssub, dvdsub, dvbsub. Text decoders output ASS event lines plus an ASS header (`subtitle_header`);
  bitmap decoders output 8-bit indexed rectangles with an RGBA palette. `avcodec_decode_subtitle2` is the API
  (FFmpeg 9.1 headers, avcodec.h:2355); Matroska font attachments are `AVMEDIA_TYPE_ATTACHMENT` streams with the
  bytes in `extradata` and `filename`/`mimetype` tags.
- **Rust crates (new to the runtime tree):** `encoding_rs` 0.8.44 ((Apache-2.0 OR MIT) AND BSD-3-Clause) and
  `chardetng` 1.0.0 (Apache-2.0 OR MIT; the 1.0 API takes `Iso2022JpDetection` and `Utf8Detection` arguments; it
  does not detect UTF-16, so a BOM and NUL-pattern check runs first). `roxmltree` 0.21.3 (MIT OR Apache-2.0, already in
  the tree through Slint's SVG support; rejects DTDs by default, caps entity expansion, has `nodes_limit`).
- **Current code** (section 7 maps each change): no directory listing in `koma-sources`; `Track.streams` cannot name a
  sidecar; `PlayerEvent` derives `Copy`; `Picture` does not expose its media time; a redraw happens only when a new
  frame arrives; `StreamKind` is not `#[non_exhaustive]`.
- **Mutation budget:** 15 minutes per shard on each OS. Pure Rust tolerates about 150–200 mutants per PR; any
  `koma-render` change is bounded by Windows (WARP), where step 5c PRs stayed well under about 70 mutants.

## 4. Approaches considered
**How text is rendered** (ADR-0015 named `cosmic-text`/`swash` for plain text and libass for ASS, behind a renderer trait):
1. **libass renders every text subtitle (chosen [Call]).** Koma's Rust parsers turn sidecar files into cues, Koma writes
   them as ASS events with a style built from the user's settings, and libass draws them, as it draws native ASS.
   Embedded text tracks reach libass as ASS events from FFmpeg's decoders. One renderer, one font stack per OS (on Linux
   the system's), per-glyph fallback through the OS, bidi and complex scripts through HarfBuzz and FriBidi, outlines
   and boxes through ASS `BorderStyle`. No renderer trait (one implementation).
2. **Own Rust renderer for plain text plus libass for ASS** (ADR-0015 as written, with `parley` + `swash` instead of
   `cosmic-text`, whose newest release would add a second set of font crates). Rejected: two renderers to keep
   visually identical, a glyph atlas and outline rasteriser to build and test, a second font-fallback system next to
   libass's; nothing it draws is better than libass for subtitles.
3. **Own Rust renderer for everything**, ASS included. Rejected: no mature pure-Rust ASS renderer exists (rassa is
   experimental); ADR-0015 already rejected writing one now.

The cost of approach 1: plain subtitles depend on the libass stack building on every OS. That stack is a pinned
native build like FFmpeg's, so the risk is the same kind Koma already carries. ADR-0052 records the choice and
supersedes ADR-0015 (section 4 lists what it keeps).

**Where embedded packets wait** (the demuxer reads up to 10 s ahead of the picture):
- **A subtitle packet store for all subtitle streams (chosen [Call]).** The demuxer keeps every subtitle stream active
  and puts its packets into one bounded store, by track; switching tracks takes the selected track's packets from the
  store, so the cues already read are not lost and nothing seeks.
- Re-seek on switch, as audio does: rejected, a visible and audible hitch on every change.
- Route only the selected stream: rejected, a switch would miss the up to 10 s already read.

**Where libass runs**
- **A subtitle thread that renders ahead (chosen [Call]).** It renders for the presentation times of the frames already
  waiting in the frame queue, so the UI thread only picks a finished canvas and uploads it. Rendering on the UI thread
  was rejected (typeset ASS can take several milliseconds), and so was rendering one frame late (cues would lag).

**Parts and order (owner approval of 2026-12-20).** Four parts, each a pull request (or two, if its mutant count asks):

| Part | What | Depends on |
|---|---|---|
| **6a** | `koma-subs` crate: encoding detection, SRT, WebVTT, TTML, MicroDVD parsers, cue-to-ASS writer, sidecar matching; directory listing in `koma-sources`; fuzz targets. Pure Rust. | — |
| **6b** | The libass stack in `xtask` (pins, recipes, checks, CI caches, Flatpak module, notices); the libass FFI module in `koma-subs` and the subtitle canvas. ADR-0052. | crate skeleton from 6a |
| **6c** | `koma-ffmpeg` subtitle decoder, attachments and codec header; `koma-core` track and command changes; `koma-player` packet store, subtitle thread, selection and delay. | 6a, 6b |
| **6d** | `koma-render` subtitle pass with its f64 reference and measurement; `koma-viewer` keys, sidecar discovery before `Open` and redraws; end-to-end check on real files. | 6c |

6a and 6b are built in parallel on separate branches (disjoint files once the crate skeleton is in `main`); the
`koma-ffmpeg` and `koma-core` parts of 6c can start while 6b is in review.

## 5. ADR-0052: subtitles rendered through libass (supersedes ADR-0015, and ADR-0026 in part)
Written as part of 6b and accepted with this spec. It keeps from ADR-0015: own Rust parsers for text files; bitmap
formats through FFmpeg; sidecar matching from real layouts; OpenSubtitles in `koma-metadata`; drawing by
`koma-render`; the Settings preview with Slint `Text`; no GPL auto-sync. It changes: every text subtitle is rendered by
libass (no `cosmic-text`/`swash` renderer, no renderer trait); embedded text tracks are decoded by FFmpeg's subtitle
decoders into ASS events (the container is already parsed by FFmpeg); ASS sidecar files are parsed by libass itself
(ADR-0026's table is amended: "SSA/ASS files: parsed and rendered by libass"); on Linux the system's fontconfig,
FreeType, HarfBuzz and FriBidi are used and only libass is built; on Windows and macOS the whole stack is built and
bundled. It supersedes in part ADR-0026's input table (the text-subtitle row: SSA/ASS files are parsed by libass; the
other text formats stay with Koma's parsers) and records why the subtitle face ships as static font files although
ADR-0017 needs none for Slint (libass 0.17 picks no instance from a variable font). Design doc §7.6 is updated in the
same pull request.

## 6. Design

### 6.1 `koma-subs` (new crate, `#![deny(unsafe_code)]`, one `#[allow(unsafe_code)] mod ffi`)
Modules (exact layout left to the builder):
- `text` — bytes to `String`: UTF-8 (BOM or valid), UTF-16 LE/BE (BOM, or the NUL pattern of BOM-less UTF-16 in the
  first 4 KiB), otherwise `chardetng` with `encoding_rs`. Input over 16 MiB is refused (ADR-0026) before decoding.
- `cue` — `Cue { start: MediaTime, end: MediaTime, text: Vec<Span>, position: Option<Placement> }`; spans carry
  italic, bold, underline, colour and line breaks; placement carries what WebVTT and TTML can say (line, position,
  alignment) that ASS can express. Parsers are lenient where real files are sloppy (missing blank lines, comma or dot
  millisecond separators, BOMs, stray `<font>` tags) and skip a cue that cannot be timed and refuse a file only when it has content but no valid cue; cues are sorted by start and
  overlapping cues are kept.
- `srt`, `webvtt`, `ttml` (`roxmltree`, DTD refused, node limit), `microdvd` (frame-based; the frame rate comes from
  the `{1}{1}fps` line or the video's frame rate) — each `parse(&str) -> Result<Vec<Cue>, ParseError>`.
- `ass_writer` — cues to an ASS script in memory: `[Script Info]` with `PlayResX/Y`, one `Default` style from
  `TextStyle` (section 6.5), events with escaped text (`{`, `}`, `\\` and leading spaces) and override tags for spans and
  placement.
- `sidecar` — pure matching: given the film's file name and the names in its folder and in `Subs/` (case-insensitive
  on the folder name), return `SidecarTrack { name, language, forced, hearing_impaired, format }` in a stable order
  (language, then forced, then SDH, then name).
- `ffi` — the libass bridge (section 6.4).
- `canvas` — the subtitle canvas the renderer uploads (section 6.4).

### 6.2 Formats and the paths cues take
| Source | Parsed by | Reaches libass as |
|---|---|---|
| SRT, WebVTT, TTML, MicroDVD sidecar | Koma's Rust parsers | ASS script written by `ass_writer` (`ass_read_memory`) |
| SSA/ASS sidecar | libass | the file bytes, after `text` decoding to UTF-8 (`ass_read_memory`) |
| Embedded ASS/SSA | — | codec header (`ass_process_codec_private`) plus each packet (`ass_process_chunk` with its pts and duration) |
| Other embedded text (subrip, webvtt, mov_text, microdvd, …) | FFmpeg decoder | the decoder's `subtitle_header`, then its ASS event lines (`ass_process_chunk`); the user's style overrides the decoder's default style |
| Embedded bitmap (PGS, VobSub, DVB) | FFmpeg decoder | not libass: indexed rectangles + palette, converted to premultiplied RGBA once per subtitle and scaled into the video rectangle on the canvas |

### 6.3 Sidecar discovery
`koma-sources` gains `LocalSource::list(&self, dir: Option<&VPath>) -> Result<Vec<Entry>, SourceError>` (`None` lists the
source root, which is the film's folder in `koma-viewer`, because a `VPath` cannot name the root; names and file/folder kind; same safe join and Windows component checks as `open`; no paths in errors). Patterns (design doc §7.6):
`<video>.srt`, `<video>.<lang>.srt`, `<video>.<lang>.forced.srt`, `<video>.<lang>.sdh.srt` / `.hi.`, `Subs/<Language>.<lang>.srt`,
`Subs/<Language>.srt`, `Subs/Forced.<lang>.srt`, `Subs/SDH.<lang>.HI.srt`, `Subs/<lang>.srt` — and the same with
`.ass`, `.ssa`, `.vtt`, `.ttml`/`.dfxp`, `.sub` (MicroDVD only; VobSub `.idx/.sub` pairs are out of scope). A `.sub`
file is judged by parsing its whole decoded head, the first 4096 bytes, as MicroDVD with a stand-in frame rate: it is
refused when the head cannot be decoded or is blank, or when the parser calls it malformed, which it does only when no
line gives a cue or a bad cue time and some line is not MicroDVD. One usable line anywhere in the head is enough. `<lang>` is an ISO 639-1/2 code; `<Language>` an English language name
(table in the crate). A file that matches no pattern but sits next to the film with its stem and a subtitle extension
is still offered, without a language.

Discovery runs **before `Open`, in the caller** **[Call]**: `koma-viewer` now (and the library scan later, which already
lists folders) lists the film's folder and `Subs/` with `LocalSource::list`, asks `koma-subs::sidecar` which names
match, and passes the matches to `resolve::playable(parts, sidecars)`, which appends them as subtitle tracks after the
embedded ones and assigns their `TrackId`s. A `Playable` stays immutable; `koma-player` keeps reading files only
through its `Opener` and gains no `koma-sources` dependency. A sidecar's times are Playable times; in phase 1
`resolve` refuses sidecars for a Playable with more than one segment (per-part sidecars such as CD1/CD2 come with
multi-part titles later).

### 6.4 libass bridge and the subtitle canvas
- **`Library`** (`ASS_Library`), **`Renderer`** (`ASS_Renderer`) and **`Track`** (`ASS_Track`) owners in `ffi`,
  each freed in `Drop`, counted by a test-only live counter (as `koma-ffmpeg::ffi`); none is `Send` except as a whole
  `Session` moved once to the subtitle thread. Fonts: Matroska attachments with a font MIME type or extension are added
  with `ass_add_font`; `ass_set_fonts` uses the system provider with `default_family` = the bundled default face
  (section 6.5); the first call with fontconfig may build a cache, so it runs on the subtitle thread, never the UI thread.
- **Frame size:** `ass_set_frame_size` = output size in physical pixels; `ass_set_storage_size` = the video's
  display size; margins so cues sit in the video rectangle (letterbox bars are not used for subtitles in phase 1
  **[Call]**: the UI spec moves subtitles up and left when controls or panels show, which the viewer and later the
  player handle by shifting the canvas).
- **Colour matrix:** when a script's `YCbCrMatrix` names a matrix other than the video's (and is not `None`), each
  image's colour is adjusted once as libass's header describes (the full matrix conversion), in Rust, before blending.
- **Canvas:** one `SubtitleCanvas` per output size — premultiplied RGBA8 in sRGB encoding, gamma-space blending as libass
  and VSFilter assume — with the bounding box of what changed. `ass_render_frame`'s change flag (0 none, 1 position,
  2 content) skips work when nothing changed. Buffers are reused: no allocation per frame once sizes are stable.
  Bitmap subtitles are blended into the same canvas with bilinear scaling from the stream's video size.
- **Render-ahead:** the subtitle thread keeps the canvases for the next presentation times it is asked for (the frame
  queue's pts, shifted by the delay) in a small ring (2–3 canvases **[Call]**, exact count left to the builder after
  measurement); the UI thread takes the one for the picture it shows, without locks on the hot path beyond the ring's
  handoff (an `Arc` swap or a lock-free slot, as `FrameQueue` does).

### 6.5 Style settings and the default face
- `TextStyle { size: Small | Medium | Large, colour: White | Yellow, background: Outline | Box }`.
- **Size [Call]:** the `type-subtitle` sizes (24 / 32 / 42) are font sizes (em, as in Slint and CSS) for the video
  rectangle of the mock-up's player screen; the drawn size scales with the height of the video rectangle, so text keeps
  its proportion to the picture in a small window and in full screen (as players do). The reference height is read from
  the mock-up's player and written next to the token. ASS `Fontsize` is converted from the em size with the face's
  metrics (libass sizes fonts by ascent plus descent), so the Settings preview in Slint and the player match.
- **Outline and box:** outline 5 px at the reference size, scaled like the text (`BorderStyle=1`). The box needs a
  colour the design source does not define yet: a token `subtitle-box` is added to `theme-tokens.md` and the UI spec
  first (ink `#0C0609` at 75 % **[Call]**, padding from the ASS outline width), then used (`BorderStyle=3`).
- The values come from the theme tokens through Rust constants with a test that checks them against
  `theme-tokens.md` (no literals in `koma-subs` outside those constants).
- The style applies to non-ASS text only. ASS tracks keep their authored styles (libass selective override stays off);
  the delay applies to every track.
- **Default face:** Instrument Sans Medium (500, `type-subtitle` in the theme tokens) with its Medium Italic, Bold and
  Bold Italic static instances, from the upstream repository's `fonts/ttf/` (Medium 86,924 bytes; libass 0.17 does not
  select instances of variable fonts, upstream issue #386), bundled under `assets/fonts/` with `OFL.txt` (ADR-0017) and
  loaded with `ass_add_font`; bold cues use the Bold file. Scripts the face does not cover fall back per glyph to the
  system's fonts.

### 6.6 `koma-render`: the subtitle pass
- After `record_scale`, before the output pass and the glass pass: blend the canvas into `scaled_view` (Rgba16Float,
  linear light, 1.0 = SDR white). Glass samples the picture after subtitles, so subtitles under glass are blurred like
  the video they sit on (ADR-0025: subtitles are part of the picture).
- Subtitles are set on the renderer with `Renderer::set_subtitles`, not carried in `Output`: it takes the canvas as a
  `SubtitleImage` (pixels, size and content box) and shows it until the next call. The pass is skipped (and its
  timestamps written as zero length) when there is none. The renderer owns the `Rgba8Unorm` canvas texture and writes
  only the content box and a border of 2 pixels, which is all the pass can read.
- The box reaches the texture in one of two ways ([subtitle upload design](2026-12-24-subtitle-upload-design.md), 2026-12-24):
  `set_subtitles` copies it on the calling thread with `queue.write_texture`; or the subtitle thread copies it into a
  buffer of a `SubtitleStaging` ring, `Renderer::set_subtitles_staged` takes the slot, and the next draw's encoder
  copies it to the texture just before the pass. `koma-player` uses the second way when it has a
  staging device, and the viewer falls back to the first for a canvas without a buffer.
- **Resize [Call]:** while a canvas for the new output size is not ready (one or two frames during a live resize), the
  pass draws the newest canvas stretched to the new size with bilinear filtering, so subtitles neither vanish nor jump;
  the f64 reference covers the 1:1 and the stretched case.
- Shader: for each covered pixel, `a` = canvas alpha, colour un-premultiplied, sRGB-decoded to linear, then
  `out = colour_linear * a + dst * (1 - a)`. The f64 reference in `testing.rs` applies the same formula to the
  reference image before encoding; test pictures stay small (Windows WARP budget).
- `TIMESTAMP_COUNT` becomes 12 (pair 10–11: subtitles); `PASS_NAMES`, the measure example and the viewer's `--measure`
  follow; a `sub` measure case draws a full-width two-line cue over 4K → 2560×1600 and reports the pass cost on both
  GPUs. Budget: under 0.1 ms p50 on the RTX 4060 and the AMD 780M **[Call]**. **Outcome (2026-12-22):** met, at
  0.043 ms (AMD) and 0.011 ms (RTX 4060) p50 with the bicubic scaler. Uploading a large box on the UI thread is over
  the 2 ms UI budget ([results](../../testing/performance.md#step-6d-subtitle-pass-and-upload-2026-12-22)); the staged way
  meets it: at most 1.15 ms p99 with synthetic clips ([results](../../testing/performance.md#staged-subtitle-upload-in-the-viewer-2026-12-24)).

### 6.7 `koma-ffmpeg`, `koma-core` and `koma-player`
- **`koma-ffmpeg`:** `SubtitleDecoder` (owner of the codec context; `decode(&Packet) -> Result<Option<Subtitle>, _>`
  with `Subtitle` owning an `AVSubtitle`, freed with `avsubtitle_free`, `rect.type` read raw per strategy.md §4);
  `subtitle_header()`; `Demuxer::attachments()` (name, MIME type, borrowed bytes) and `Demuxer::codec_private(stream)`;
  `StreamKind::Attachment` and `#[non_exhaustive]` on `StreamKind`.
- **`koma-core`:** `Track` gains `hearing_impaired` and `source: TrackSource { Embedded(Vec<Option<u32>>), Sidecar(VPath) }`
  (replacing `streams`); `PlayerEvent::Tracks` gains `subtitle: Option<TrackId>` (still `Copy`); commands
  `SetSubtitleDelay(MediaTime)` and `SetSubtitleStyle(TextStyle)` (`TextStyle` lives in `koma-core` so `koma-subs`
  and later `koma-ui` share it); language tags normalised to BCP 47 (the `Track.language` doc's promise).
- **`koma-player`:**
  - Demux activates every subtitle stream (and keeps Matroska attachments, read once at open) and routes subtitle packets
    to a `SubtitlePackets` store: per track, ordered by pts, bounded to 32 MiB in total **[Call]**; when full, the
    packets farthest from the playhead go first, unselected tracks before the selected one. A sparse subtitle lane never
    makes the demuxer wait (`must_wait` ignores it). The store survives seeks (packets are deduplicated by track and
    pts, libass drops repeated events by `ReadOrder`), so seeking back or replaying shows every cue. **Known limit
    [Call]:** after a seek into a part not yet read, a cue that started before the keyframe the demuxer lands on is not
    shown (no subtitle preroll in phase 1); recorded as a deferred finding in `docs/progress.md`.
  - A `SubtitleWorker` thread (owns the libass `Session`, the FFmpeg subtitle decoders, sidecar loading): on selection
    it feeds the selected track's packets from the store (or the parsed sidecar) to libass or the bitmap path, and
    renders ahead as section 6.4 says. Delay and style changes re-render the canvases waiting in the ring.
  - `Film::select(TrackKind::Subtitle, id)` is accepted and never re-seeks; `Tracks` reports the subtitle selection.
    Default selection: none, unless a track is forced and matches the audio language, or is marked default **[Call]**
    (the language preference arrives with Settings).
  - `Player::frame_at` returns the subtitle canvas for the picture (`Picture.subtitles`), and `Picture` exposes the
    picture's media time. A canvas change on a repeated picture (paused, or a static shot) sets `fresh_subtitles`, so
    the viewer draws even when no new frame arrived.

### 6.8 `koma-viewer`
`C` cycles Off → each subtitle track (embedded, then sidecars) → Off, shown in the window title; `[` and `]` change the
delay by 100 ms **[Call]**; `S` cycles the style (size), `Y` the colour, `B` outline/box (development keys only,
documented in the crate README). Sidecars are discovered automatically in the film's folder.

## 7. Testing
- Test-first throughout; 100 % line and region coverage; no missed mutants (ADR-0008, ADR-0042).
- **Parsers:** table tests from the specs (W3C WebVTT, TTML2/IMSC 1.1, the de-facto SRT and MicroDVD forms) with
  synthetic fixtures only — no fixtures copied from other projects; `proptest` round trips (cue → writer → libass
  event count and times); one fuzz target per parser and for `text` (ADR-0026).
- **libass bridge:** tests render small scripts and check what libass returned (an image at the expected place and
  colour, nothing outside the cue's time, change flags, font attachment used: a test font with one distinctive glyph,
  OFL or generated, under `tests/fonts`), owner live counts return to zero, error paths (bad header, oversize input).
  libass's own output is not compared to an f64 reference (it is not Koma's GPU code); Koma's canvas blend is.
- **`koma-render`:** the subtitle pass against the f64 reference on a real adapter (ADR-0045); small pictures.
- **`koma-player`:** the store's limits and eviction order, instant switching, delay, seeks, epochs, end of stream,
  all with the existing fakes; one integration test with real FFmpeg on new test clips.
- **Test media** (`generate.sh`, system ffmpeg CLI as a tool): an MKV with an ASS track, styles and an attached font;
  an MKV with a bitmap track, built in 6c when the bitmap decoder lands (the ffmpeg CLI cannot encode DVB or VobSub from text
  subtitles, so `generate.sh` muxes a hand-built stream; no PGS encoder exists, so PGS is covered by decoder unit tests with a
  hand-built packet **[Verify]**); MP4 with mov_text; sidecar files in each
  format and in CP1251, Shift_JIS and UTF-16; all synthetic, with rows in `docs/testing/sample-media.md`.
- **Measurements:** the subtitle pass cost (6.6) and the subtitle thread's render time for a typeset ASS sample, recorded
  in the PR and `docs/testing/performance.md`.

## 8. `xtask`, CI and packaging (6b)
- The libass stack joins `xtask/ffmpeg.toml` (`revision` bump; new tables `[libass]`, `[freetype]`, `[harfbuzz]`,
  `[fribidi]` with URL and SHA-256) and the same install prefix, stamp and CI cache key — one pinned native build, one
  environment **[Call]**. Recipes: Windows builds FreeType, HarfBuzz, FriBidi and libass with Meson and MSVC; macOS
  builds FreeType, HarfBuzz and FriBidi with Meson and libass with its autotools `configure` (then `install_name_tool`
  to `@rpath`); Linux builds libass only, with autotools, against the system libraries (`pkg-config`), so the CI image
  adds `libharfbuzz-dev` and `libfribidi-dev` and contributors run the install command in CONTRIBUTING.md.
- Options: FreeType without HarfBuzz, PNG, bzip2, brotli and zlib where possible; HarfBuzz without glib, ICU, cairo,
  FreeType, tests, docs, subset, raster, vector and gpu libraries; FriBidi without docs and tests; libass with
  `asm=enabled` on x86_64, the provider for the OS, no tests. Checks like `config_problems` and `link_check` verify the
  providers and that FriBidi is a shared library.
- `koma-subs/build.rs` links `ass` (excluded from coverage like `koma-ffmpeg/build.rs`).
- Flatpak manifest: a libass module built against the runtime's libraries. Third-party notices: libass, FreeType (FTL
  credit), HarfBuzz, FriBidi (with the source offer) on Windows and macOS. CONTRIBUTING.md install lines updated for all
  three OSes.
- **libass security fix:** see section 11 (CVE-2026-95127).

## 9. Order of work and pull requests
| PR | Content | Mutant estimate |
|---|---|---|
| 6a | crate skeleton first (merged alone if 6b needs it), then parsers, writer, matching, listing, fuzz targets | ~150–200, pure Rust; split SRT/WebVTT/matching from TTML/MicroDVD if over |
| 6b | ADR-0052, xtask stack, CI, Flatpak, notices, ffi and canvas | ~80 (xtask recipes and `koma-subs` canvas) |
| 6c | `koma-ffmpeg`, `koma-core`, `koma-player` | ~120, split ffmpeg+core from player if over |
| 6d | `koma-render` pass, measure, `koma-viewer` | under ~60 (WARP-bound) |

The plans fix the final split into pull requests and the merge order (6a and 6b share `style.rs`, `fuzz/` and `scheduled.yml`, which the plans assign to one part each). Code is written by OpenCode DeepSeek agents in parallel on disjoint files (one parser per agent in 6a); every task is
reviewed by Opus at high effort, with DeepSeek fixing the findings; each PR ends with a whole-branch review recorded on
the PR (ADR-0036).

## 10. Left to the builder
Module layout inside `koma-subs`; the exact `Cue` span model; the canvas ring size and handoff; the language-name table;
recipe step details and option spellings per library version; how the viewer shows the current track; test fixture
contents.

## 11. Open items
- **CVE-2026-95127** (denial of service in `ass_outline_construct`, affects 0.17.5): no 0.17.6 release exists (latest tag 0.17.5;
  master is 36 commits ahead). The likely fix is upstream commit `89cc0f4e45` ("outline: avoid abs() UB in coordinate
  range checks", 2026-07-08; it does not name the CVE, the match is inferred from its message), which applies cleanly to
  the 0.17.5 tarball. Master also has two double-free fixes (`be773a5a24`, `587bec5202`) after 0.17.5. **[Call]:** pin
  0.17.5 and carry these three upstream commits as patch files in `xtask/patches/libass/`, each with its upstream hash
  and SHA-256 in the pins file, applied by the recipe and checked to apply cleanly; drop them when 0.17.6 ships.
- **[Verify]** HarfBuzz minimal options on MSVC and
  macOS; macOS install names; PGS test coverage without an encoder; GPG fingerprints of the pinned tarballs on the
  projects' own pages. Each gets a row in `docs/verify-register.md`.
- Startup cost of fontconfig's first cache build on a fresh Linux install — measured in 6b.

## 12. Calls Claude made (for the owner's review)
1. libass renders all text subtitles; ADR-0052 supersedes ADR-0015 (section 4, 5).
2. Embedded text tracks go through FFmpeg's decoders; ASS sidecars through libass; other sidecars through Koma's parsers.
3. Linux uses the system fontconfig, FreeType, HarfBuzz and FriBidi; Windows and macOS bundle the stack.
4. One packet store for all subtitle streams (32 MiB) for instant switching; no re-seek on subtitle change.
5. A subtitle thread renders ahead into a canvas ring; the UI thread only uploads (measured in 6d: the upload of a
   large box is itself over the UI budget, so since 2026-12-24 the subtitle thread also makes that copy).
6. Subtitles stay in the video rectangle (not the letterbox bars) in phase 1; a stretched stale canvas during resize.
7. Sidecars are discovered by the caller before `Open` and become tracks of the Playable; single-segment films only.
8. Size scales with the video rectangle from the mock-up's reference; new token `subtitle-box` (ink at 75 %).
9. The packet store survives seeks; no subtitle preroll after a seek into unread parts (deferred).
10. ASS colours adjusted for `YCbCrMatrix` as libass documents.
11. Default face Instrument Sans Medium (static files) with system fallback; style sizes scaled from a 1080-line reference.
12. No subtitle shown by default unless forced-and-matching or marked default.
13. Viewer keys: `C` track, `[`/`]` delay, `S`/`Y`/`B` style.
14. Subtitle pass budget under 0.1 ms p50; the libass stack lives in the FFmpeg pins file and prefix.
15. libass 0.17.5 with three upstream security patches carried until 0.17.6.
