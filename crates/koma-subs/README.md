# koma-subs

Subtitle formats and libass rendering for Koma: decode subtitle files to UTF-8, parse SubRip, WebVTT,
TTML and MicroDVD into cues, match sidecar files next to a film, write cues as an ASS script, render
text subtitles through libass 0.17.5 with bundled static Instrument Sans faces, and composite rendered
bitmaps into a reusable premultiplied RGBA8 canvas. The input limits follow
[ADR-0026](../../docs/adr/0026-security-model.md) and the rendering architecture follows
[ADR-0052](../../docs/adr/0052-subtitles-rendered-through-libass.md).

## Public API
- `ParseError`: the crate-root parse error shared by the format parsers (`TooLarge`, `Malformed`,
  `InvalidTiming`, `InvalidTime`, `InvalidXml`, `XmlLimit`, `MissingFrameRate`, `InvalidFrameRate`).
- `text::decode(bytes) -> Result<String, ParseError>` decodes subtitle bytes to UTF-8 from a byte-order
  mark, the NUL pattern of BOM-less UTF-16 in the first 4 KiB, strict UTF-8, or `chardetng`'s guess, and
  removes a leading byte-order mark. `text::MAX_TEXT_BYTES` is 16 MiB.
  **[Verify] V-96:** `chardetng` 1.0.0 detects real-world legacy subtitle files (Windows-1252, CP1251,
  `Shift_JIS`, GBK, Big5) as reliably as the generated multi-sentence test texts; UTF-16 BOM/NUL
  handling is test-covered. See the [verify register](../../docs/verify-register.md).
- `cue`: the shared cue model with `Cue`, `Span`, `SpanStyle`, `Colour` (`parse_css`), `Placement`,
  `VerticalAnchor`, `Percent` (`from_hundredths`, `hundredths`) and `Align`.
- `srt::parse`, `webvtt::parse`, `ttml::parse`, `microdvd::parse` and
  `microdvd::parse_with_frame_rate(input, frame_rate)` parse a format into a sorted `Vec<Cue>` or return a
  `ParseError`. MicroDVD uses the file's `{1}{1}fps` line when present and otherwise the caller's frame
  rate or its error. TTML also exposes its limits `MAX_NODES` (100,000), `MAX_DEPTH` (64, root element
  depth 1) and `MAX_ATTRIBUTES` (256 per element).
- `ass_writer::write(cues, style) -> String` writes one `Default` style and one `Dialogue` event per
  cue, with libass escaping, inline override tags and placement (verified against libass 0.17.5 in
  step 6b Task 5; V-95 closed 2026-12-22). `ass_writer::stream_header(style, play_res)` is the same
  script up to the `[Events]` `Format:` line, scaled to `play_res`, for decoded text fed to libass in
  chunks; `ass_writer::play_res(header)` reads `PlayResX`/`PlayResY` from the `[Script Info]` section of a
  text decoder's ASS header (384 and 288 for what is missing or not in `1..=i32::MAX`; unlike libass it
  does not derive one axis from the other).
- `bitmap`: `BitmapImage` (`x`, `y`, `width`, `height` and private premultiplied RGBA8 pixels),
  `BitmapImage::from_indexed(x, y, width, height, stride, indices, palette)` for a palette rectangle
  with straight-alpha `0xAARRGGBB` colours, and `MAX_BITMAP_PIXELS` (3840 x 2160).
- `sidecar`: `match_sidecars(film_name, folder_names, subs_folder, is_microdvd)` matches subtitle files in
  the film folder and its `Subs` folder and returns `SidecarTrack` values (relative name, BCP 47 primary
  language subtag or `None`, `forced`, `hearing_impaired`, `SubtitleFormat`). `SubtitleFormat::from_extension`,
  `is_language_code`, `language_from_token` and `VIDEO_EXTENSIONS` are also public; matching is pure string
  work and performs no IO.
- `style`: the subtitle style constants derived from the design tokens: `PLAY_RES_X` (1920), `PLAY_RES_Y`
  (1080), `REFERENCE_HEIGHT` (1080), `FONT_NAME` (`Instrument Sans`), `SIZE_SMALL`/`SIZE_MEDIUM`/`SIZE_LARGE`
  (24/32/42 em), `OUTLINE_WIDTH` (5), `MARGIN_HORIZONTAL` (48), `MARGIN_VERTICAL` (80), `WHITE`, `YELLOW`,
  `OUTLINE_COLOUR`, `OUTLINE_ALPHA`, `BOX_COLOUR`, `BOX_ALPHA`, the bundled face metrics
  `UNITS_PER_EM` (1,000), `WIN_ASCENT` (986), `WIN_DESCENT` (350), and `fontsize_for_em(em: f32) -> f32`
  (ratio 1.336, mapping 24/32/42 em to 32/43/56 ASS `Fontsize` points; V-101 closed 2026-12-22).
  V-97 closed 2026-12-24: the owner says that subtitles over video look good and that the viewer's keys `Y` (white
  or yellow) and `B` (outline or box) work.
- `fonts`: `DEFAULT_FAMILY` (`Instrument Sans`), `BundledFont`, `BUNDLED_FONTS` (four static faces:
  Medium, MediumItalic, Bold, BoldItalic from `assets/fonts/`), and allocation-free
  `is_font_attachment(name, mime)` (ten MIME types confirmed 2026-12-21, plus `.ttf/.ttc/.otf/.otc`).
- libass bridge (re-exported at the crate root; `Library`, `Renderer` and `Track` stay private to `ffi`):
  `Session::{new, add_font, load_script, reset_track, codec_private, chunk, flush_events, configure,
  render}` (`reset_track` gives an empty track with the `ReadOrder` check on and keeps added fonts),
  `library_version()` (returns the loaded libass `LIBASS_VERSION` integer, `0x0170_5000` for 0.17.5),
  `Frame` (`change`, `matrix`, `images`), `Image` (private fields with `x`, `y`, `width`, `height`,
  `colour`, `opacity`, `kind`, `row`), `Images`, `ImageKind`, `AssMatrix`, `Change`, `RendererConfig`,
  `Margins`, `FfiError` and `MAX_SCRIPT_BYTES` (16 MiB). `Session::render` returns `Frame<'_>`.
- `canvas`: `MAX_CANVAS_SIDE` (16,384), `Rect`, and `SubtitleCanvas::{new, width, height, pixels, dirty,
  clear, compose, compose_bitmaps}`. `compose_bitmaps(images, source, video)` scales `BitmapImage`s
  placed in a `source`-sized picture into the `video` rectangle.
- Colour adjustment (module `colour` is private; `mangle_colour` is `pub(crate)`): `VideoMatrix`
  (`Bt601`, `Bt709`, `Bt2020`), `VideoColour { matrix, full_range }` and
  `video_colour(ColourMatrix, ColourRange) -> Option<VideoColour>`.

## Invariants
- `#![deny(unsafe_code)]` crate-wide with one `#[allow(unsafe_code)] mod ffi;`; every `unsafe` block and
  `unsafe impl` carries a `// SAFETY:` comment. No `unwrap`/`expect`/`panic!` in non-test code; every
  library item is documented. `crates/koma-subs/build.rs` is logic-free link wiring excluded from
  coverage (`docs/testing/coverage-exclusions.md`).
- libass has no internal locking: `Library`, `Renderer` and `Track` stay private inside `Session` (drop
  order `renderer`, `track`, `library`). `Session` is `Send` (moved once to the subtitle thread) and not
  `Sync`; no libass call may run on the UI thread. Parallel tests each construct and drop their own
  `Session`.
- `MAX_SCRIPT_BYTES` (16 MiB) bounds scripts, `codec_private` headers and event chunks before libass;
  font attachments are bounded by `c_int::MAX`.
- ASS `[Fonts]` sections are not extracted (`ass_set_extract_fonts(lib, 0)`, **[Call]** in ADR-0052):
  extracted fonts accumulate on `ASS_Library` across `load_script` calls with no removal API. Matroska
  font attachments are registered explicitly via `Session::add_font`.
- Static Instrument Sans instances ship because libass 0.17 picks no variable-font instance. Font sizes
  convert from em using OS/2 `usWinAscent + usWinDescent` (GDI metrics, ratio 1.336).
- `Image` fields are private and backed by one checked slice of `stride * (height - 1) + width` bytes,
  so safe code never reads stride padding or past an unpadded last row. `ASS_Image.color` (`0xRRGGBBTT`)
  decodes to straight `[R, G, B]` and opacity `255 - TT`.
- `SubtitleCanvas` allocates once in `new` (side limit 16,384 px) and reuses its buffer with zero
  allocation in `clear`, `compose` and `compose_bitmaps`. It stores premultiplied RGBA8 in encoded sRGB with gamma-space
  blending; `dirty()` is the current non-zero content box while `compose`/`clear` return old ∪ new.
- Bitmap rectangles over `MAX_BITMAP_PIXELS` or that do not fit their data are refused (**[Call]**: one
  rectangle is at most 3840 x 2160 pixels); a palette index past the palette is transparent.
  `compose_bitmaps` samples bilinearly over premultiplied values (pixels outside the image are
  transparent), blends source-over and clips to the canvas and the video rectangle. It works in integers
  with 16-bit weights (within one code of an `f64` reference) and reuses a column buffer reserved in
  `SubtitleCanvas::new`.
- ASS `YCbCrMatrix` adjustment composes RGB → header YCbCr → video RGB affine maps in `f64` and rounds
  once (no 8-bit intermediate quantisation; differs from an 8-bit intermediate conversion by up to 2 codes
  in extreme cases). `VideoMatrix` covers only `Bt601`/`Bt709`/`Bt2020`; step 6c maps
  `koma_render::colour::Resolved` (`Matrix::{Bt601, Bt709, Bt2020}`, `full_range`). `Unspecified`,
  `Identity`, `ICtCp` and `Other` return `None` from `video_colour` so the caller resolves them first.
  `ColourRange::Unspecified` means limited.
- No GPL dependencies; FriBidi is dynamically linked. Installers bundle
  libass since pull request #153 (macOS packaging has not run; V-44).
- What libass may take in memory is bounded by Koma's patch of it
  ([ADR-0068](../../docs/adr/0068-koma-patch-bounding-libass-memory.md)): per frame 512 MiB up to 1920 x 1080
  (scaling with picture area up to 1 GiB) of new bitmaps, outlines, combined bitmap keys and images, 128 alive
  font faces, 65,536 glyphs per event, single-outline caps (4,194,304 points/segments) and rasterizer line-buffer
  caps (1,048,576 segments), with caches trimmed (outlines to 64 MiB) or emptied between frames. A frame over a
  limit is drawn in part, and an event whose vector clip did not fit is left out.
  `tests/memory_bounds.rs` checks the limits and `tests/memory_peak.rs` (Linux) the process's peak memory, each
  run inside an address-space-capped child process on Linux (`tests/capped/mod.rs`); both need the libass that
  `cargo xtask ffmpeg build` made.
- `text::decode` refuses inputs over `MAX_TEXT_BYTES` (16 MiB) before decoding, so no decoder allocation
  happens for an oversized file.
- TTML refuses DTDs and entity expansion, documents over `MAX_NODES` nodes, elements deeper than `MAX_DEPTH`
  and elements with more than `MAX_ATTRIBUTES` attributes; the XML parser runs with DTD parsing disabled.
- Every parser is lenient with sloppy real subtitle files, skips cues that cannot be timed (including
  `end <= start`) and returns an error only when the input has content but yields no valid cue, reporting
  the first bad line. Parsers never panic or loop unboundedly on untrusted input.
- A cue's raw text is capped at 64 KiB (`MAX_CUE_TEXT_BYTES`, `64 * 1024` bytes): bytes beyond the cap
  are truncated at a character boundary and the first part is kept without an error.
- Cues are sorted by start time (stable for equal starts) and overlapping cues are kept. Every parser
  drops leading and trailing line breaks and keeps interior and consecutive ones.
- All colour, size, stroke width, margin and alpha values used by `ass_writer` live in `style.rs`; the
  tests check them against [theme tokens](../../docs/design/theme-tokens.md) and the mock-up. No style
  literals appear elsewhere in the crate.
- Sidecar matching deduplicates equal names and keeps a stable order: language (missing last), then
  forced, hearing-impaired and name. The `.sub` predicate is called only for `.sub` candidates. Language
  tokens resolve to BCP 47 primary subtags (ISO 639-1 where one exists, else ISO 639-2/T), including
  ISO 639-2/B mappings such as `fre` to `fr`.
- Error messages carry no paths, file names or other user data.

## Known limits
- The processor time an ASS script costs is not bounded ([ADR-0068](../../docs/adr/0068-koma-patch-bounding-libass-memory.md)).
- A SRT `{\anN}` override that follows an inline tag, such as `<i>{\an8}Hi</i>`, is ignored and sets no
  placement.
- A SRT or WebVTT text line containing `-->`, such as dialogue with `Go --> there`, ends the cue and
  drops the rest of its text.
- A TTML region without `tts:extent` is treated as zero height and width; style reference chains stop
  after eight definitions.

## How to test
Build the pinned FFmpeg/libass stack once, export its environment, and run the tests:

```sh
cargo xtask ffmpeg build
eval "$(cargo xtask ffmpeg env)"
cargo test -p koma-subs
```

Synthetic test font `crates/koma-subs/tests/fonts/KomaTest.ttf` (family `Koma Test`, `.notdef` + solid
`A`, MIT) is generated deterministically by `make_koma_test.py` (see its `README.md`).

Manual fontconfig cold-start measurement (`tests/first_render.rs`, V-103 closed 2026-12-22):

```sh
eval "$(cargo xtask ffmpeg env)"
FONTCONFIG_FILE=/tmp/opencode/koma-fontconfig/fonts.conf \
  cargo test -p koma-subs --test first_render -- --ignored --nocapture
```

Measured 2026-12-22 on AMD Ryzen 7 7840HS w/ Radeon 780M Graphics (Ubuntu 26.04.1 LTS, Linux
7.0.0-48-generic) with a minimal config listing `/usr/share/fonts`, `/usr/local/share/fonts` and an empty
`<cachedir>/tmp/opencode/koma-fontconfig/cache</cachedir>`: cold first render **696.29 ms**, warm
**7.37 ms** (1 image). This confirms `Session::new` must stay off the UI thread.

Manual render-time measurement of one subtitle picture (`tests/render_time.rs`: a typeset script through libass,
and bitmaps composed into a 4K canvas), in release on an idle machine; figures in
[performance](../../docs/testing/performance.md#step-6c-subtitle-render-time-2026-12-22):

```sh
eval "$(cargo xtask ffmpeg env)"
cargo test --release -p koma-subs --test render_time -- --ignored --nocapture --test-threads=1
```

The seven subtitle fuzz targets (`subtitle_text`, `srt`, `webvtt`, `ttml`, `microdvd`, `libass_script`
and `libass_chunk`) live in the separate, gated-out [`fuzz/` workspace](../../fuzz/README.md). Every
build and run needs `cargo xtask ffmpeg build` and `eval "$(cargo xtask ffmpeg env)"`.
