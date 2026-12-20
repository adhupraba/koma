# koma-subs

Subtitle formats for Koma: decode subtitle files to UTF-8, parse SubRip, WebVTT, TTML and MicroDVD into
cues, match sidecar files next to a film, and write cues as an ASS script. This crate is the pure-Rust
part of the subtitle stack; rendering through libass and the subtitle canvas live here in later parts of
phase 1 step 6.

## Public API
- `ParseError`: the crate-root parse error shared by the format parsers.
- `cue`: the shared cue model with `Cue`, `Span`, `SpanStyle`, `Colour` (`parse_css`), `Placement`,
  `VerticalAnchor`, `Percent` (`from_hundredths`, `hundredths`) and `Align`.
- `srt::parse`: parses SubRip input into a sorted `Vec<Cue>` or returns a `ParseError`.

The remaining modules (`text`, `webvtt`, `ttml`, `microdvd`, `sidecar`, `style`, `ass_writer`) arrive
later in 6a.

## Invariants
Invariants every parser and decoder in this crate keeps (they arrive as the 6a parsers land):
- Every parser is lenient with sloppy real subtitle files, skips cues that cannot be timed, and returns
  an error only when the input has content but yields no valid cue.
- Parsers never panic or loop unboundedly on untrusted input; text subtitle inputs are limited to
  16 MiB before decoding.
- A cue's raw text is capped at 64 KiB (`MAX_CUE_TEXT_BYTES`, `64 * 1024` bytes): bytes beyond the cap
  are truncated at a character boundary and the first part is kept without an error.
- Error messages carry no paths, file names or other user data.
- Cues are sorted by start time and overlapping cues are kept.

## Known limits
- A `{\anN}` override that follows an inline tag, such as `<i>{\an8}Hi</i>`, is ignored and sets no placement.
- A text line containing `-->`, such as dialogue with `Go --> there`, ends the cue and drops the rest of its text.

## How to test
`cargo test -p koma-subs`.
