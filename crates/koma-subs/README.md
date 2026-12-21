# koma-subs

Subtitle formats for Koma: decode subtitle files to UTF-8, parse SubRip, WebVTT, TTML and MicroDVD into
cues, match sidecar files next to a film, and write cues as an ASS script. This crate is the pure-Rust
side of phase 1 step 6a; rendering through libass and the subtitle canvas arrive in step 6b. The input
limits follow [ADR-0026](../../docs/adr/0026-security-model.md).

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
  cue, with libass escaping, inline override tags and placement.
  **[Verify] V-95:** `ass_writer` escaping (`\{`, `\}`, `\` followed by U+2060, `\h`), placement tags and
  the Default style render in libass 0.17.5 as the tests assume; U+2060 renders invisibly with the bundled
  Instrument Sans (no tofu) and placement tags land as computed; basis checked 2026-12-20 against libass
  0.17.5 `ass_parse.c`/`ass_render.c` and FFmpeg 9.1 `libavcodec/ass.c`.
- `sidecar`: `match_sidecars(film_name, folder_names, subs_folder, is_microdvd)` matches subtitle files in
  the film folder and its `Subs` folder and returns `SidecarTrack` values (relative name, BCP 47 primary
  language subtag or `None`, `forced`, `hearing_impaired`, `SubtitleFormat`). `SubtitleFormat::from_extension`,
  `is_language_code`, `language_from_token` and `VIDEO_EXTENSIONS` are also public; matching is pure string
  work and performs no IO.
- `style`: the subtitle style constants derived from the design tokens: `PLAY_RES_X` (1920), `PLAY_RES_Y`
  (1080), `REFERENCE_HEIGHT` (1080), `FONT_NAME` (`Instrument Sans`), `SIZE_SMALL`/`SIZE_MEDIUM`/`SIZE_LARGE`
  (24/32/42), `OUTLINE_WIDTH` (5), `MARGIN_HORIZONTAL` (48), `MARGIN_VERTICAL` (80), `WHITE`, `YELLOW`,
  `OUTLINE_COLOUR`, `OUTLINE_ALPHA`, `BOX_COLOUR` and `BOX_ALPHA`.
  **[Verify] V-97:** The subtitle style tokens (`subtitle-white` #FFFFFF, `subtitle-yellow` #FFE27A,
  `subtitle-outline` #000000 @ 85%, `subtitle-box` #0C0609 @ 75%, 5 px outline, 24/32/42 em at the 1080-line
  reference) read well over real video; resolved by the owner's visual check in phase 1 step 6d/11.

## Invariants
- No `unsafe` and no `unwrap`/`expect`/`panic!` in non-test code; every library item is documented.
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
- A SRT `{\anN}` override that follows an inline tag, such as `<i>{\an8}Hi</i>`, is ignored and sets no
  placement.
- A SRT or WebVTT text line containing `-->`, such as dialogue with `Go --> there`, ends the cue and
  drops the rest of its text.
- A TTML region without `tts:extent` is treated as zero height and width; style reference chains stop
  after eight definitions.

## How to test
`cargo test -p koma-subs`.

The fuzz targets (`subtitle_text`, `srt`, `webvtt`, `ttml` and `microdvd`) live in the separate, gated-out
[`fuzz/` workspace](../../fuzz/README.md). Every build and run needs `cargo xtask ffmpeg build` and
`eval "$(cargo xtask ffmpeg env)"`; the targets are seeded from the synthetic fixtures under
`crates/koma-subs/tests/fixtures/formats/` (listed in [sample media](../../docs/testing/sample-media.md)).
