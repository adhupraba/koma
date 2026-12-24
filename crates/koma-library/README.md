# koma-library

What the files of a source are. It will hold the scanner, the matcher and the job queue; so far it holds the file name
parser ([design](../../docs/superpowers/specs/2026-12-24-file-name-parser-design.md)) and the matcher's scoring
([design](../../docs/superpowers/specs/2026-12-24-match-scoring-design.md)). It depends only on `icu_normalizer` and
`icu_properties`, which Slint brings into the program anyway.

## Public API
- `name::parse(path) -> ParsedName` reads a file's path, relative to its source, with `/` between folders and with the
  extension: title, year, `Episodes` (season, first, last), episode title, part, whether it is a bonus file, checksum and
  `Tags` (resolution, `Source`, `VideoCodec`, bit depth, `AudioCodec`, `Edition`, release group).
- `name::MAX_NAME_BYTES`: 1,024, the most that is read of one file or folder name
  ([ADR-0026](../../docs/adr/0026-security-model.md)).
- `score::decide(name, candidates) -> Decision` says which search result (`Candidate`: title, original title, year, `Kind`)
  is the film or show of a `ParsedName`, or that it needs review. The caller leaves out bonus files
  (`extra`), gives each film or show once and gives all results, not a cut-off list. Only equal titles are accepted.
- `score::score(name, candidate)`: how well one result fits, from 0 to 100.

## Invariants
- Pure: no IO, no clock, no logging, so no names reach a log (ADR-0028).
- Never panics. `title` is empty only when the path names nothing.
- The file's own name wins over its folders, except for a short form of a film or episode that its folder names in full;
  a bonus file takes nothing from them.
- The tags are what the name claims. Probing the file gives the real values.

- The points, the threshold and the lead of the scoring are constants at the top of `src/score.rs`, not tuned on real
  answers yet (step 9). They are whole numbers, so every system decides the same.
- `title::plain` (private) is the plain title of [ADR-0062](../../docs/adr/0062-item-keys-and-file-identity.md). The rules
  that only help comparing, such as `&` for "and", stay in `score`.

What names it does not understand is listed in
[section 4 of the design](../../docs/superpowers/specs/2026-12-24-file-name-parser-design.md#4-known-limits).

## How to test
`cargo test -p koma-library`. A new kind of name gets a row in `src/name/tests.rs`, with a made-up title. The fuzz
target is `file_name` ([fuzz](../../fuzz/README.md)).
