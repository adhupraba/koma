# koma-subs

Subtitle formats for Koma: decode subtitle files to UTF-8, parse SubRip, WebVTT, TTML and MicroDVD into
cues, match sidecar files next to a film, and write cues as an ASS script. This crate is the pure-Rust
part of the subtitle stack; rendering through libass and the subtitle canvas live here in later parts of
phase 1 step 6.

## Public API
Filled in as 6a lands.

## Invariants
Invariants every parser and decoder in this crate keeps (they arrive as the 6a parsers land):
- Every parser is lenient with sloppy real subtitle files, skips cues that cannot be timed, and returns
  an error only when the input has content but yields no valid cue.
- Parsers never panic or loop unboundedly on untrusted input; text subtitle inputs are limited to
  16 MiB before decoding.
- Error messages carry no paths, file names or other user data.
- Cues are sorted by start time and overlapping cues are kept.

## How to test
`cargo test -p koma-subs`.
