# koma-library

What the files of a source are. It will hold the scanner, the matcher and the job queue; so far it holds the file name
parser ([design](../../docs/superpowers/specs/2026-12-24-file-name-parser-design.md)). It has no dependencies.

## Public API
- `name::parse(path) -> ParsedName` reads a file's path, relative to its source, with `/` between folders and with the
  extension: title, year, `Episodes` (season, first, last), episode title, part, whether it is a bonus file, checksum and
  `Tags` (resolution, `Source`, `VideoCodec`, bit depth, `AudioCodec`, `Edition`, release group).
- `name::MAX_NAME_BYTES`: 1,024, the most that is read of one file or folder name
  ([ADR-0026](../../docs/adr/0026-security-model.md)).

## Invariants
- Pure: no IO, no clock, no logging, so no names reach a log (ADR-0028).
- Never panics. `title` is empty only when the path names nothing.
- The file's own name wins over its folders, except for a short form of a film or episode that its folder names in full;
  a bonus file takes nothing from them.
- The tags are what the name claims. Probing the file gives the real values.

What names it does not understand is listed in
[section 4 of the design](../../docs/superpowers/specs/2026-12-24-file-name-parser-design.md#4-known-limits).

## How to test
`cargo test -p koma-library`. A new kind of name gets a row in `src/name/tests.rs`, with a made-up title. The fuzz
target is `file_name` ([fuzz](../../fuzz/README.md)).
