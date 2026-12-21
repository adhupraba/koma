# Subtitle Parsers and Sidecar Matching (Phase 1 Step 6a) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the pure-Rust foundation of `koma-subs`: decode subtitle files to UTF-8, parse SRT, WebVTT, TTML and MicroDVD into cues, write cues as an ASS script for libass, match sidecar files, and list local directories for discovery.

**Architecture:** `koma-subs` holds a shared cue model and inline-markup parser (`cue`, `markup`, `error`); one module per input format produces `Vec<Cue>`; `ass_writer` turns cues and the shared `TextStyle` into an in-memory ASS script; `sidecar` is pure filename matching. `koma-sources` gains a thin directory-listing adapter. Every parser has a `cargo-fuzz` target outside the gated workspace.

**Tech Stack:** Rust 1.95.0 (edition 2024); `encoding_rs = "0.8.44"`, `chardetng = "1.0.0"`, `roxmltree = "0.21.3"`, `thiserror = "2.0.21"`; dev `proptest = "1.12.0"`; `koma-core` (`MediaTime`, `VPath`, `SourceError`); `cargo-fuzz` with `libfuzzer-sys = "0.4.13"` on nightly-2026-12-10.

**Spec:** [step 6 design §6.1–6.3, §6.5, §7, §9](../specs/2026-12-20-koma-subs-step6-design.md); [ADR-0026](../../adr/0026-security-model.md), [ADR-0008](../../adr/0008-testing-and-coverage.md), [ADR-0042](../../adr/0042-mutation-tests-with-nextest.md), [ADR-0050](../../adr/0050-mutation-budget-900-s-and-in-place-ci.md).

## Global Constraints
- Rust 1.95.0, edition 2024, workspace lints (warnings are errors); no `unwrap`/`expect`/`panic!` in non-test code except documented invariants; `#![deny(unsafe_code)]` and `#![deny(missing_docs)]` on `koma-subs`; `#![forbid(unsafe_code)]` on `koma-sources`. No `ffi` or libass code in 6a.
- New runtime dependencies are exactly `encoding_rs` 0.8.44, `chardetng` 1.0.0 and `roxmltree` 0.21.3 (`thiserror` 2.0.21 as in the other crates); `roxmltree` is already in the tree. Do not add a parser crate.
- ADR-0026 limits: text subtitles are at most 16 MiB `= 16 * 1024 * 1024` bytes, refused before decoding; TTML rejects DTDs (`allow_dtd: false`), caps nodes at `MAX_NODES` and element nesting at `MAX_DEPTH`; every parser returns an error, never panics or loops unboundedly, on untrusted input.
- No parser copies fixtures or code from another project: every fixture is synthetic and MIT-licensed with the repository; no real titles or personal data.
- **Leniency (R4):** every parser skips a cue it cannot time (or with `end <= start`) and continues. It returns `Err` only when the input has content but yields no valid cue, reporting the first bad line (`InvalidTiming { line }`, `Malformed { line }`, or TTML's `InvalidTime { line }`; see Task 1). MicroDVD `{n}{}` ends at the next cue's start. SRT/WebVTT/MicroDVD split lines with the shared `cue::lines` (LF, CRLF and lone CR). Every parser calls the shared `cue::trim_breaks` when finalising a cue (leading and trailing `LineBreak`s dropped, interior and consecutive breaks kept).
- All colours, sizes, stroke widths and alphas used by `ass_writer` live in `koma-subs/src/style.rs` constants and are checked against `docs/design/theme-tokens.md`; no style literals elsewhere in `koma-subs` (spec §6.5). The token rows use the document's spelling `@ 75%` (no space before `%`). 6a owns `style.rs`, the four subtitle token rows (and the `type-subtitle` amendment), `ui-spec.md` §2.9, the mock-up styling, `ass_writer.rs` and `lib.rs`'s module list; 6b adds the face-metric conversion and font files in PR 6b-1b after PR 6a-3b merges (see "Shared files and merge order"), and 6b Task 5 (PR 6b-2a) may modify `ass_writer.rs` (and its tests) only if its libass round-trip render test (V-95) proves the escaping/placement assumption wrong, with measured evidence. Every `ass_writer` test takes font sizes from `style::size_points()`/style constants, never a numeric literal, so 6b-1b Task 4 can change the conversion without editing `ass_writer.rs` tests.
- **Escaping basis and V-95:** checked 2026-12-20 against libass 0.17.5 `ass_get_next_char` (`ass_parse.c`: only `\N`, `\n`, `\h`, `\{`, `\}` are escapes; tab renders as a space), `ass_render.c` (an override block starts only at a literal `{` with a later `}`) and FFmpeg 9.1 `libavcodec/ass.c` `ff_ass_bprint_text_event` (escapes `\` as `\` followed by U+2060 WORD JOINER). Task 9 applies that approach and records **[Verify] V-95** in `ass_writer.rs` (row added in Task 9, PR 6a-3b), narrowed to whether U+2060 renders invisibly with the bundled Instrument Sans (no fallback or `.notdef`) and the placement tags land as computed. 6b Task 5 (PR 6b-2a) adds the libass round-trip render test with the exact assertions at 1920×1080: a cue `a`,`\`,`b` (payload `a`,`\`,U+2060,`b`) has the same union Character-image width (within ±1 px, no extra glyph) as a hand-written Dialogue `a`,`\`,`b` without U+2060, proving U+2060 is invisible; and the placement tags land as computed (`Placement { line: Some(25 %), anchor: Top, position: None, align: Center }` → Character-image top edge within ±2 px of y = 270 and horizontal centre within ±2 px of x = 960; `Bottom`/`Start` `\an1\pos(384,864)` → bottom edge within ±2 px of 864 and left edge within ±2 px of 384). 6b Task 5 also adds the spec §7 cue → writer → libass event count/time proptest (declaring the full `ASS_Event` layout including `render_priv`, 80 bytes, with a layout test) and closes V-95 in `docs/verify-register.md` in PR 6b-2a after that test passes; 6b Task 7 only verifies the closure.
- Error messages carry no paths, file names or user data ([ADR-0028](../../adr/0028-diagnostics-without-telemetry.md)).
- 100 % line and region coverage, zero missed or unviable mutants; stage new `.rs` files before `cargo xtask ci --base origin/main`; exclusions only where ADR-0008 allows them (none planned for 6a). Before each push run `cargo mutants --list --in-diff <diff> | wc -l` and record the count in the PR; if a PR approaches ~150 mutants or the 15-minute shard budget, split it into two PRs on the named boundary (6a-3a into TTML and MicroDVD PRs; 6a-3b into `style.rs`/`koma-core` and `ass_writer.rs` PRs).
- Commit messages follow AGENTS.md §6: subject `type(scope): summary`, imperative lowercase, ≤ 50 characters, at most five short bullets. The commit commands below omit the `Co-Authored-By:` trailer; the coordinator appends it when landing the work.
- Files in parallel tasks are disjoint except the shared rebase files listed under "Shared files and merge order" (`docs/verify-register.md`). Task 1 creates every module stub and declares every module in `lib.rs` so later tasks never edit `lib.rs` or `Cargo.toml`. Task 8 touches only `koma-sources`; Task 9 touches `koma-core`, `style.rs`, `ass_writer.rs`, the design docs and its verify rows; fuzz/docs tasks run last. Task 1 and Task 3 ship together in PR 6a-1, because Task 1's `pub(crate)` helpers would otherwise fail clippy's `-D warnings` as dead code.
- ADR-0026 says a parser gets a fuzz target when it is written. To keep the parsers' files disjoint, all five targets land in Task 10 (PR 6a-4); Task 11 records this deviation in `docs/progress.md`. 6b Task 9 adds the two libass bridge targets (`libass_script`, `libass_chunk`) later in the same files (second PR rebases).
- Candidate UI and parser text is synthetic. Encoding inputs are built inside the tests with `encoding_rs` (or UTF-16 bytes from `encode_utf16`) from multi-sentence text; no hand-made binary fixtures are committed in 6a.

## Review Focus
1. **Hostile or truncated text:** malformed timings are skipped and reported only when no valid cue survives; giant inputs, DTDs/entity expansion, deep XML and non-UTF-8 bytes must return an error or a lenient cue list, never panic, allocate past the 16 MiB bound, or loop forever. Tests: Tasks 1–6 (error cases, node/depth limits, lenient skip tests, fuzzing) and Task 2 (`input_over_16_mib_is_refused_before_decoding`).
2. **Wrong encoding guess:** ASCII-heavy UTF-16 without a BOM, UTF-8 containing a NUL, short legacy files or the exact 4-NUL/8× parity boundaries must not turn into mojibake or UTF-16 garbage. Tests: Task 2 (`bomless_utf16_uses_the_nul_pattern_only_in_the_first_4_kib`, the NUL-count and 8× boundary tests, `utf8_with_a_null_byte_stays_utf8`, all legacy inputs built in-test with their guessed encoding names asserted). The encoded FFmpeg sidecar clips for integration tests are added by 6b Task 8.
3. **Sloppy real subtitle files:** missing blank lines, BOMs, CRLF/CR/LF, comma millisecond separators, stale cue indices, ASS `{\an8}` overrides in SRT, WebVTT timestamp/ruby tags, nested/unclosed tags, broken cues among good ones and overlapping cues must parse deterministically. Tests: Tasks 1, 3, 4, 5 and 6 (lenient cases and CR-only tests), plus every parser's sorted/overlap test.
4. **Ambiguous sidecar names:** dotted film names, case-insensitive `Subs`, language-like words (`hi` as Hindi versus the HI flag), VobSub `.sub` versus MicroDVD `.sub`, duplicate matches, another video's stem (`Movie.Part2.mkv`) and the documented sort order must agree with the patterns. Tests: Task 7 (all patterns, BCP 47 primary subtags, dotted names, duplicates, predicate for `.sub`, fallback exclusion).
5. **ASS text injection, placement and rounding:** braces, backslashes, controls, leading spaces, `YCbCr Matrix: None`, anchored placement and cue placement must not become unintended override tags or shift the cue box; nanosecond-to-centisecond conversion must round consistently and never emit a zero-length event. Tests: Task 9 (`escapes_...`, `placement_writes_...`, `times_round_to_centiseconds`, proptest round trip; narrowed **[Verify] V-95** is closed by 6b Task 5 (PR 6b-2a) after its libass round-trip render test — backslash width equality proving U+2060 invisible and `\an`/`\pos` position assertions — and spec §7 event proptest pass; 6b Task 7 only verifies the closure).

## Files and Pull Request Batches

| PR | Tasks | Files | Mutant estimate |
|---|---|---|---|
| **6a-1** | 1, 3 | `Cargo.toml`, `Cargo.lock`, `crates/koma-subs/{Cargo.toml, README.md, src/{lib.rs, error.rs, cue.rs, markup.rs, text.rs, srt.rs, webvtt.rs, ttml.rs, microdvd.rs, sidecar.rs, style.rs, ass_writer.rs}}`, `crates/koma-subs/tests/fixtures/formats/sample.srt` | ~70–95 (Task 1 markup/timestamps/colour ≈70, SRT ≈20–25); ships first as the crate skeleton and first parser so no helper is dead code |
| **6a-2a** | 2, 4 | `crates/koma-subs/src/{text.rs, webvtt.rs}`, `crates/koma-subs/tests/fixtures/formats/sample.vtt`, `docs/verify-register.md` (V-96 row) | ~90–110 (text + WebVTT) |
| **6a-2b** | 7, 8 | `crates/koma-subs/src/sidecar.rs`, `crates/koma-sources/src/{local.rs, lib.rs}`, `crates/koma-sources/README.md` | ~75–95 (sidecar ≈60–80, listing ≈15) |
| **6a-3a** | 5, 6 | `crates/koma-subs/src/{ttml.rs, microdvd.rs}`, `crates/koma-subs/tests/fixtures/formats/{sample.ttml,sample.sub}` | ~160–200 (TTML ≈120–170, MicroDVD ≈30–50); expected to split into a Task 5 TTML PR and a Task 6 MicroDVD PR if the measured count is above 150 |
| **6a-3b** | 9 | `crates/koma-subs/src/{style.rs, ass_writer.rs}`, `crates/koma-core/src/{subtitle.rs, lib.rs}`, `crates/koma-core/README.md`, `docs/design/{theme-tokens.md, ui-spec.md, mockup/{app.css, app.js}}`, `docs/verify-register.md` (V-95, V-97 rows) | ~70–90 (writer/style ≈70–90); split out so 6b-1b (Task 4) can start after 6a-3b without waiting for 6a-3a (TTML/MicroDVD); 6b does not wait on 6a-3a |
| **6a-4** | 10, 11 | `fuzz/{Cargo.toml, Cargo.lock, README.md, fuzz_targets/{subtitle_text,srt,webvtt,ttml,microdvd}.rs}`, `.github/workflows/scheduled.yml`, `crates/koma-subs/README.md`, `crates/{koma-core,koma-sources}/README.md` (check/finalize), `docs/{progress.md, verify-register.md, testing/{sample-media.md, strategy.md}, architecture/overview.md, roadmap.md, glossary.md}`, this plan | no gate mutants (fuzz is excluded; docs) |

Mutant numbers are the bottom-up estimates from review 2. 6a uses spec §3's pure-Rust bound (split near ~150 mutants, hard limit 200 or the 900 s shard); 6b's ~90-per-PR threshold applies to its libass/xtask code. Record the measured `cargo mutants --list --in-diff` count before each push and split the PR into two PRs on the named boundary if it approaches ~150 mutants (6a-3a is expected to split into a Task 5 TTML PR and a Task 6 MicroDVD PR if the measured count is above 150; 6b does not wait on 6a-3a).

### Shared files and merge order (R1)
Both plans follow this order. The second pull request to merge rebases the shared files.

1. **PR 6a-1 merges first** (Tasks 1 + 3): the crate, `Cargo.lock`, module list, README skeleton, shared helpers and SRT. **6b-1a (Tasks 1–3: ADR-0052, xtask stack, CI/Flatpak packages) may branch from `main` after 6a-1 and does not wait for 6a-3b.**
2. **PRs 6a-2a, 6a-2b, 6a-3a and 6a-3b merge in any order after 6a-1** (disjoint files apart from the shared `docs/verify-register.md` rows, where the second PR rebases); 6a-4 merges last. **6b-1b (Task 4 alone: face-metric `size_points`, `fonts.rs`) and anything touching `style.rs`, `ass_writer.rs` or the token docs must wait for 6a-3b (Task 9) to merge, not for all of 6a**; 6b-1a (Tasks 1–3) does not wait for 6a-3b, and Task 1 drops all token edits (`theme-tokens.md`, `ui-spec.md` and the mock-up are 6a-owned).
3. **Two merge chains:** `6a-1 → 6b-1a` and `6a-3b + 6b-1a → 6b-1b → 6b-2a → 6b-2b` (6a-2a/6a-2b/6a-3a/6a-4 are independent, with 6a-4 rebasing shared docs/workflow files as needed). 6b-1a (Tasks 1–3) rebases on 6a-1 and, for `scheduled.yml` and `docs/verify-register.md`, on whichever 6a PR landed first; 6b-1b (Task 4 alone) rebases on 6a-1 and 6a-3b for `style.rs`/tokens. 6b adds only the face-metric size conversion (`fontsize_for_em`; `size_points` is computed in integer arithmetic, `(em * (WIN_ASCENT + WIN_DESCENT) + UNITS_PER_EM / 2) / UNITS_PER_EM` with `u32` constants for the bundled face's OS/2 win ascent+descent, 24/32/42 logical px → 32/43/56, with no `u32`↔`f32` casts, derived by a test parsing the bundled face's OS/2 table), `fonts.rs`, `ffi/*`, `live.rs`, `canvas.rs`, `colour.rs` and `build.rs`. `size_for_height`/`outline_for_height` are not added (libass scales to the configured frame size). CI/scheduled packages land in 6b-1a, the same PR as the first libass build, so 6b-1a's own CI checks pass.

| Shared file | 6a owner (PR) | 6b addition (PR) | Rule |
|---|---|---|---|
| `crates/koma-subs/src/lib.rs` | Task 1 (6a-1) declares all 6a modules | Task 4 adds `pub mod fonts;` (6b-1b); Task 5 adds `mod ffi; mod live;` and re-exports (6b-2a); Task 6 adds `mod colour; pub mod canvas;` and re-exports (6b-2b) | 6b rebases on 6a-1; 6a never edits `lib.rs` after Task 1 |
| `crates/koma-subs/src/style.rs` | Task 9 (6a-3b) creates constants and helpers | Task 4 (6b-1b) adds face-metric conversion constants/`fontsize_for_em` after 6a-3b and changes only the `size_points` body (integer arithmetic → 32/43/56, no `u32`↔`f32` casts) and its `size_points_maps_small_medium_large` expectation | Wait for 6a-3b; never rename/redefine 6a constants or add a second token test |
| `crates/koma-subs/src/ass_writer.rs` | Task 9 (6a-3b) owns writer and tests | Task 5 (6b-2a) may modify escaping/placement code and its tests **only** if the libass round-trip render test (V-95) proves the escaping/placement assumption wrong, with measured evidence | 6a owner; no other 6b edit; 6b tests take font sizes from `style::size_points()`/constants, never literals |
| `docs/design/theme-tokens.md`, `ui-spec.md`, `mockup/{app.css, app.js}` | Task 9 (6a-3b) owns the four subtitle rows and mock-up styling | none (6b Task 1 drops token edits; all rows keep the spelling `@ 75%`) | 6b must not edit these files |
| `crates/koma-subs/README.md` | Task 1 skeleton, Task 11 final API/invariants (6a-4) | Task 7 appends libass sections (6b-2b) | 6b appends after 6a-4; never creates the file |
| `crates/koma-sources/README.md` | Task 8 adds `list` (6a-2b), Task 11 checks | none | 6a-only |
| `crates/koma-core/README.md` | Task 9 adds `subtitle` module (6a-3b), Task 11 checks | none | 6a-only |
| `.github/workflows/scheduled.yml` | Task 10 adds the five subtitle fuzz targets (6a-4) | Task 3 adds Linux libass packages and `patch` to every build job (6b-1a, the same PR as the first libass build so its CI checks pass); Task 9 adds `libass_script` and `libass_chunk` fuzz targets, seeding and steps (6b-2a) | second PR rebases; keep every package line, the existing `demux`/`probe_mapping` targets, 6a's five parser targets and 6b's two libass targets (nine in total); the scheduled package lines land in 6b-1a with Task 2's stack build |
| `fuzz/Cargo.toml`, `Cargo.lock`, `README.md`, `fuzz_targets/` | Task 10 creates the five targets (6a-4) | Task 9 adds the two libass bridge targets (`libass_script`, `libass_chunk`) (6b-2a) | second PR rebases; keep every target and the single `koma-subs` dependency; 6a's workflow must run `cargo xtask ffmpeg build` and env because `fuzz/` depends on `koma-ffmpeg` |
| `docs/testing/sample-media.md` | Task 11 adds the four synthetic format fixtures (6a-4) | Task 8 adds generated clips and sidecar files (6b-2a) | second PR rebases |
| `docs/verify-register.md` | Task 2 adds V-96 with a marker in `text.rs` (6a-2a); Task 9 adds V-95 and V-97 with markers in `ass_writer.rs`/`style.rs` (6a-3b); Task 11 repeats markers in README and extends `Where` (6a-4) | Each 6b task adds the row for its own `[Verify]` markers in its PR (6b-1a, 6b-1b, 6b-2a; 6a rows are V-95..V-97 and 6b's start at V-98); Task 5 closes V-95 citing `ass_writer_round_trip_renders_the_expected_events` and `ass_writer_events_round_trip_through_libass` (6b-2a); Task 7 closes V-29 and V-101 and adds the remaining 6b rows V-102/V-103 (6b-2b) | IDs do not overlap; each row lands in the PR that first adds its `[Verify]` marker; second PR rebases |
| `docs/progress.md`, plan checkboxes | coordinator after each merge; Task 11 final 6a note (6a-4) | Task 7 final 6b note (6b-2b) | coordinator updates after each merge plus each plan's final task (6a Task 11, 6b Task 7); other parallel branches never edit it |
| `docs/{architecture/overview.md, glossary.md, roadmap.md, testing/strategy.md}` | Task 11 (6a-4) | Task 7 appends 6b terms/status (6b-2b) | second PR rebases; `strategy.md` stays 6a-owned and names the existing `demux`/`probe_mapping`, 6a's five parser targets and 6b's two libass targets (nine in total) |

### Parallel map
- Task 8 may start from the beginning alongside Task 1/3; its PR 6a-2b merges after 6a-1.
- After PR 6a-1 merges (Tasks 1 and 3), Tasks 2 and 4 (PR 6a-2a), Tasks 5 and 6 (PR 6a-3a), Tasks 7 and 8 (PR 6a-2b, 7 after Task 1), and Task 9 (PR 6a-3b) may run concurrently on separate agent branches. Files are disjoint except the shared `docs/verify-register.md` rows (V-96 in 6a-2a; V-95/V-97 in 6a-3b), where the second PR rebases.
- Task 10 waits for Tasks 2–6. Task 11 waits for all code tasks and Task 10. 6b-1a (Tasks 1–3) starts after `6a-1`; 6b-1b (Task 4: font/style work) starts after PR 6a-3b merges, not after all of 6a, and 6b does not wait on 6a-3a. If a PR's measured mutant count approaches ~150 or the 15-minute shard budget, split it into two PRs on the named boundary rather than weakening tests: 6a-3a into a TTML PR (Task 5) and a MicroDVD PR (Task 6); 6a-3b into a `style.rs`/`koma-core` PR and an `ass_writer.rs` PR.

### PR checkpoint (end of each pull request)
- [ ] Stage every new `.rs` file; run `cargo mutants --list --in-diff <diff> | wc -l` in the worktree and record the measured count in the PR before pushing (split into two PRs on the named boundary if it approaches ~150 mutants).
- [ ] Run `cargo xtask ci --base origin/main` with `TMPDIR` on a disk filesystem (and a current `cargo xtask ffmpeg build`); every line `[ok]`, with mutant counts recorded in the PR.
- [ ] After the merge, the coordinator updates `docs/progress.md` "In flight" and ticks the completed task boxes in this plan (the plan's final task, 6a Task 11, writes the 6a completion note); only the crate README named in the table above is edited on the branch.
- [ ] Open the pull request with the template and gate output; record an independent whole-branch review as a PR comment; squash-merge when all required checks are green (ADR-0036, ADR-0047). The coordinator appends the `Co-Authored-By:` trailer to commit messages.

---

### Task 1: Crate skeleton, cue model, shared parsing helpers (PR 6a-1, with Task 3)

**Files:**
- Modify: `Cargo.toml` (add `crates/koma-subs` after `crates/koma-sources`), `Cargo.lock` (generated)
- Create: `crates/koma-subs/Cargo.toml`
- Create: `crates/koma-subs/README.md`
- Create: `crates/koma-subs/src/lib.rs`
- Create: `crates/koma-subs/src/error.rs`
- Create: `crates/koma-subs/src/cue.rs`
- Create: `crates/koma-subs/src/markup.rs`
- Create stubs (module docs only, no items): `crates/koma-subs/src/{text.rs, srt.rs, webvtt.rs, ttml.rs, microdvd.rs, sidecar.rs, style.rs, ass_writer.rs}`

**Parallel:** Ships in PR 6a-1 together with Task 3; the PR gate runs after Task 3's commit, when every shared helper has a non-test caller (do not run the full gate between the two commits). Must finish before Tasks 2–7 and 9. Task 8 may run alongside.

**Interfaces:**
- Crate dependencies: `koma-core = { path = "../koma-core" }`, `encoding_rs = "0.8.44"`, `chardetng = "1.0.0"`, `roxmltree = "0.21.3"`, `thiserror = "2.0.21"`; dev-dependency `proptest = "1.12.0"`. Workspace fields and `[lints] workspace = true` as in `crates/koma-core/Cargo.toml`.
- `lib.rs`: `#![deny(unsafe_code)]`, `#![deny(missing_docs)]`; private `mod error; mod markup;`; public `pub mod ass_writer; pub mod cue; pub mod microdvd; pub mod sidecar; pub mod srt; pub mod style; pub mod text; pub mod ttml; pub mod webvtt;`; `pub use error::ParseError;`.
- `cue.rs`:
  - `pub struct Cue { pub start: MediaTime, pub end: MediaTime, pub text: Vec<Span>, pub position: Option<Placement> }` (`Clone, Debug, PartialEq, Eq`).
  - `pub enum Span { Text { text: String, style: SpanStyle }, LineBreak }`.
  - `pub struct SpanStyle { pub italic: bool, pub bold: bool, pub underline: bool, pub colour: Option<Colour> }` (`Clone, Copy, Debug, Default, PartialEq, Eq`).
  - `pub struct Colour { pub red: u8, pub green: u8, pub blue: u8 }` (`Clone, Copy, Debug, PartialEq, Eq`) with `pub fn parse_css(value: &str) -> Option<Colour>`: case-insensitive `#RGB`, `#RRGGBB`, `#RRGGBBAA` ignoring alpha; named `black` (0,0,0), `white` (255,255,255), `red` (255,0,0), `green` (0,128,0), `lime` (0,255,0), `blue` (0,0,255), `yellow` (255,255,0), `cyan` (0,255,255), `magenta` (255,0,255); and decimal `rgb(r,g,b)` / `rgba(r,g,b,a)` (trimmed ASCII spaces; `r`, `g`, `b` are 0..=255 integers; for `rgba` the alpha is a valid 0..=1 or 0..=255 decimal and is ignored). Anything else (including `transparent`, wrong component counts, out-of-range values) is `None`.
  - `pub enum VerticalAnchor { Top, Center, Bottom }` with `Default = Bottom` (`Clone, Copy, Debug, PartialEq, Eq`).
  - `pub struct Placement { pub line: Option<Percent>, pub anchor: VerticalAnchor, pub position: Option<Percent>, pub align: Align }` (`Clone, Copy, Debug, PartialEq, Eq`). `line` is a percentage from the top of the frame; `anchor` is the cue box's vertical anchor at that line (replaces the old percentage-only bucket).
  - `pub struct Percent(u16)` in hundredths of a percent: `pub const fn from_hundredths(value: u16) -> Option<Percent>` accepts `0..=10_000`, and `pub const fn hundredths(self) -> u16`.
  - `pub enum Align { Start, Center, End }` with `Default` = `Center` (`Clone, Copy, Debug, PartialEq, Eq`).
  - `pub(crate) fn strip_bom(input: &str) -> &str`, `pub(crate) fn sort_cues(cues: &mut Vec<Cue>)` (stable by `start`), `pub(crate) fn push_text(spans: &mut Vec<Span>, style: SpanStyle, text: &str)` (merges adjacent text with equal style and drops empty), `pub(crate) fn push_break(spans: &mut Vec<Span>)` (appends a `LineBreak`; consecutive breaks are kept so intentional empty lines survive), `pub(crate) fn trim_breaks(spans: &mut Vec<Span>)` (removes leading and trailing `LineBreak`s only; called when each parser finalises a cue).
  - `pub(crate) fn lines(input: &str) -> Vec<(usize, &str)>`: splits LF, CRLF and lone CR, returns 1-based line numbers and text without terminators; a trailing terminator does not add an empty line; empty input returns an empty vector.
  - `pub(crate) fn parse_timestamp(text: &str) -> Option<MediaTime>`: trims, accepts `HH:MM:SS[,|.]F`, `H:MM:SS[,|.]F` and `MM:SS[,|.]F`, fractional part 1–3 digits (scaled to milliseconds: `.5` = 500 ms, `.05` = 50 ms), minutes/seconds `00..=59`, rejected for signs, missing fields, bad separators or `MediaTime` overflow.
- `markup.rs`: `pub(crate) fn parse_tagged(input: &str) -> Vec<Span>` supporting case-insensitive `<i>`, `<b>`, `<u>`, `<font ...>` with single-quoted, double-quoted or unquoted attributes and several attributes, their closing tags, `<br>`/`<br/>`, every newline as `LineBreak`, HTML entities `&amp; &lt; &gt; &quot; &nbsp; &lrm; &rlm;`, nested styles, unclosed tags applying to the end, unmatched closing tags ignored, and unknown `<...>` markup kept as literal text. Uses `Colour::parse_css`; recognised tags are always removed and a `<font>` without a valid colour starts no colour change (its text stays plain) but still pushes a style-stack entry so its `</font>` pops the matching level.
- `error.rs`: `#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)] #[non_exhaustive] pub enum ParseError { TooLarge, Malformed { line: usize }, InvalidTiming { line: usize }, InvalidTime { line: usize }, InvalidXml, XmlLimit, MissingFrameRate, InvalidFrameRate }` with plain messages and no user data. `InvalidTime { line }` is TTML's cue-level bad time (first bad line when no valid cue survives); `InvalidFrameRate` is file/argument level (fps line or caller rate).

- [x] **Step 1: Write the failing tests** (in the test modules of `cue.rs`, `markup.rs`, `error.rs`)
  - `cues_sort_by_start_and_keep_overlaps`: input cues in order `[2..4, 1..3, 1..2]`; a stable sort by `start` yields `[1..3, 1..2, 2..4]` (equal starts keep input order: `1..3` before `1..2`), all three full cues kept; this also pins stability.
  - `percent_is_hundredths_of_a_percent_and_rejects_above_100`: `from_hundredths(5000) == Some(50 %)`, `10_000` valid, `10_001` and `u16::MAX` `None`.
  - `vertical_anchor_and_align_defaults`: `VerticalAnchor::default() == Bottom`, `Align::default() == Center`.
  - `colour_parses_hex_named_rgb_and_eight_digit_values`: `#f80` → `(255,136,0)`, `#102030` → `(16,32,48)`, `#10203040` → `(16,32,48)`, `Yellow` → `(255,255,0)`, `Green` → `(0,128,0)`, `Lime` → `(0,255,0)`, `rgb(16, 32, 48)` → `(16,32,48)`, `rgba(16,32,48,0.5)` → `(16,32,48)`, `#12`, `transparent`, `rgb(1,2)`, `rgb(300,0,0)` → `None`.
  - `push_text_merges_adjacent_text_with_the_same_style`: two adjacent calls with one style produce one span; a changed style or a break keeps separate spans; empty text adds nothing.
  - `push_break_keeps_consecutive_breaks_and_trim_breaks_removes_edges`: two `push_break` calls add two `LineBreak`s (do not collapse); `trim_breaks` removes leading and trailing breaks only, keeping interior and consecutive interior breaks, and leaves text-only or empty spans unchanged.
  - `lines_splits_lf_crlf_and_cr`: `"a\r\nb\nc\rd\n"` → `[(1,"a"),(2,"b"),(3,"c"),(4,"d")]`; `""` → `[]`; `"a\r\rb"` → `[(1,"a"),(2,""),(3,"b")]`.
  - `markup_tags_nest_and_unclosed_tags_apply_to_the_end`: `<i>a <b>b</b> c` gives italic `a`, bold+italic `b`, italic `c`; `<i>a` stays italic to the end; `a</i>b` is plain `ab`.
  - `markup_reads_font_colour_line_breaks_and_entities`: `<font color="#ff0000">x</font><br>y &amp; z` gives red `x`, `LineBreak`, plain `y & z`; `&lrm;`/`&rlm;` become U+200E/U+200F; `<font color="bogus">x</font>` drops the tag and keeps plain `x`.
  - `markup_handles_unquoted_multiple_font_attributes_and_nested_fonts`: `<font color=#ff0000>a</font>`, `<font face='x' color='red'>b</font>`, and `<font color=red><font face='x'>c</font>d</font>` gives red `cd` (the inner colour-less font pops its no-op entry, leaving the outer red).
  - `markup_keeps_unknown_tags_literal`: `<span class="x">a</span>` stays literal text.
  - `strip_bom_removes_only_a_leading_bom`: `"\u{feff}a\u{feff}"` → `"a\u{feff}"`; no BOM unchanged.
  - `parse_timestamp_accepts_comma_dot_and_optional_hours`: `00:01:02,345`, `00:01:02.345`, `01:02,345`, `00:59:59,999` → exact `MediaTime::from_millis` values; `01:02,5` → 500 ms fraction, `01:02.05` → 50 ms fraction.
  - `parse_timestamp_rejects_bad_fields_and_overflow`: `00:60:00,000`, `00:00:60,000`, `01:02:03`, `-00:00:01,000`, `00:00:00.1234`, `x`, and an overflowing hour string → `None`.
  - `every_parse_error_has_a_message`: every variant's `to_string()` is non-empty and has no path-like text.

- [x] **Step 2: Run tests to verify they fail**
  Run: `cargo test -p koma-subs` — Expected: compile errors because the crate/tests are not implemented yet.
- [x] **Step 3: Create the crate, stubs and the helpers** with the signatures and values above; keep `README.md` with purpose, public API ("filled in as 6a lands"), invariants and how to test so `check-docs` finds it.
- [x] **Step 4: Run tests to verify they pass**
  Run: `cargo test -p koma-subs` — Expected: all tests in `cue`, `markup`, `error` pass; the other modules are empty.
- [x] **Step 5: Commit**
  ```bash
  git add Cargo.toml Cargo.lock crates/koma-subs
  git commit -m "feat(subs): add subtitle crate skeleton" -m "- add cue model, markup and clock parsing
  - declare parser modules for parallel work"
  ```

### Task 2: Text encoding detection (PR 6a-2a)

**Files:**
- Modify: `crates/koma-subs/src/text.rs`
- Modify: `docs/verify-register.md` (add the V-96 row with its marker in `text.rs`)

**Parallel:** With Tasks 4, 5, 6, 7, 9 after PR 6a-1; files disjoint except `docs/verify-register.md`, where Task 9's V-95/V-97 rows cause a rebase if both PRs run in parallel.

**Interfaces:**
- Consumes: `ParseError::TooLarge`.
- Produces: `pub const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;`, `pub fn decode(bytes: &[u8]) -> Result<String, ParseError>`; private `fn detect(bytes: &[u8]) -> Result<&'static encoding_rs::Encoding, ParseError>` (tests in the module assert the guessed encoding's `.name()`).
- Detection order: reject over-limit before any decoding; UTF-8 BOM; UTF-16 LE/BE BOM (`encoding_rs::Encoding::for_bom`); BOM-less UTF-16 from the first 4 KiB (`bytes[..min(len, 4096)]`) by NUL parity: at least 4 NULs total in the window, and the dominant parity count is **strictly more than** 8× the other parity's count → LE when odd offsets dominate, BE when even offsets dominate; strict UTF-8; else `chardetng::EncodingDetector::new(Iso2022JpDetection::Deny)` (ISO-2022-JP is 7-bit and already accepted by strict UTF-8, so `Allow` is dead), `feed(bytes, true)`, `guess(None, Utf8Detection::Allow)`, decode through `encoding_rs`. BOMs are removed.
- **[Verify] V-96:** accuracy on real-world legacy files beyond the generated test texts; mark in the module doc comment and add the row to `docs/verify-register.md` in this PR (create the `Subtitles` group after Slint UI if it is absent; otherwise append to it): "`chardetng` 1.0.0 detects real-world legacy subtitle files (Windows-1252, CP1251, Shift_JIS, GBK, Big5) as reliably as the generated multi-sentence test texts; UTF-16 BOM/NUL handling is test-covered" — where `crates/koma-subs/src/text.rs` (Task 11 also adds the marker to `crates/koma-subs/README.md` and extends `Where`) — resolved on the owner's real subtitle samples — Claude — Open.

- [x] **Step 1: Write the failing tests** (all inputs built in the tests; no binary fixture files)
  - Helper `legacy_sample()` returns per-encoding source text (plain synthetic SRT lines, `.srt`-shaped, CRLF line ends, MIT). Per-encoding minimums: at least 300 non-ASCII characters and at least 5 distinct sentences for CP1251, Shift_JIS, GBK and Big5; at least 60 accented letters across at least 8 distinct sentences for Windows-1252 (accented letters are only 3–8 % of French/Spanish text, so 300 would need padding):
    - Windows-1252: `Café, déjà vu — señor…` sentences (≥ 8 distinct sentences, ≥ 60 accented letters, e.g. about a lantern, a rainy street, a letter, a window and a song).
    - CP1251: `Привет, мир! Это проверка кодировки.…` (5 sentences, ≥ 300 non-ASCII characters).
    - Shift_JIS: `こんにちは、世界。文字コードの確認です。…` (5 sentences, ≥ 300 non-ASCII characters).
    - GBK: `你好，世界。这是编码检测测试。…` (5 sentences, ≥ 300 non-ASCII characters).
    - Big5: `你好，世界。這是編碼檢測測試。…` (5 sentences, ≥ 300 non-ASCII characters).
  - Build encoded bytes with `WINDOWS_1252.encode(expected)`, `WINDOWS_1251.encode(expected)`, `SHIFT_JIS.encode(expected)`, `GBK.encode(expected)`, `BIG5.encode(expected)`; assert no encoding errors. Build UTF-16 bytes from `expected.encode_utf16()` with `to_le_bytes`/`to_be_bytes` (with or without BOM as needed); encoding_rs cannot encode UTF-16.
  - Tests:
    - `utf8_and_utf8_bom_decode_without_the_bom` (plain, with BOM, and mixed valid UTF-8; guessed names `UTF-8`).
    - `utf16_boms_decode_and_preserve_other_text` (LE and BE with BOM, BOM stripped, exact text; guessed names `UTF-16LE`/`UTF-16BE`).
    - `bomless_utf16_uses_the_nul_pattern_only_in_the_first_4_kib` (LE and BE no-BOM inputs; a NUL-heavy UTF-8 region after byte 4096 must not flip the guess; guessed names). Add `nul_parity_threshold_boundaries`: 3 NULs stays UTF-8, 4 same-parity NULs is UTF-16; dominant exactly 8× the other stays UTF-8, 8×+1 is UTF-16; NULs at byte offsets 4095 included and 4096 excluded (test the private detection helper directly, or build byte arrays with those positions).
    - `utf8_with_a_null_byte_stays_utf8` (valid UTF-8 containing one NUL is not treated as UTF-16).
    - `legacy_encodings_are_guessed_and_decoded`: for each of the five encodings, assert `detect(&bytes)?.name()` is `windows-1252`, `windows-1251`, `Shift_JIS`, `GBK` or `Big5` respectively and `decode(&bytes)? == expected`. If chardetng misdetects a generated sample, change the sample text (never the code or the test) and say so in the README.
    - `input_over_16_mib_is_refused_before_decoding` (`vec![0; MAX_TEXT_BYTES + 1]` → `Err(ParseError::TooLarge)`; `MAX_TEXT_BYTES` ASCII input decodes).
- [x] **Step 2: Run tests to verify they fail**
  Run: `cargo test -p koma-subs text::` — Expected: compile error, `decode`/`MAX_TEXT_BYTES` missing.
- [x] **Step 3: Implement `decode`** following the detection order above; no panic on odd-length or malformed UTF-16 (encoding_rs replacement is acceptable); no allocation before the size check; unit-test every branch of the NUL heuristic with the boundary cases. Add the V-96 row to `docs/verify-register.md`.
- [x] **Step 4: Run tests to verify they pass**
  Run: `cargo test -p koma-subs text::` — Expected: all pass.
- [x] **Step 5: Commit**
  ```bash
  git add crates/koma-subs/src/text.rs docs/verify-register.md
  git commit -m "feat(subs): detect subtitle text encoding" -m "- handle BOMs, BOM-less UTF-16, UTF-8 and legacy code pages
  - refuse inputs over the 16 MiB limit
  - test legacy encodings with generated text
  - record V-96 in the verify register"
  ```

### Task 3: SRT parser (PR 6a-1, with Task 1)

**Files:**
- Modify: `crates/koma-subs/src/srt.rs`
- Create: `crates/koma-subs/tests/fixtures/formats/sample.srt` (two overlapping UTF-8 cues, one with `<i>`, synthetic)

**Parallel:** With Task 1 in PR 6a-1 (Task 1 first, then this commit, then the PR gate). Other tasks start after 6a-1.

**Interfaces:**
- Consumes: `Cue`, `Placement`, `VerticalAnchor`, `Align`, `ParseError`, `cue::{strip_bom, sort_cues, parse_timestamp, lines, trim_breaks}`, `markup::parse_tagged`.
- Produces: `pub fn parse(input: &str) -> Result<Vec<Cue>, ParseError>`.
- Behaviour:
  - Lines come from `cue::lines`; a line containing `-->` is a timing line: split at `-->`; parse the trimmed left side with `parse_timestamp`; parse only the first whitespace-separated token of the trimmed right side with `parse_timestamp`, ignoring trailing coordinates/settings (`X1:100 X2:600 Y1:50 Y2:80`); require `end > start`.
  - A numeric line directly before a timing line is an index and is never cue text; any other numeric line (for example a cue whose only text is `42`) is cue text. Missing blank lines are accepted: a new timing line (or an index line immediately followed by a timing line) starts the next cue. Text lines are joined with `\n`, converted with `markup::parse_tagged`, and finalised with `cue::trim_breaks` (leading/trailing breaks dropped, interior and consecutive breaks kept).
  - SRT ASS override blocks: remove every `{`…`}` block whose first character after `{` is `\`; a leading block containing `\an1`..`\an9` sets `Placement { line: None, anchor, position: None, align }` from the numpad mapping (1–3 Bottom, 4–6 Center, 7–9 Top; 1/4/7 Start, 2/5/8 Center, 3/6/9 End; so `\an8` is Top/Center). Literal braces not followed by `\` stay text.
  - Lenient skip: a cue with a malformed timing line, `end <= start` or a missing end is skipped and scanning continues after its text block. Remember the first bad line. If at least one cue survives, return it sorted (`sort_cues`). If none survive: if any timing-looking line was bad → `Err(ParseError::InvalidTiming { line: first_bad })`; else if there is non-whitespace content → `Err(ParseError::Malformed { line: first_nonblank })`; else `Ok(vec![])`.

- [x] **Step 1: Write failing tests** (inline strings plus `include_str!` fixture)
  - `parses_standard_cues_with_crlf_and_comma_milliseconds`: two cues; indices ignored; `start`/`end` exact `MediaTime`s; text spans plain.
  - `accepts_dot_milliseconds_bom_and_missing_blank_lines`: BOM stripped; `00:00:01.000 --> 00:00:02.000` accepted; a second timing line immediately after text starts the next cue; a numeric index before that timing line does not become cue text.
  - `numeric_cue_text_that_is_not_an_index_is_kept`: a cue whose only text line is `42` parses with text `42` (it is not followed by a timing line); a numeric line immediately before the next timing line is still treated as an index and dropped.
  - `cr_only_files_parse_like_lf`: the same two-cue file with `\r` line endings parses identically.
  - `inline_tags_become_spans_and_unknown_markup_stays_text`: `<i>`, `<b>`, `<u>`, `<font color="#ffff00">`; newlines in cue text become `LineBreak`.
  - `timing_lines_with_trailing_coordinates_are_accepted`: `00:00:01,000 --> 00:00:02,000  X1:100 X2:600 Y1:50 Y2:80` parses the cue with exact times and text.
  - `srt_ass_overrides_become_placement_and_are_dropped`: `{\an8}{\pos(1,2)}Hi` → `Placement { line: None, anchor: Top, position: None, align: Center }` and text `Hi`; `{\an1}` → Bottom/Start; `{\an2}` → Bottom/Center; `{\an3}` → Bottom/End; `{\an4}` → Center/Start; `{\an5}` → Center/Center; `{\an6}` → Center/End; `{\an7}` → Top/Start; `{\an9}` → Top/End; `{\an0}` and other `{\...}` blocks are dropped with no placement.
  - `leading_and_trailing_line_breaks_are_trimmed`: `<br>Hello<br><br>` → plain `Hello` (edge breaks dropped); `a<br><br>b` keeps two consecutive interior `LineBreak`s.
  - `malformed_timing_line_is_skipped_and_reported_when_no_cue_survives`: a good cue plus a bad `00:00:01,000 --> bad` cue returns the good cue; a file with only bad timings returns `Err(ParseError::InvalidTiming { line: 2 })` (line counted from 1, first bad line).
  - `text_without_any_timing_is_malformed`: non-empty file with no timing → `Err(ParseError::Malformed { line: 1 })`; empty/whitespace file → `Ok(vec![])`.
  - `zero_length_and_reversed_cues_are_skipped`: mixed good + `end == start`/`end < start` returns the good cues; only zero/reversed cues → `Err(ParseError::InvalidTiming { .. })` with the first bad line.
  - `cues_are_sorted_and_overlaps_are_kept`: out-of-order input sorted by start; overlapping kept.
  - `fixture_sample_srt_parses_expected_cues`: fixture gives 2 cues with exact times and first-cue italic span.
- [x] **Step 2: Run tests to verify they fail**
  Run: `cargo test -p koma-subs srt::` — Expected: compile error, `parse` missing.
- [x] **Step 3: Implement `parse`** as a line scanner over `cue::lines`; strip `\u{feff}` at the start; parse timing lines with `parse_timestamp` (first token after `-->`, ignoring coordinates); require `end > start`; collect text until a blank line, a timing line, or an index line immediately followed by a timing line (a numeric line not immediately followed by a timing line stays in the cue text); remove ASS override blocks and map a leading `\anN` to `Placement`; convert text with `markup::parse_tagged` and trim edge breaks with `cue::trim_breaks`; implement the skip/first-bad-line rule and finish with `sort_cues`.
- [x] **Step 4: Run tests to verify they pass**
  Run: `cargo test -p koma-subs srt::` — Expected: all pass.
- [x] **Step 5: Commit**
  ```bash
  git add crates/koma-subs/src/srt.rs crates/koma-subs/tests/fixtures/formats/sample.srt
  git commit -m "feat(subs): parse SubRip subtitles" -m "- accept comma/dot times, BOMs and missing blank lines
  - map inline tags to spans and sort overlapping cues
  - add synthetic SRT fixture"
  ```

### Task 4: WebVTT parser (PR 6a-2a)

**Files:**
- Modify: `crates/koma-subs/src/webvtt.rs`
- Create: `crates/koma-subs/tests/fixtures/formats/sample.vtt` (header, NOTE, STYLE and REGION blocks, one cue with settings and inline tags, synthetic)

**Parallel:** With Tasks 2, 5, 6, 7, 9 after PR 6a-1 (disjoint files).

**Interfaces:**
- Consumes: `Cue`, `Placement`, `VerticalAnchor`, `Percent`, `Align`, `ParseError`, `cue::{strip_bom, sort_cues, parse_timestamp, lines, trim_breaks}`, `markup::parse_tagged`.
- Produces: `pub fn parse(input: &str) -> Result<Vec<Cue>, ParseError>`.
- Behaviour:
  - Lines come from `cue::lines` (LF, CRLF, lone CR). Require the first non-empty line to start with `WEBVTT`; otherwise `Err(ParseError::Malformed { line: first_nonempty_line })`. Skip blocks whose first non-blank line is `NOTE`, `STYLE` or `REGION` (even when they contain `-->`).
  - Optional identifier lines before a timing line are ignored. A timing line is `start --> end settings`; shorter `MM:SS.mmm` and full `HH:MM:SS.mmm` (and comma milliseconds, lenient) are parsed with `parse_timestamp`; require `end > start`.
  - Cue settings tokens separated by spaces: `line:N%` sets `line`; optional `,start|center|middle|end` after the percentage sets `anchor` (default `Top` for a percentage line, per WebVTT line alignment); numeric `line:-1` and `vertical:*` are unsupported and ignored. `position:N%` sets `position`. `align:start|left` → `Start`, `center|middle` → `Center`, `end|right` → `End`. If no supported setting appears, `position` is `None`; if only an `align` setting appears, `Some(Placement { line: None, anchor: Bottom, position: None, align })`.
  - Inline markup preprocessing before `markup::parse_tagged`: drop karaoke timestamp tags `<HH:MM:SS.mmm>`/`<MM:SS.mmm>`; drop `<rt>…</rt>` content (keep the ruby base text); strip WebVTT structural start/end tags (`<v...>`/`</v>`, `<lang...>`/`</lang>`, `<ruby>`/`</ruby>`); strip class suffixes from `<i>`, `<b>`, `<u>` (`<i.x>` → `<i>`, `</i>` unchanged); rewrite every `<c>`/`<c.classes>` start tag to `<font color=...>` when one of the WebVTT default colour classes (`white`, `lime`, `cyan`, `red`, `yellow`, `magenta`, `blue`, `black`) is present (ignoring `bg_*` and unknown classes) or to a colour-less `<font>` otherwise, and rewrite every `</c>` to `</font>` (the colour-less `<font>` pushes and pops a no-op stack entry, so nested colour spans stay balanced); leave `<font>` tags for `markup::parse_tagged`. Then call `markup::parse_tagged` (entities include `&lrm;`, `&rlm;`) and finalise with `cue::trim_breaks`.
  - Lenient skip: a malformed cue timing or `end <= start` is skipped and scanning continues; remember the first bad line. If at least one cue survives, return it sorted. If none survive: `Err(ParseError::InvalidTiming { line: first_bad })` if any timing line was bad; else if the header is followed only by blanks or NOTE/STYLE/REGION blocks → `Ok(vec![])`; else → `Err(ParseError::Malformed { line: first_text_line })` where `first_text_line` is the first non-blank line after the header that is not part of a skipped block.

- [x] **Step 1: Write failing tests**
  - `parses_header_identifiers_short_timestamps_and_cue_settings`: header `WEBVTT` plus metadata ignored, optional identifier lines, `MM:SS.mmm` and `HH:MM:SS.mmm`; `line:80% position:20% align:start` → `Some(Placement { line: Some(80 %), anchor: Top, position: Some(20 %), align: Start })`; `line:80%,end` → anchor `Bottom`; `line:80%,center` → anchor `Center`; `align:end`/`center`; no settings → `position: None`.
  - `numeric_line_and_vertical_settings_are_ignored_without_failing`: `line:-1 vertical:rl` yields `position: None`; adding `align:center` yields `Some(Placement { line: None, anchor: Bottom, position: None, align: Center })`.
  - `ignores_note_style_and_region_blocks_even_with_arrows`: NOTE containing `00:00:01.000 --> 00:00:02.000`, STYLE CSS and REGION header are not cues; parsing continues after the next blank line.
  - `parses_inline_tags_entities_colour_and_newlines`: `<i>`, `<b>`, `<u>`, `<font color>`, `<c.class>` content kept, `&amp;`/`&lt;`/`&lrm;`/`&rlm;`, newline → `LineBreak`.
  - `webvtt_default_colour_classes_map_colours`: `<c.yellow>x</c>` → yellow span; `<c.bg_black.yellow>y</c>` → yellow span; `<c.foo>z</c>` → plain `z`.
  - `webvtt_class_suffixes_and_nested_colour_tags_are_preprocessed`: `<c.yellow><c.foo>z</c>w</c>` → yellow `zw` throughout; `<i.x>a</i>` → italic `a`; `<v Speaker>hi</v>` and `<lang en>hi</lang>` → plain `hi`.
  - `webvtt_karaoke_timestamps_and_ruby_text_are_dropped`: `<00:00:01.000>Hi <ruby>漢<rt>kan</rt></ruby>` → plain text `Hi 漢` with no zero-width timestamp or `rt` content.
  - `accepts_missing_blank_lines_bom_and_comma_milliseconds`: BOM, next timing line without blank separator, comma millisecond separator accepted.
  - `cr_only_files_parse_like_lf`: the same cue file with lone `\r` line endings parses identically.
  - `missing_webvtt_header_and_malformed_timing_are_refused`: no header → `Err(ParseError::Malformed { line: 1 })` (first non-empty line); a good cue plus a bad cue returns the good cue; only bad cues → `Err(ParseError::InvalidTiming { line: first_bad })`.
  - `header_only_and_note_style_region_only_files_are_empty`: `WEBVTT\n\nNOTE x\n` (header plus blank/NOTE/STYLE/REGION blocks only) → `Ok(vec![])`.
  - `text_blocks_without_any_timing_are_malformed`: `WEBVTT\n\njust text\n` → `Err(ParseError::Malformed { line: 3 })` naming the first non-blank text line after the header.
  - `leading_and_trailing_line_breaks_are_trimmed`: `<br>Hello<br><br>` → plain `Hello`; `a<br><br>b` keeps two consecutive interior `LineBreak`s.
  - `zero_length_and_reversed_cues_are_skipped`: mixed good + zero/reversed returns the good cue; only bad → `Err(ParseError::InvalidTiming { .. })`.
  - `cues_are_sorted_and_overlaps_are_kept`.
  - `fixture_sample_vtt_parses_expected_placement_and_spans`.
- [x] **Step 2: Run tests to verify they fail**
  Run: `cargo test -p koma-subs webvtt::` — Expected: compile error, `parse` missing.
- [x] **Step 3: Implement `parse`** following the behaviour above; reuse `cue::lines`, `parse_timestamp`, `sort_cues`, `trim_breaks`; preprocess cue text for WebVTT structural/timestamp/ruby/class tags (rewriting `<c...>`/`</c>` to `<font>`/`</font>` and stripping `<i>`/`<b>`/`<u>` class suffixes) before `markup::parse_tagged`; track the first bad timing line and the first non-blank text line for the skip/error rule.
- [x] **Step 4: Run tests to verify they pass**
  Run: `cargo test -p koma-subs webvtt::` — Expected: all pass.
- [x] **Step 5: Commit**
  ```bash
  git add crates/koma-subs/src/webvtt.rs crates/koma-subs/tests/fixtures/formats/sample.vtt
  git commit -m "feat(subs): parse WebVTT subtitles" -m "- skip NOTE, STYLE and REGION blocks
  - parse short timestamps, cue settings and inline tags
  - add synthetic WebVTT fixture"
  ```

### Task 5: TTML parser (PR 6a-3a)

**Files:**
- Modify: `crates/koma-subs/src/ttml.rs`
- Create: `crates/koma-subs/tests/fixtures/formats/sample.ttml` (TTML2/IMSC-shaped synthetic document with two cues, a style ref and a region with origin/extent/displayAlign)

**Parallel:** With Tasks 2, 4, 6, 7, 9 after PR 6a-1 (disjoint files; Task 6 shares PR 6a-3a as its sibling task).

**Interfaces:**
- Consumes: `roxmltree::{Document, ParsingOptions, Node}`, `Cue`, `Span`, `SpanStyle`, `Colour`, `Placement`, `VerticalAnchor`, `Percent`, `Align`, `ParseError`, `push_text`, `push_break`, `sort_cues`, `trim_breaks`.
- Produces: `pub const MAX_NODES: u32 = 100_000;`, `pub const MAX_DEPTH: usize = 64;`, `pub const MAX_ATTRIBUTES: usize = 256;`, `pub fn parse(input: &str) -> Result<Vec<Cue>, ParseError>`.
- Behaviour:
  - Parse with `ParsingOptions { allow_dtd: false, nodes_limit: MAX_NODES, entity_resolver: None }`; map `DtdDetected`/`NodesLimitReached` to `ParseError::XmlLimit`, other parse errors to `ParseError::InvalidXml`.
  - **Attribute limit (review 1 M2):** before `roxmltree` runs, a linear quote-aware pre-scan counts `=` outside quoted values in each start tag, skipping comments, CDATA and processing instructions and stopping at other declarations (which roxmltree rejects with DTD parsing disabled), and refuses any element with more than `MAX_ATTRIBUTES` (256) attributes using `ParseError::InvalidXml`. The cap exists because roxmltree 0.21.3 checks duplicate attributes pairwise (measured 2026-12-21: 65,535 attributes on one element took 3.7 s); a quoted `>` must not end the tag scan early.
  - **Depth:** element depth counted from the document's root element: `<tt>` is depth 1, its child depth 2, and so on. Reject any element at depth > 64 with `ParseError::XmlLimit` before descending (use a depth-guarded iterative traversal). Test with `<tt><body><div><p>` + 60 nested `<span>`s (depth 64) accepted and 61 nested spans (depth 65) refused.
  - Line numbers for cue-level errors come from `document.text_pos_at(node.range().start).row as usize` (roxmltree 0.21.3 `TextPos` rows are 1-based).
  - **Time expressions** (integer/rational arithmetic in `i128`, converted to nanoseconds with rounding half away from zero, checked into `MediaTime`; negative or overflowing or unknown expressions are invalid):
    - Clock time `hh:mm:ss` and `hh:mm:ss.frac` (1–9 fractional digits), minutes/seconds `00..=59`.
    - Frame clock `hh:mm:ss:ff` with the TTML parameter attributes `ttp:frameRate` on `<tt>` (default 30) and `ttp:frameRateMultiplier="num den"` (default `1 1`); effective frame rate is `frameRate * num / den`; `ff < frameRate`; seconds = base + `ff * den / (frameRate * num)`.
    - Offset metrics: `h`, `m`, `s`, `ms`, `f`, `t` with integer or decimal numeric part; `f` uses the effective frame rate; `t` uses `ttp:tickRate` when present, else if `ttp:frameRate` is specified the effective frame rate × `ttp:subFrameRate` (default 1), else 1 tick per second (TTML2 §7.2.12). Examples: `1.5s`, `500ms`, `50f` at 25 fps = 2 s, `123456789t` at `ttp:tickRate="10000000"` = 12.3456789 s, `5t` with no parameters = 5 s.
    - Container `begin` adds to descendants (checked addition); `end` or `dur` (`begin + dur`) produces a container end; when both are present the lesser of `dur` and `end - begin` applies (TTML1 sections 10.2.2/10.2.3, checked 2026-12-21 against the W3C text). A timed descendant's end is clipped to its container's end when the container has one; a `<p>` without its own `end`/`dur` uses the nearest container end; skip a `<p>` only when no end is resolvable. Require `end > start`.
  - **Whitespace:** apply `xml:space="default"` collapsing (any run of XML whitespace becomes one space; trim at the start and end of `<p>` and around `<br>`); inherit `xml:space="preserve"` from an ancestor and keep its text as written (XML line endings normalised). Whitespace-only formatting nodes add nothing. Finalise each cue text with `cue::trim_breaks`.
  - **Styles and regions:** collect `<style xml:id>` and `<region xml:id>` from a direct `<head>` child of `<tt>` (including its `<styling>`/`<layout>` descendants); definitions outside `<head>` are ignored; apply `style="id"` and inherited inline styles (`tts:fontStyle`, `tts:fontWeight`, `tts:textDecoration`, `tts:color` via `Colour::parse_css`, `tts:textAlign`, `<br/>` → `LineBreak`); nested inheritance from `body`/`div`/`p`/`span`. Referential styles may reference other styles (chained referential styling), followed at most 8 definitions deep with cycles ignored, in linear time. A region's `style` references supply its style properties and text alignment too; precedence is element inline over its referenced styles over inherited ancestor styling over region styling (region inline over region referenced styles). Document the precedence and depth/cycle rules in the rustdoc.
  - **Placement:** a region's `tts:origin="X% Y%"`, `tts:extent="W% H%"`, `tts:displayAlign` (`before` default → anchor Top at `line = origin_y`; `after` → anchor Bottom at `line = origin_y + extent_h`; `center` → anchor Center at `line = origin_y + extent_h / 2`, matched case-insensitively) and `tts:textAlign` (`start`/`left` → Start, `center` → Center, `end`/`right` → End; default Center; `middle` is not accepted). Horizontal `position` is computed from the region's box using the alignment that applies to the paragraph: `origin_x` for Start, `origin_x + extent_w / 2` for Center, `origin_x + extent_w` for End, so a paragraph or container `tts:textAlign` override moves the position to that edge or centre of the region while keeping the region's `line`/vertical anchor (review 1 M4). Percent values accept integer or up-to-2-decimal numbers; sums saturate at 100%; all values are integer hundredths of a percent and midpoints (`extent_h / 2`, `extent_w / 2`) round half up (e.g. `origin="20% 20%"`, `extent="60% 15.01%"`, `displayAlign="center"` gives `line = 27.51 %`). A missing `tts:extent` is treated as zero height (deliberate simplification; document in rustdoc). A region without percent geometry (a missing or non-percent `tts:origin`, or a non-percent `tts:extent`) is ignored for placement: the cue still parses without region `line`/`position`, while the region styles and text alignment still apply (document in rustdoc). `tts:textAlign` with no region yields `Some(Placement { line: None, anchor: Bottom, position: None, align })`. Apply region/styles to `p` and inherited containers.
  - Lenient skip: an element with an invalid `begin`/`end`/`dur` or resolved `end <= start`, or a `<p>` with no resolvable end, is skipped with its subtree and its line remembered. If at least one cue survives, return it sorted with overlaps kept. If none survives: non-empty TTML with at least one bad timed element → `Err(ParseError::InvalidTime { line: first_bad })`; a valid document with no cues → `Ok(vec![])`.

- [ ] **Step 1: Write failing tests**
  - `parses_clock_and_offset_times_with_begin_end_dur`: `begin="00:00:01.250" end="00:00:03.500"`, `begin="1.5s" dur="2s"`, `begin="500ms" end="2s"`; container `begin` adds to descendants; `end` and `dur` produce exact `MediaTime`s.
  - `parses_frame_and_tick_time_metrics`: `ttp:frameRate="25"` with `begin="00:00:01:12"` = 1.48 s; `begin="50f"` = 2 s; `ttp:tickRate="10000000"` with `begin="123456789t"` = 12.3456789 s; `begin="5t"` with no parameters = 5 s (1 tick per second); `ttp:frameRateMultiplier="1000 1001"` with frameRate 24 and `begin="10f"` = `MediaTime::from_nanos(417_083_333)` (10 × 1001 / 24000 s = 417_083_333.3 ns rounded half away from zero); a container `begin` adds to a child offset.
  - `text_inherits_and_clips_container_end`: `<div begin="0s" end="5s"><p begin="1s">A</p><p begin="1s" end="8s">B</p></div>` gives A `1..5` (inherits container end) and B `1..5` (clipped to it); a `<p begin="1s">` with no end and no container end is skipped, and if it is the only timed element the error is `InvalidTime`.
  - `invalid_time_expression_is_skipped_and_reported_when_no_cue_survives`: `begin="soon"` and negative offset → cue skipped; a file where all cues are invalid → `Err(ParseError::InvalidTime { line })` naming the first bad cue's line; a mix of good and bad cues returns the good ones.
  - `parses_nested_spans_colour_styles_and_line_breaks`: `<span tts:fontStyle="italic">`, `tts:fontWeight="bold"`, `tts:textDecoration="underline"`, `tts:color="#ff0000"`, `rgb(255,0,0)` and named colour; nested inheritance; `<br/>` → `LineBreak`; whitespace-only formatting nodes ignored.
  - `collapses_xml_whitespace_by_default_and_honours_preserve`: pretty-printed `<p>Hello\n      world</p>` → `Hello world`, `<p> a <br/> b </p>` yields `a`, break, `b`; `<p xml:space="preserve"> a  b </p>` keeps its spaces.
  - `leading_and_trailing_line_breaks_are_trimmed`: `<p><br/>Hello<br/><br/></p>` → plain `Hello`; `<p>a<br/><br/>b</p>` keeps two consecutive interior `LineBreak`s.
  - `parses_style_references_and_region_placement`: `<style xml:id="s1" tts:fontStyle="italic"/>` applied via `style="s1"`; `<region xml:id="r1" tts:origin="20% 80%" tts:extent="60% 15%" tts:displayAlign="after" tts:textAlign="start"/>` via `region="r1"` → `Some(Placement { line: Some(95 %), anchor: Bottom, position: Some(20 %), align: Start })`; without extent the same origin gives `line: Some(80 %)`, anchor Bottom (missing extent = zero height); `displayAlign="center"` with extent height 15 % gives midpoint 87.5 % and anchor Center; an odd extent (origin `20% 20%`, extent `60% 15.01%`, `displayAlign="center"`) gives `line: Some(27.51 %)` (half rounded up); `tts:textAlign` alone → `Some(Placement { line: None, anchor: Bottom, position: None, align })`.
  - `non_percent_region_origin_is_ignored`: a region with `tts:origin="20px 30px"` (or `10c 20c`) yields a cue that parses with no region placement (`Placement` absent unless another setting applies).
  - `doctype_is_refused_with_xml_limit`: `<!DOCTYPE tt ...>` → `Err(ParseError::XmlLimit)`.
  - `malformed_xml_is_refused_with_invalid_xml`: unclosed tag → `Err(ParseError::InvalidXml)`.
  - `more_than_the_node_limit_is_refused`: a document with `MAX_NODES + 1` nodes → `Err(ParseError::XmlLimit)` (build it from a repeated small element to keep the test bounded).
  - `nesting_deeper_than_64_is_refused`: `<tt><body><div><p>` plus 60 nested `<span>`s (depth 64) parses; 61 nested spans (depth 65) → `Err(ParseError::XmlLimit)`.
  - `bad_cue_is_skipped_and_good_cues_kept`: one `<p>` with `begin="soon"` or `end <= begin` among good ones returns the good cues; all bad → `Err(ParseError::InvalidTime { line: first_bad })`.
  - `cues_are_sorted_and_overlaps_are_kept`.
  - `fixture_sample_ttml_parses_expected_cues`.
- [ ] **Step 2: Run tests to verify they fail**
  Run: `cargo test -p koma-subs ttml::` — Expected: compile error, `parse` missing.
- [ ] **Step 3: Implement `parse`** following the behaviour above; keep pure helpers for time parsing (clock/frame/offset, tick-rate default, container end inheritance/clipping), percent parsing with half-up midpoint rounding, whitespace collapsing and region placement (missing or non-percent origins ignored, missing extent zero height); use `i128` checked/rational math; check depth before recursing; trim edge breaks with `trim_breaks`; track the first bad line for the skip rule; finish with `sort_cues`.
- [ ] **Step 4: Run tests to verify they pass**
  Run: `cargo test -p koma-subs ttml::` — Expected: all pass.
- [ ] **Step 5: Commit**
  ```bash
  git add crates/koma-subs/src/ttml.rs crates/koma-subs/tests/fixtures/formats/sample.ttml
  git commit -m "feat(subs): parse TTML subtitles" -m "- handle clock/offset times, styles and regions
  - reject DTDs, node counts over the cap and deep nesting
  - add synthetic TTML fixture"
  ```

### Task 6: MicroDVD parser (PR 6a-3a)

**Files:**
- Modify: `crates/koma-subs/src/microdvd.rs`
- Create: `crates/koma-subs/tests/fixtures/formats/sample.sub` (synthetic frame-based cues with `|` line break and a styling code)

**Parallel:** With Tasks 2, 4, 5, 7, 9 after PR 6a-1 (disjoint files; Task 5 shares PR 6a-3a as its sibling task).

**Interfaces:**
- Consumes: `Cue`, `Span`, `SpanStyle`, `Colour`, `ParseError`, `strip_bom`, `sort_cues`, `push_text`, `push_break`, `lines`, `trim_breaks`.
- Produces: `pub fn parse(input: &str) -> Result<Vec<Cue>, ParseError>` (uses the `{1}{1}fps` line, else `Err(MissingFrameRate)`); `pub fn parse_with_frame_rate(input: &str, frame_rate: f64) -> Result<Vec<Cue>, ParseError>` (uses the line when present, else the provided rate).
- Behaviour:
  - Lines come from `cue::lines` (LF, CRLF, lone CR); strip BOM. Recognise only a first non-empty `{1}{1}<f64>` line as the fps marker; its value must be finite and > 0, else `Err(ParseError::InvalidFrameRate)`. A caller rate must also be finite and > 0, else `Err(ParseError::InvalidFrameRate)`; an fps line overrides the caller rate.
  - Cue lines are `{start}{end}text` with `i64` frame numbers; an empty `end` (`{start}{}text`) is allowed and its end is resolved after sorting to the next cue's start (if there is no next cue or the next start is not later, that cue cannot be timed and is skipped). **Field syntax and error classes (defined):** a frame field is `<int>` when its syntax is an optional `-` followed by one or more ASCII digits (no `+`, whitespace or other characters). A non-blank line starting with `{` whose brace fields have that syntax as `{<int>}{<int or empty>}` (start is `<int>`, end is `<int>` or empty) but has a bad range, an integer overflow (a field with that syntax that does not fit `i64`, for example `{99999999999999999999}{1}x`), or an unresolved open end is a timing error (`InvalidTiming { line }`); any other non-blank line (missing brace, non-numeric frames such as `{abc}{10}x`, or garbage) is malformed (`Malformed { line }`).
  - Parse all cue entries first, sort by start, resolve `{n}{}` ends from the next entry's start, then convert frames to `MediaTime` with `round(frame as f64 * 1_000_000_000.0 / fps)` (checked into `i64`); reject non-finite/overflowing conversions and `end <= start` (skip the cue, remember its line as `InvalidTiming { line }`). Frame conversion uses `const I64_LIMIT: f64 = 9_223_372_036_854_775_808.0; // 2^63, exact in f64`, checks `value < I64_LIMIT && value >= -I64_LIMIT`, then casts with one justified `#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]` on the conversion helper (no `cast_sign_loss`; no over-precise literal).
  - Text: `|` → `LineBreak`; a leading `/` at the start of each line makes that line italic (removed); lowercase `{y:i}`/`{y:b}`/`{y:u}` and `{c:$BBGGRR}` apply to the rest of the current line only (reset at the next `|`); uppercase `{Y:i}`/`{Y:b}`/`{Y:u}` and `{C:$BBGGRR}` apply to the rest of the cue (reset at the next cue); colour is `BB` blue, `GG` green, `RR` red hex pairs; any other `{X:...}` block is dropped; unknown text is kept; `push_text`/`push_break` build spans and `trim_breaks` removes edge breaks when finalising the cue.
  - Lenient skip: malformed or reversed cue lines are skipped, remembering the first bad line and whether it was a timing error as defined above. If at least one cue survives, return it sorted with overlaps kept. If none survives: `Err(ParseError::InvalidTiming { line })` if any line was a timing error, else `Err(ParseError::Malformed { line: first_bad })` for non-empty garbage content; `parse` without an fps line is `Err(ParseError::MissingFrameRate)` as stated above unless a valid fps line exists.

- [ ] **Step 1: Write failing tests**
  - `fps_line_sets_the_frame_rate_and_is_not_a_cue`: `{1}{1}25.000` first line + one cue starting at frame 25 → `1 s`; fps line not returned.
  - `explicit_frame_rate_is_used_when_no_fps_line_exists`: `parse_with_frame_rate("...", 25.0)` and `29.97`; an fps line overrides the argument.
  - `frames_convert_to_media_time_rounded_to_the_nearest_nanosecond`: frame 24 at 23.976 fps → `MediaTime::from_nanos(1_001_001_001)`, frame 1 at 25 fps → `40_000_000`, frame 0 → `0`; overflow frame count → `Err(ParseError::InvalidTiming { line })`.
  - `pipe_is_a_line_break_and_microdvd_codes_map_styles`: `Hello|world` → text, `LineBreak`, text; `{y:i}`/`{Y:b}`/`{y:u}` set italic/bold/underline on following spans; `{c:$0000FF}` sets red `(255,0,0)`; a leading `/` makes its line italic; `{f:..}`/`{s:..}`/`{P:..}` are dropped and never shown.
  - `lowercase_codes_apply_to_current_line_and_uppercase_to_the_cue`: `{y:i}One|Two` → line 1 italic, line 2 plain; `{c:$0000FF}One|Two` → line 1 red, line 2 plain; `{Y:i}One|Two` → both lines italic; `{C:$0000FF}One|Two` → both lines red; a second cue starts plain (cue-scope reset).
  - `empty_end_frame_ends_at_the_next_cue_start`: `{10}{}Hello\n{25}{30}Next` gives `10..25` and `25..30`; an open-ended last cue is skipped if no later cue exists.
  - `missing_fps_line_and_rate_is_refused`: `parse` of a file with only cues → `Err(ParseError::MissingFrameRate)`.
  - `zero_nan_infinite_and_negative_rates_are_refused`: `parse_with_frame_rate` with `0.0`, `NaN`, `f64::INFINITY`, `-25.0` → `Err(ParseError::InvalidFrameRate)`; fps lines `{1}{1}0`, `{1}{1}nan`, `{1}{1}inf` → `Err(ParseError::InvalidFrameRate)`.
  - `malformed_and_timing_error_lines_are_classified_separately`: a good cue plus a timing-error cue (`{10}{5}x` reversed, an overflow frame count such as `{99999999999999999999}{1}x`, or an unresolved `{10}{}x` with no later cue) returns the good one; only timing-error lines → `Err(ParseError::InvalidTiming { line })` naming the first bad line; a file of non-blank garbage (`hello`, `{abc}{10}x`) with no valid cue → `Err(ParseError::Malformed { line: 1 })`; one test case per error class.
  - `leading_and_trailing_line_breaks_are_trimmed`: `|Hello|` → plain `Hello`; `a||b` keeps two consecutive interior `LineBreak`s.
  - `cr_only_files_parse_like_lf`: a CR-only file parses like the LF one.
  - `cues_are_sorted_and_overlaps_are_kept`.
  - `fixture_sample_sub_parses_expected_cues`.
- [ ] **Step 2: Run tests to verify they fail**
  Run: `cargo test -p koma-subs microdvd::` — Expected: compile error, functions missing.
- [ ] **Step 3: Implement** line scanning with `cue::lines`, fps detection/validation, entry sorting and open-end resolution, style code parsing with line/cue scope resets, the timing/malformed classification and the lenient skip rule, `I64_LIMIT` range check and `trim_breaks`; finish with `sort_cues`.
- [ ] **Step 4: Run tests to verify they pass**
  Run: `cargo test -p koma-subs microdvd::` — Expected: all pass.
- [ ] **Step 5: Commit**
  ```bash
  git add crates/koma-subs/src/microdvd.rs crates/koma-subs/tests/fixtures/formats/sample.sub
  git commit -m "feat(subs): parse MicroDVD subtitles" -m "- convert frames with the fps line or a caller rate
  - parse line breaks and MicroDVD styling codes
  - add synthetic MicroDVD fixture"
  ```

### Task 7: Sidecar matching (PR 6a-2b)

**Files:**
- Modify: `crates/koma-subs/src/sidecar.rs`

**Parallel:** With Tasks 2, 4, 5, 6, 8, 9 after PR 6a-1 (disjoint files).

**Interfaces:**
- Produces:
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)] pub enum SubtitleFormat { Srt, Ass, Ssa, WebVtt, Ttml, MicroDvd }` (`.ttml` and `.dfxp` both map to `Ttml`).
  - `#[derive(Clone, Debug, PartialEq, Eq)] pub struct SidecarTrack { pub name: String, pub language: Option<String>, pub forced: bool, pub hearing_impaired: bool, pub format: SubtitleFormat }`.
  - `pub fn match_sidecars(film_name: &str, folder_names: &[&str], subs_folder: Option<(&str, &[&str])>, is_microdvd: &dyn Fn(&str) -> bool) -> Vec<SidecarTrack>`.
  - Helpers in the module: a const language table of **every ISO 639-1 language** with its ISO 639-2/B code, ISO 639-2/T code and English name(s); record in a comment next to the table its source (ISO 639-2 registration authority list) and the check date `2026-12-20`; `SubtitleFormat::from_extension`; a `VIDEO_EXTENSIONS` const table used to exclude another video's stem from the fallback (`mkv`, `mp4`, `m4v`, `mov`, `avi`, `webm`, `ts`, `m2ts`, `mpg`, `mpeg`, `wmv`, `flv`, `ogv`, `3gp`, matched case-insensitively); `is_language_code`/`language_from_token`.
  - **Language output (M14):** the BCP 47 primary subtag — the ISO 639-1 code where one exists, else the ISO 639-2/T code; map ISO 639-2/B to /T before lookup (`eng` → `en`, `fre` → `fr`, `ger` → `de`, `English` → `en`). In the film folder, a lone `hi` after the stem is the Hindi language (`Some("hi")`, not HI); `hi` following a language token is the hearing-impaired flag (`Movie.en.hi.srt` → `en`, HI true).
  - `is_microdvd` is called with the relative name (`Subs/...` or film-folder name) only for `.sub` candidates; its caller reads the first cue line and returns whether it matches `{n}{n}`. A `.sub` that is not MicroDVD is omitted.
  - `subs_folder` is used only when its first element equals `"Subs"` ignoring ASCII case; the output name is `"<actual folder>/<entry>"` for `Subs` matches and `"<entry>"` for film-folder matches. Extensions are matched case-insensitively. Sort key: `(language.is_none(), language.unwrap_or_default(), forced, hearing_impaired, name)` (None languages last; false flags before true; names byte-wise ascending). Deduplicate equal output names.
  - Recognised patterns from spec §6.3:
    - Film folder: `<video>.<lang>[.forced][.sdh][.hi].<ext>` (flags in any order, each at most once), flag-only `<video>[.forced][.sdh][.hi].<ext>` offered with `language: None` and the present flags set (a lone `.hi` with no language still means Hindi, per `hi_is_hindi_when_alone...`; with `.forced` or `.sdh` present, `.hi` is the hearing-impaired flag, e.g. `Movie.forced.hi.srt` → language `None`, forced true, HI true), `<video>.<ext>` fallback, and a same-stem file with an unknown suffix (`Movie.release.srt`) offered with `language: None` and flags false. The fallback must not claim a stem that belongs to another video file in the folder (e.g. `Movie.Part2.srt` is not offered for `Movie.mkv` when `Movie.Part2.mkv` exists). `<video>` is the film file name without its extension (dotted film names such as `The.Film.2024` work unchanged).
    - `Subs/`: `<Language>.<lang>.<ext>`, `<Language>.<ext>`, `Forced.<lang>.<ext>`, `SDH.<lang>.HI.<ext>`, `<lang>.<ext>`.
    - Extensions: `.srt`, `.ass`, `.ssa`, `.vtt`, `.ttml`, `.dfxp`, `.sub`; VobSub `.idx` is not a subtitle extension.
  - `language` is `Option<String>` mapped to the BCP 47 primary subtag as above.

- [x] **Step 1: Write failing tests** (inline arrays; include a small test map for `is_microdvd`)
  - `matches_video_language_flags_and_extensions`: `Movie.mkv` + names `Movie.srt`, `Movie.en.srt`, `Movie.fr.forced.srt`, `Movie.de.sdh.srt`, `Movie.es.hi.srt`, `Movie.en.vtt`, `Movie.ttml`, `Movie.dfxp`, `Movie.ass`, `Movie.ssa`; assert `language` (`Some("en")`, `Some("fr")`, `Some("de")`, `Some("es")`, `None` for `Movie.srt`), flags, formats and names.
  - `matches_subs_folder_patterns_case_insensitively`: `Subs` names `English.en.srt`, `English.srt`, `Forced.fr.srt`, `SDH.de.HI.srt`, `ja.srt`; actual folder `"SUBS"` and `"subs"` accepted; folder `"Extras"` ignored; output names keep the actual folder spelling.
  - `language_table_maps_names_and_codes_to_bcp47_primary_subtags`: film `Movie.mkv` with `Movie.eng.srt` → `"en"`, `Movie.fre.srt` → `"fr"`, `Movie.ger.srt` → `"de"`, `Movie.chi.srt` → `"zh"`, `Movie.zho.srt` → `"zh"`; `Subs` with `French.fr.srt` → `"fr"`, `Japanese.ja.srt` → `"ja"`, `English.srt` → `"en"`; unknown `Movie.the.srt` falls back with `language: None`.
  - `language_table_codes_are_unique_and_well_formed`: every language row's 639-1 code (where present) is 2 lowercase ASCII letters and unique across rows, its 639-2/B code and 639-2/T code are each 3 lowercase ASCII letters and unique within their column; `English` maps to `en`, `eng`→`en`, `fre`→`fr`, `ger`→`de`, `chi`→`zh`, `zho`→`zh`.
  - `hi_is_hindi_when_alone_and_hearing_impaired_after_a_language`: `Movie.hi.srt` → `language: Some("hi")`, `hearing_impaired: false`; `Movie.en.hi.srt` → `language: Some("en")`, `hearing_impaired: true`; `Subs/Hindi.hi.srt` → `"hi"`; `Subs/SDH.en.HI.srt` → HI true.
  - `flag_only_sidecar_names_keep_their_flags`: `Movie.forced.srt` → language `None`, forced true, HI false; `Movie.sdh.srt` → language `None`, forced false, HI true; `Movie.forced.sdh.srt` → language `None`, both flags true; `Movie.forced.hi.srt` → language `None`, forced true, HI true; `Movie.hi.srt` stays Hindi (covered above).
  - `dotted_film_names_match_their_sidecars`: `The.Film.2024.mkv` with `The.Film.2024.en.forced.srt` → en, forced; a dotted fallback `The.Film.2024.release.srt` → language None.
  - `microdvd_sub_is_included_only_when_the_first_line_matches`: `.sub` with predicate true → `MicroDvd`; predicate false → omitted; `.idx` ignored; predicate receives the relative name.
  - `unmatched_same_stem_subtitle_is_offered_without_language`: `Movie.release.srt` and `Movie.extra.dfxp` → offered with `language: None`, flags false; `Movie2.srt` and `Other.srt` ignored; non-subtitle files ignored.
  - `fallback_does_not_claim_another_video_stem`: `Movie.mkv`, `Movie.Part2.mkv`, `Movie.Part2.srt`, `Movie.extra.srt` → only `Movie.extra.srt` fallback, never `Movie.Part2.srt`.
  - `duplicate_names_are_listed_once`: repeated folder entries and the same name in the Subs list produce one track per name.
  - `results_sort_by_language_forced_sdh_name`: mixed list in scrambled order produces the documented order, including `en` before `fr`, non-forced before forced, non-SDH before SDH, `None` last, names ascending.
  - `a_folder_without_subs_still_matches_film_folder_files`.
- [x] **Step 2: Run tests to verify they fail**
  Run: `cargo test -p koma-subs sidecar::` — Expected: compile error, types/functions missing.
- [x] **Step 3: Implement** pure string matching over film stem, folder names, `Subs` list and the language table; no IO; use checked splits of extension and suffix tokens; accept flag-only names (`forced`/`sdh`, with `hi` as Hindi when alone and as the HI flag when another flag is present); apply the predicate only for `.sub`; deduplicate equal names; sort with the documented key.
- [x] **Step 4: Run tests to verify they pass**
  Run: `cargo test -p koma-subs sidecar::` — Expected: all pass.
- [x] **Step 5: Commit**
  ```bash
  git add crates/koma-subs/src/sidecar.rs
  git commit -m "feat(subs): match sidecar subtitle files" -m "- cover film-folder and Subs patterns with flags
  - normalise languages to BCP 47 primary subtags
  - sort results stably and gate MicroDVD .sub files"
  ```

### Task 8: `LocalSource::list` (PR 6a-2b; can start immediately)

**Files:**
- Modify: `crates/koma-sources/src/local.rs`
- Modify: `crates/koma-sources/src/lib.rs` (re-export `Entry`, `EntryKind`)
- Modify: `crates/koma-sources/README.md` (public API and invariants for `list`)

**Parallel:** Can run from the start, in parallel with Task 1 and every other task; only `koma-sources` files.

**Interfaces:**
- Consumes: existing `LocalSource`, `join`, `check_windows_component`, `below_a_file_is_missing`, `SourceError::{from, InvalidPath, NotFound}`.
- Produces:
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum EntryKind { File, Folder }`
  - `#[derive(Clone, Debug, PartialEq, Eq)] pub struct Entry { pub name: String, pub kind: EntryKind }`
  - `impl LocalSource { pub fn list(&self, dir: Option<&VPath>) -> Result<Vec<Entry>, SourceError> }` — `None` lists the source root; `Some(dir)` lists that directory below the root (the spec §6.3 form; a `VPath` cannot name the root). Use the same safe join and Windows component checks as `open`; on Windows an unsafe name is `InvalidPath`. Missing or non-directory (including a path below a file via `below_a_file_is_missing`) is `NotFound`.
  - Private `list_checked(&self, dir: Option<&VPath>, windows: bool)` mirrors `open_checked`. Implementation notes (review 1):
    - `let joined = match dir { Some(dir) => join(&self.root, dir, windows)?, None => self.root.clone() };`
    - `metadata(&joined).map_err(below_a_file_is_missing)?`, check `is_dir()`, else `NotFound` (mirrors `open_regular`).
    - Build entries with combinators only, with no per-entry `?`: `read_dir(joined).and_then(|entries| entries.map(|entry| entry.and_then(|entry| { let name = entry.file_name(); let kind = entry.file_type(); entry_from(name, kind) })).collect::<io::Result<Vec<_>>>())`, where `fn entry_from(name: OsString, kind: io::Result<FileType>) -> io::Result<Option<Entry>>` skips non-UTF-8 names (`into_string().ok()`), maps `is_dir()` → `Folder` else `File`, and does no sorting; `list_checked` sorts the collected vector by `Entry.name` byte-wise (`sort_by`) after collection. The `entry_from` branches are covered by pure tests with a synthetic error and a non-UTF-8 `OsString` (Unix `OsStringExt::from_vec`, Windows `OsStringExt::from_wide` with an unpaired surrogate).
    - Symlinks are not followed: `DirEntry::file_type()` reports the symlink itself, so a symlinked directory is listed as `File`. **Recorded choice for 6d:** the 6d caller must attempt `list(Some(&vpath("Subs")))` on any entry named `Subs` regardless of `EntryKind`, so a symlinked `Subs` folder is still discovered. Document this in the rustdoc and README. Errors map through `SourceError::from` and carry no paths.
  - Same OS-call hang limitation as `open` (document in rustdoc and README).

- [x] **Step 1: Write failing tests** (in `local.rs` tests, using existing `source_with` pattern/temp dirs; no Windows reserved-name IO test)
  - `lists_the_source_root_and_a_subdirectory_sorted`: create `b.srt`, `a.mkv`, `Subs` folder and `Subs/fr.srt`, `Subs/English.srt`; `list(None)` returns `[Subs Folder, a.mkv File, b.srt File]` (byte-wise order); `list(Some(&vpath("Subs")))` returns `[English.srt File, fr.srt File]` without root files.
  - `non_utf8_names_are_skipped`: `entry_from` with an invalid `OsString` and an `Err` file-type returns `Ok(None)` (does no IO); `entry_from` with a valid name and an `Err` file-type returns `Err`; a real file/folder gives `File`/`Folder`. Add a pure `#[cfg(unix)]` `entry_from` test with a non-UTF-8 `OsString` and a `#[cfg(windows)]` test with an unpaired surrogate `OsString` so every OS covers the skip branch. Add a real-file test only under `#[cfg(target_os = "linux")]` creating a non-UTF-8 file name and asserting it is omitted (macOS APFS refuses non-UTF-8 names, so a `cfg(unix)` real-file test breaks the macOS CI runner).
  - `listing_missing_directory_or_file_is_not_found`: missing `Some(&vpath("none"))` and a path to a file → `Err(SourceError::NotFound)`; a file path below a file component also maps to `NotFound`.
  - `listing_checks_windows_component_names_before_io`: `list_checked(Some(&vpath("CON")), true)` → `Err(SourceError::InvalidPath)` with no fixture and no IO; do not call `list_checked(..., false)` on a reserved name.
  - `list_errors_carry_no_paths`: error `to_string()` contains neither the temp root nor the test path.
- [x] **Step 2: Run tests to verify they fail**
  Run: `cargo test -p koma-sources local::tests::lists_the_source_root_and_a_subdirectory_sorted` — Expected: compile error, `list`/`Entry` missing.
- [x] **Step 3: Implement** `Entry`, `EntryKind`, `entry_from`, `list` and `list_checked`; update `lib.rs` re-export and `crates/koma-sources/README.md` (API, `None` root, symlink rule and the 6d caller's `list(Some("Subs"))` fallback for a symlinked `Subs`, errors without paths, OS-call hang limit).
- [x] **Step 4: Run tests to verify they pass**
  Run: `cargo test -p koma-sources` — Expected: existing and new tests pass.
- [x] **Step 5: Commit**
  ```bash
  git add crates/koma-sources/src/local.rs crates/koma-sources/src/lib.rs crates/koma-sources/README.md
  git commit -m "feat(sources): list local directory entries" -m "- list the root or a subdirectory with sorted names
  - reuse safe joining and Windows name checks
  - keep errors free of paths"
  ```

### Task 9: `TextStyle`, style constants, tokens and ASS writer (PR 6a-3b)

**Files:**
- Create: `crates/koma-core/src/subtitle.rs`
- Modify: `crates/koma-core/src/lib.rs` (add `pub mod subtitle;` and re-export `TextStyle`, `SubtitleSize`, `SubtitleColour`, `SubtitleBackground`), `crates/koma-core/README.md`
- Modify: `crates/koma-subs/src/style.rs`
- Modify: `crates/koma-subs/src/ass_writer.rs`
- Modify: `docs/design/theme-tokens.md`, `docs/design/ui-spec.md`, `docs/design/mockup/app.css`, `docs/design/mockup/app.js`
- Modify: `docs/verify-register.md` (add the V-95 and V-97 rows with their markers in `ass_writer.rs`/`style.rs`)

**Parallel:** With Tasks 2, 4–8 after PR 6a-1 (only `koma-core`, `style.rs`, `ass_writer.rs`, design docs and the V-95/V-97 rows of `verify-register.md`; the V-96 row in 6a-2a is a rebase conflict only). 6b-1b (Task 4 alone) waits for this PR (6a-3b) to merge, not for all of 6a; 6b-1a (Tasks 1–3) does not wait for it.

**Interfaces:**
- `koma-core::subtitle`:
  - `pub enum SubtitleSize { Small, Medium, Large }`, `pub enum SubtitleColour { White, Yellow }`, `pub enum SubtitleBackground { Outline, Box }` (all `Clone, Copy, Debug, PartialEq, Eq, Hash`).
  - `pub struct TextStyle { pub size: SubtitleSize, pub colour: SubtitleColour, pub background: SubtitleBackground }` (`Clone, Copy, Debug, PartialEq, Eq, Hash`), `Default` = `Medium`, `White`, `Outline`.
- `koma-subs::style`: all style literals here, with public documented constants (one naming set, owned by 6a; 6b-1b Task 4 adds the face-metric conversion to this file using these constants, and adds no second set; `size_for_height`/`outline_for_height` are not added):
  - `PLAY_RES_X: u32 = 1920`, `PLAY_RES_Y: u32 = 1080`, `REFERENCE_HEIGHT: u32 = 1080` (spec §6.5 and §12 call 7: 1080-line reference video rectangle; not a mock-up viewport fact), `FONT_NAME: &str = "Instrument Sans"`, `SIZE_SMALL: u32 = 24`, `SIZE_MEDIUM: u32 = 32`, `SIZE_LARGE: u32 = 42`, `OUTLINE_WIDTH: u32 = 5`, `MARGIN_HORIZONTAL: u32 = 48` (theme token `page-inset` 48), `MARGIN_VERTICAL: u32 = 80` (mock-up `.player.idle .cue{bottom:80px}`), `WHITE: (u8, u8, u8) = (255, 255, 255)`, `YELLOW: (u8, u8, u8) = (255, 226, 122)` (mock-up `#FFE27A`), `OUTLINE_COLOUR: (u8, u8, u8) = (0, 0, 0)`, `OUTLINE_ALPHA: u8 = 0x26` (ASS transparency byte for 85 %), `BOX_COLOUR: (u8, u8, u8) = (12, 6, 9)`, `BOX_ALPHA: u8 = 0x40` (ASS transparency byte for 75 %). Record the source next to each constant. Put a `[Verify] V-97` marker in a doc comment near these constants (the V-97 row is added in this PR; Task 11 repeats the marker in README and extends `Where`).
  - Provide `pub(crate) fn size_points(TextStyle) -> u32` (returns the em constants 24/32/42 in 6a; 6b-1b Task 4 changes only the body to the face-metric Fontsize conversion using the bundled face's OS/2 win ascent+descent metric: 986+350 on a 1000 upem face gives 1.336, so 24/32/42 logical px become 32/43/56 by integer arithmetic `(em * (WIN_ASCENT + WIN_DESCENT) + UNITS_PER_EM / 2) / UNITS_PER_EM` with `u32` constants (no `u32`↔`f32` casts), derived by a 6b test that parses the OS/2 table; 6b updates only `size_points_maps_small_medium_large`), `pub(crate) fn colour_rgb(TextStyle) -> (u8, u8, u8)`, and `pub(crate) fn background_style(TextStyle) -> (u8 /* ASS BorderStyle */, (u8, u8, u8), u8 /* ASS alpha */)`.
- Design tokens (6a-owned, added before use; use the document's spelling `@ 85%` / `@ 75%` with no space before `%`):
  - `docs/design/theme-tokens.md` §1 Palette gains these exact rows (columns: Token | Value | Mock-up CSS | Use):
    - `| \`subtitle-white\` | #FFFFFF | \`--subtitle-white\` | player subtitle text, White (spec §6.5) |`
    - `| \`subtitle-yellow\` | #FFE27A | \`--subtitle-yellow\` | player subtitle text, Yellow (spec §6.5) |`
    - `| \`subtitle-outline\` | #000000 @ 85% | \`--subtitle-outline\` | player subtitle 5 px outside stroke (spec §6.5) |`
    - `| \`subtitle-box\` | #0C0609 @ 75% | \`--subtitle-box\` | player subtitle background box; padding from the outline width (spec §6.5) |`
  - Amend the `type-subtitle` row notes to: `player subtitles (Small/Medium/Large), 24 / 32 / 42 em at a 1080-line reference video rectangle, white or yellow, 5 px outside stroke or \`subtitle-box\` box`.
  - `docs/design/ui-spec.md` §2.9 Subtitles bullet: "**Subtitles:** bottom centre, `type-subtitle` at the 1080-line reference scaled with the video rectangle height, white (`subtitle-white`) or yellow (`subtitle-yellow`) with a 5 px (`subtitle-outline`) outside stroke, or a `subtitle-box` box (Settings; padding from the outline width). They are drawn by Koma's renderer with the video; the Settings preview draws the same style with Slint text."
  - Mock-up: `:root` gains `--subtitle-white:#FFFFFF; --subtitle-yellow:#FFE27A; --subtitle-outline:rgba(0,0,0,.85); --subtitle-box:rgba(12,6,9,.75);`; `.cue span` uses `color:var(--subtitle-white);-webkit-text-stroke:5px var(--subtitle-outline)` (no literals); `app.js` `subStyle` uses `var(--subtitle-yellow)`/`var(--subtitle-white)`, `var(--subtitle-box)` for the box background, `5px` padding when the box is on (`padding = prefs.subBox ? '5px' : '0'`) and `5px var(--subtitle-outline)` for the stroke.
- `ass_writer`: `pub fn write(cues: &[Cue], style: TextStyle) -> String` produces:
  - `[Script Info]` with `ScriptType: v4.00+`, `PlayResX: 1920`, `PlayResY: 1080`, `WrapStyle: 0`, `ScaledBorderAndShadow: yes`, `YCbCr Matrix: None` (verified locally against FFmpeg 9.1 `libavcodec/ass.c:44`, which writes the same line; Koma-written scripts must not be colour-adjusted by the video matrix). Test asserts the exact line.
  - `[V4+ Styles]` standard 23-column `Format:` and one `Style: Default,...` with `Fontname=Instrument Sans`, `Fontsize=style::size_points`, `PrimaryColour` from `TextStyle.colour` (`&H00FFFFFF` for white, `&H007AE2FF` for yellow), `SecondaryColour` same as primary, `OutlineColour` = `OUTLINE_COLOUR` with `OUTLINE_ALPHA` (`&H26000000`) for Outline or `BOX_COLOUR` with `BOX_ALPHA` (`&H4009060C`) for Box, `BackColour` = black opaque (`&H00000000`), `Bold=0, Italic=0, Underline=0, StrikeOut=0`, `ScaleX=100, ScaleY=100, Spacing=0, Angle=0`, `BorderStyle=1` for Outline and `3` for Box, `Outline=5` (also box padding for Box), `Shadow=0`, `Alignment=2`, margins `MarginL=48, MarginR=48, MarginV=80`, `Encoding=1`. ASS colours are `&HAABBGGRR`; the alpha byte is the constants above (no float casts).
  - `[Events]` `Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text` and one `Dialogue: 0,H:MM:SS.cc,H:MM:SS.cc,Default,,0,0,0,,<text>` per cue, in input order. Time conversion rounds nanoseconds to centiseconds (half away from zero) using integer arithmetic, clamps negative times to zero, formats hours without wrapping, and if the rounded `end <= start` sets `end = start + 1` centisecond (never a zero-length event).
  - Text escaping (**[Verify] V-95**, narrowed to whether U+2060 renders invisibly with the bundled Instrument Sans and placement tags land as computed; basis checked 2026-12-20: libass 0.17.5 `ass_get_next_char` in `ass_parse.c` handles only `\N`, `\n`, `\h`, `\{`, `\}` and renders tab as a space; `ass_render.c` starts an override block only at a literal `{` with a later `}`; FFmpeg 9.1 `libavcodec/ass.c` `ff_ass_bprint_text_event` escapes `\` as `\` followed by U+2060 WORD JOINER): first map every tab (`\t`) to a single ASCII space (so a leading tab becomes a leading space and then `\h`); then escape `\` → `\` followed by U+2060 (not `\\`), `{` → `\{`, `}` → `\}`, map each leading ASCII space at the start of a line (start of cue text or right after a `LineBreak`/newline) → `\h`, map `LineBreak` and raw `\n`/`\r\n`/`\r` → `\N`, drop all other C0 control characters (`U+0000..U+001F`), and leave literal text otherwise unchanged. Overrides open or close when `SpanStyle` changes (`\i1/\i0`, `\b1/\b0`, `\u1/\u0`, `\c&HBBGGRR&`); when colour returns to `None`, write `\c&H<style primary BBGGRR>&` (explicitly restoring the style colour with `\c`, not `\r`) and close italic/bold/underline with their `0` tags.
  - Placement: `placement: None` writes no placement tags. `Placement { line, anchor, position, align }` writes `{\an<num>}` where row = Bottom→1, Center→4, Top→7 and col = Start→1, Center→2, End→3; `\an` is emitted whenever `placement` is `Some`. If `line` is `Some`, always emit `\pos(x,y)` with `y = line% * PLAY_RES_Y / 100` (integer math from `Percent::hundredths`, e.g. 80 % → 864) and `x = position% * PLAY_RES_X / 100` if `position` is `Some`, else the default by `align`: Center → `PLAY_RES_X / 2` (960), Start → `MARGIN_HORIZONTAL` (48), End → `PLAY_RES_X - MARGIN_HORIZONTAL` (1872). If `line` is `None` and `position` is `Some`, emit `\pos(x, PLAY_RES_Y - MARGIN_VERTICAL)` (1000, the bottom style margin). If both are `None`, emit only `\an`.
  - Mark the escaping and placement assumptions with a `[Verify] V-95` marker in the module doc comment and add the V-95 and V-97 rows to `docs/verify-register.md` in this PR (create the `Subtitles` group after Slint UI if it is absent; otherwise append to it). 6b Task 5 (PR 6b-2a) adds the libass round-trip render test at 1920×1080 with the exact assertions: a cue `a`,`\`,`b` (escaped payload `a`,`\`,U+2060,`b`) renders with the same union Character-image width (±1 px, no extra glyph) as a hand-written Dialogue `a`,`\`,`b` without U+2060, proving U+2060 is invisible; placement lands as computed (`Placement { line: Some(25 %), anchor: Top, position: None, align: Center }` → Character-image top edge within ±2 px of y = 270 and horizontal centre within ±2 px of x = 960; `Bottom`/`Start` `\an1\pos(384,864)` → bottom edge within ±2 px of 864 and left edge within ±2 px of 384). It also adds the cue → writer → libass event count/time proptest required by spec §7 (declaring the full `ASS_Event` layout including `render_priv`, 80 bytes, with a layout test) and the capital-H face-metric measurement against `OS/2.sCapHeight × em_px` at 1920×1080 with a stated ±1 px tolerance on the Character image only (`ass_writer` always emits `Outline=5`, so the test must not depend on `Outline=0`). 6b Task 5 closes V-95 in the register in PR 6b-2a after that test passes; 6b Task 7 only verifies the closure.

- [x] **Step 1: Write failing tests**
  - `koma-core/src/subtitle.rs`: `text_style_default_is_medium_white_outline`; `subtitle_settings_are_copy_comparable_and_hashable` (hash set of two equal values).
  - `style.rs`: `style_constants_match_theme_tokens` reads `docs/design/theme-tokens.md` and `docs/design/mockup/app.css` via `include_str!` and asserts: the four palette rows contain `#FFFFFF`, `#FFE27A`, `#000000 @ 85%` and `#0C0609 @ 75%` respectively (spelling with no space before `%`); `type-subtitle` contains `24 / 32 / 42`, `5 px outside stroke`, `1080-line`; `page-inset` contains `48`; `app.css` contains `.player.idle .cue{bottom:80px}`, `--subtitle-white:#FFFFFF`, `--subtitle-yellow:#FFE27A`, `--subtitle-outline:rgba(0,0,0,.85)`, `--subtitle-box:rgba(12,6,9,.75)` and no `color:#fff` in `.cue span`; `OUTLINE_WIDTH == 5`, sizes 24/32/42, `REFERENCE_HEIGHT == 1080`, margins 48/80; `OUTLINE_ALPHA == alpha_from_percent(85)` and `BOX_ALPHA == alpha_from_percent(75)` where the test helper uses integer `((100 - pct) * 255 + 50) / 100`; `size_points_maps_small_medium_large` (24/32/42; the only test holding Fontsize numbers, updated by 6b-1b Task 4). Every `ass_writer` font-size assertion below uses `style::size_points(style)`/the style constants, never a numeric literal, so 6b can change the metric conversion without editing `ass_writer.rs` tests.
  - `ass_writer.rs`:
    - `writes_script_info_default_style_and_event_format`: one cue → all sections and `Format:` lines present; `PlayResX/Y` exact; `YCbCr Matrix: None` present; `Style: Default` has `Instrument Sans`, a font size equal to `style::size_points(TextStyle::default()).to_string()` (never a numeric literal), `BorderStyle=1`, `Outline=5`, margins 48/48/80 and the exact colour fields.
    - `style_reflects_size_colour_and_background`: iterate all 12 `TextStyle` combinations and assert the font size equals `style::size_points(style)` (never a literal), primary colour (`&H00FFFFFF`/`&H007AE2FF`), secondary colour, border style (1/3), outline/box colour and alpha (`&H26000000`/`&H4009060C`), back colour.
    - `escapes_braces_backslashes_control_chars_and_leading_spaces`: text `"  a{b}\\c\nd\t\x01e"` → dialogue payload contains the exact Rust literal `"\\h\\ha\\{b\\}\\\u{2060}c\\Nd e"` (i.e. `\h\h` + `a` + `\{b\}` + `\` + U+2060 + `c` + `\N` + `d e`: the tab became a space, U+0001 dropped), and no raw `{`/`}`/unpaired newline; `"\tx"` → `"\\hx"` (tabs map to a space first, then leading spaces become `\h`); `"a\n  b"` → `"a\\N\\h\\hb"`.
    - `span_changes_emit_override_tags_and_reset`: italic/bold/underline/colour spans produce `\i1`, `\b1`, `\u1`, `\c&H...&` and closing `0`/restore tags in order, with colour returning to `None` writing `\c&H7AE2FF&` for Yellow (or the style primary BBGGRR).
    - `placement_writes_alignment_and_position_tags`: `Placement { line: Some(80 %), anchor: Bottom, position: Some(20 %), align: Start }` → `{\an1\pos(384,864)}`; `Placement { line: Some(25 %), anchor: Top, position: None, align: Center }` → `{\an8\pos(960,270)}`; `Placement { line: None, anchor: Bottom, position: Some(20 %), align: Start }` → `{\an1\pos(384,1000)}`; `Placement { line: None, anchor: Bottom, position: None, align: Center }` → `{\an2}`; `placement: None` → no placement tag; anchors Center/Top and align End defaults.
    - `times_round_to_centiseconds`: `1_234_567_890 ns` → `0:00:01.23`; `1_235_000_000` → `0:00:01.24`; a 1 ms cue `start = 0, end = 1_000_000` → `0:00:00.00` to `0:00:00.01` (clamped); negative start/end clamped to `0:00:00.00` and at least one centisecond long; hour > 9 formats without wrap.
    - `empty_cues_write_a_valid_empty_events_section`.
    - `generated_cue_times_round_trip_to_centiseconds` (proptest, 64 cases: generate non-negative ns for a list of cues, write, assert one `Dialogue:` line per cue, parse the two dialogue time fields back, compare with the rounded expected values including the one-centisecond minimum length).
- [x] **Step 2: Run tests to verify they fail**
  Run: `cargo test -p koma-core subtitle::` and `cargo test -p koma-subs -- ass_writer:: style::` — Expected: compile errors, new module/items missing.
- [x] **Step 3: Implement** the `koma-core` types, theme-token docs/mock-up updates, `style.rs` constants/helpers and `ass_writer::write`; keep every literal style value in `style.rs`; use only `std::fmt::Write` into a pre-sized `String`; update `crates/koma-core/README.md` with the `subtitle` module. Add the V-95 and V-97 rows to `docs/verify-register.md` (same format as Task 2's V-96 row; create the `Subtitles` group after Slint UI if it is absent, otherwise append to it): V-95 "`ass_writer` escaping (`\{`, `\}`, `\` followed by U+2060, `\h`), placement tags and the Default style render in libass 0.17.5 as the tests assume; U+2060 renders invisibly with the bundled Instrument Sans (no tofu) and placement tags land as computed; basis checked 2026-12-20 against libass 0.17.5 `ass_parse.c`/`ass_render.c` and FFmpeg 9.1 `libavcodec/ass.c`" — where `crates/koma-subs/src/ass_writer.rs` — resolved by 6b Task 5's libass round-trip render test (width equality proving U+2060 invisible and `\an`/`\pos` placement position assertions) and the spec §7 cue → writer → libass event count/time proptest, closed in the register by 6b Task 5 (PR 6b-2a) — Claude — Open; V-97 "The subtitle style tokens (`subtitle-white` #FFFFFF, `subtitle-yellow` #FFE27A, `subtitle-outline` #000000 @ 85%, `subtitle-box` #0C0609 @ 75%, 5 px outline, 24/32/42 em at the 1080-line reference) read well over real video" — where `crates/koma-subs/src/style.rs` — resolved by the owner's visual check in phase 1 step 6d/11 — Owner — Open.
- [x] **Step 4: Run tests to verify they pass**
  Run: `cargo test -p koma-core subtitle::`; `cargo test -p koma-subs -- ass_writer:: style::` — Expected: all pass. `cargo xtask lint-tokens` still `[ok]` (it checks `.slint` files only; the `include_str!` test in `style.rs` is the enforcement for `koma-subs`).
- [x] **Step 5: Commit**
  ```bash
  git add crates/koma-core/src/subtitle.rs crates/koma-core/src/lib.rs crates/koma-core/README.md crates/koma-subs/src/style.rs crates/koma-subs/src/ass_writer.rs docs/design docs/verify-register.md
  git commit -m "feat(subs): write cues as ASS events" -m "- add shared TextStyle and style token constants
  - escape text and map spans and placement to overrides
  - check constants against the theme tokens
  - record V-95 and V-97 in the verify register"
  ```

### Task 10: Fuzz targets and scheduled job (PR 6a-4)

**Files:**
- Modify: `fuzz/Cargo.toml` (description and `koma-subs = { path = "../crates/koma-subs" }`, five `[[bin]]` entries)
- Modify: `fuzz/Cargo.lock` (generated)
- Modify: `fuzz/README.md`
- Create: `fuzz/fuzz_targets/{subtitle_text,srt,webvtt,ttml,microdvd}.rs`
- Modify: `.github/workflows/scheduled.yml` (fuzz job)

**Parallel:** After Tasks 2–6; can run alongside Task 11's docs only if files stay disjoint (Task 10 owns `fuzz/README.md` and `scheduled.yml`). 6b Task 9 adds two libass bridge targets (`libass_script`, `libass_chunk`) to the same files later (second PR rebases).

**Interfaces:**
- Targets, each `#![no_main]` and using `libfuzzer_sys::fuzz_target`:
  - `subtitle_text`: `koma_subs::text::decode(data)` result passed to `black_box`.
  - `srt`, `webvtt`, `ttml`: decode arbitrary bytes with `text::decode` (return early on error), then parse with the matching `parse` and `black_box` the result.
  - `microdvd`: decode bytes, then call `microdvd::parse` and `microdvd::parse_with_frame_rate(text, 25.0)` and `black_box` both results.
- Add each as a `[[bin]]` with `name`, `path = "fuzz_targets/<name>.rs"`, `test = false`, `doc = false`, `bench = false`. Update `fuzz/Cargo.toml`'s `description` to cover `koma-ffmpeg` and `koma-subs`; update `fuzz/README.md`'s intro and targets.
- `.github/workflows/scheduled.yml` fuzz job: **the fuzz workspace depends on `koma-ffmpeg`, so every build and run needs `cargo xtask ffmpeg build` and `eval "$(cargo xtask ffmpeg env)"`**; add a `Seed the subtitle corpora` step (`id: seed_subs`) that creates `fuzz/corpus/<target>` and copies fixtures: `subtitle_text` from all four `crates/koma-subs/tests/fixtures/formats/*`; `srt` from `formats/sample.srt`; `webvtt` from `formats/sample.vtt`; `ttml` from `formats/sample.ttml`; `microdvd` from `formats/sample.sub`. Run each new target with `eval "$(cargo xtask ffmpeg env)" && cargo +nightly-2026-12-10 fuzz run --target x86_64-unknown-linux-gnu <target> -- -max_total_time=600` (the prebuilt cargo-fuzz is musl and needs the explicit target, as the existing steps do); increase `timeout-minutes` to 120 so all seven targets fit (the existing `demux`/`probe_mapping` plus the five new parser targets); let later targets run after an earlier failure with `if: ${{ !cancelled() && steps.seed.outcome == 'success' && steps.seed_subs.outcome == 'success' }}`, matching the existing demux/probe_mapping pattern. Note in the workflow/README comment that 6b Task 9 adds the two libass targets (`libass_script`, `libass_chunk`) and libass to this build, so the job must keep using the built stack and the second PR rebases the shared files.

- [ ] **Step 1: Add the targets, manifest entries and workflow steps**
- [ ] **Step 2: Build the fuzz workspace**
  Run: `cargo xtask ffmpeg build && eval "$(cargo xtask ffmpeg env)" && cargo +nightly-2026-12-10 check --manifest-path fuzz/Cargo.toml` (install the dated nightly as [fuzz/README.md](../../../fuzz/README.md) says) — Expected: PASS after updating `fuzz/Cargo.lock`; a missing API or wrong target name fails here.
- [ ] **Step 3: Smoke-run each target for a short bounded time** (after the one-time `cargo install --locked cargo-fuzz@0.13.2`, with `eval "$(cargo xtask ffmpeg env)"`, and seeding the corpora as above)
  Run: `cargo +nightly-2026-12-10 fuzz run --target x86_64-unknown-linux-gnu <target> -- -runs=1000` for `subtitle_text`, `srt`, `webvtt`, `ttml`, `microdvd` — Expected: no crash or artifact for each.
- [ ] **Step 4: Update `fuzz/README.md`** with the five targets, per-target seed commands/mapping, the FFmpeg env requirement and that a crash becomes a `koma-subs` regression test; note that 6b Task 9 adds `libass_script` and `libass_chunk` later; keep the description of the excluded fuzz workspace accurate.
- [ ] **Step 5: Commit**
  ```bash
  git add fuzz/Cargo.toml fuzz/Cargo.lock fuzz/README.md fuzz/fuzz_targets .github/workflows/scheduled.yml
  git commit -m "test(subs): add subtitle parser fuzz targets" -m "- fuzz text decoding and each text parser
  - seed corpora from the synthetic fixtures
  - run the new targets in the weekly scheduled job"
  ```

### Task 11: Documentation, sample-media rows and verify register (PR 6a-4)

**Files:**
- Modify: `crates/koma-subs/README.md`
- Check/complete: `crates/koma-sources/README.md`, `crates/koma-core/README.md`
- Modify: `docs/progress.md`
- Modify: `docs/verify-register.md`
- Modify: `docs/testing/sample-media.md`
- Modify: `docs/testing/strategy.md`
- Modify: `docs/architecture/overview.md`
- Modify: `docs/roadmap.md`
- Modify: `docs/glossary.md`
- Modify: this plan (tick checkboxes)

**Parallel:** After Tasks 2–10; only docs. (Task 10 owns `fuzz/README.md` and `scheduled.yml`, so keep them disjoint.)

- [ ] **Step 1: Update the crate READMEs**
  - `crates/koma-subs/README.md`: purpose (pure Rust side of step 6a; libass bridge/canvas arrive in 6b), public API for `text::decode`, `Cue`/`Span`/`Placement`/`VerticalAnchor`, all four parsers (`parse` and `microdvd::parse_with_frame_rate`), `ass_writer::write`, `sidecar::match_sidecars` (BCP 47 primary subtags), `style` constants; invariants (16 MiB limit before decoding, DTD/depth/node limits, lenient skipping with an error only when no valid cue survives, sorted cues with overlaps kept, no style literals outside `style.rs`, stable sidecar order, no paths in errors); how to test (`cargo test -p koma-subs`, fuzz commands from `fuzz/README.md` with `cargo xtask ffmpeg env`).
  - Add the three **[Verify]** markers next to their invariants/API in this README: V-95 (narrowed: U+2060 renders invisibly with the bundled Instrument Sans; placement tags land as computed), V-96 real-world `chardetng` accuracy, V-97 subtitle style tokens over real video. The code files (`crates/koma-subs/src/text.rs`, `ass_writer.rs`, `style.rs`) already carry the markers and their register rows were added by Tasks 2 and 9; this step adds `crates/koma-subs/README.md` to the `Where` column of each of V-95..V-97.
  - Check/complete `crates/koma-sources/README.md`: `LocalSource::list(Option<&VPath>) -> Result<Vec<Entry>, SourceError>`, `Entry`/`EntryKind`, root via `None`, sorted names, `NotFound` for missing/non-directory, Windows checks, non-UTF-8 names skipped, symlinks not followed (symlinked folders listed as `File`, so the 6d caller tries `list(Some("Subs"))` on any `Subs` entry regardless of `EntryKind`), no paths in errors, same OS-hang limitation as `open`.
  - Check/complete `crates/koma-core/README.md`: the `subtitle` module (`TextStyle`, `SubtitleSize`, `SubtitleColour`, `SubtitleBackground`).
- [ ] **Step 2: Update `docs/testing/sample-media.md`**
  - Add a section after "Generated test clips (committed)": "Synthetic subtitle fixtures (`crates/koma-subs/tests/fixtures/`)" with a table of the four committed fixtures (`formats/sample.srt`, `sample.vtt`, `sample.ttml`, `sample.sub`), its synthetic content, encoding (UTF-8), byte size and SHA-256. Fill sizes/hashes from `wc -c` and `sha256sum`; state that they contain no third-party material and are MIT. The encoding tests build their inputs in code; no encoded text files are committed in 6a (6b Task 8 adds encoded FFmpeg sidecar clips).
  - Do not edit the existing Gaps list: it has no "WebVTT/SRT sidecars and non-UTF-8 sample" line; leave the FFmpeg clip gaps (ASS with font attachment, bitmap clip) for 6b/6c.
- [ ] **Step 3: Check and finish the verify-register rows (V-95..V-97; 6b uses V-98 onward)**
  - Rows for V-95 and V-97 were added by Task 9 (PR 6a-3b) and V-96 by Task 2 (PR 6a-2a), each in the PR that added its `[Verify]` marker (the `Subtitles` group after Slint UI is created once by whichever of 6a-2a/6a-3b lands first and appended to by the other). Confirm their text and add `crates/koma-subs/README.md` to each `Where` column (markers are now in both code and README); keep the IDs disjoint from 6b's V-98 onward:
    - `V-95`: "`ass_writer` escaping (`\{`, `\}`, `\` followed by U+2060, `\h`), placement tags and the Default style render in libass 0.17.5 as the tests assume; U+2060 renders invisibly with the bundled Instrument Sans (no tofu) and placement tags land as computed; basis checked 2026-12-20 against libass 0.17.5 `ass_parse.c`/`ass_render.c` and FFmpeg 9.1 `libavcodec/ass.c`" — where `crates/koma-subs/src/ass_writer.rs`, `crates/koma-subs/README.md` — resolved by 6b Task 5's libass round-trip render test (width equality for a backslash cue vs the same cue without U+2060 proving U+2060 invisible, and placement assertions for the `\an`/`\pos` tags) and the spec §7 cue → writer → libass event count/time proptest, closed in the register by 6b Task 5 (PR 6b-2a) — Claude — Open.
    - `V-96`: "`chardetng` 1.0.0 detects real-world legacy subtitle files (Windows-1252, CP1251, Shift_JIS, GBK, Big5) as reliably as the generated multi-sentence test texts; UTF-16 BOM/NUL handling is test-covered" — where `crates/koma-subs/src/text.rs`, `crates/koma-subs/README.md` — resolved on the owner's real subtitle samples — Claude — Open.
    - `V-97`: "The subtitle style tokens (`subtitle-white` #FFFFFF, `subtitle-yellow` #FFE27A, `subtitle-outline` #000000 @ 85%, `subtitle-box` #0C0609 @ 75%, 5 px outline, 24/32/42 em at the 1080-line reference) read well over real video" — where `crates/koma-subs/src/style.rs`, `crates/koma-subs/README.md` (values from `docs/design/theme-tokens.md` §1 Palette; link it from the register row as `[theme tokens §1](design/theme-tokens.md#1-palette)`) — resolved by the owner's visual check in phase 1 step 6d/11 — Owner — Open.
- [ ] **Step 4: Update progress, architecture, roadmap, glossary and strategy**
  - `docs/progress.md`: Now says 6a is complete (pull requests 6a-1, 6a-2a, 6a-2b, 6a-3a, 6a-3b and 6a-4) with `koma-subs` parsers/writer/sidecar, `LocalSource::list`, fuzz targets and the fixture table; Next action says 6b-1a (`libass` stack, ADR-0052, CI/Flatpak packages) and 6b-1b (fonts/style additions after 6a-3b), then ffi/canvas and 6c follow; In flight cleared for 6a; Deferred findings notes: (a) `ass_writer` writes the em size constants and 6b-1b Task 4 replaces `size_points` with the face-metric Instrument Sans conversion (`fontsize_for_em` parsed from the bundled face's OS/2 win ascent+descent metrics; integer arithmetic, no `u32`↔`f32` casts; 24/32/42 logical px become 32/43/56; no `size_for_height`/`outline_for_height` because libass scales to the configured frame size) (spec §6.5); (b) escaping uses U+2060 and awaits 6b Task 5's libass round-trip render test and spec §7 cue → writer → libass proptest (V-95, closed by 6b Task 5 in PR 6b-2a); (c) ADR-0026's "fuzz target when a parser is written" is met by the shared PR 6a-4 because the fuzz manifest is one file; (d) encoding tests generate their inputs in code and 6b Task 8 adds encoded sidecar media.
  - `docs/architecture/overview.md`: `koma-subs` row mentions the 6a pure parsers/matching/writer, with the libass bridge/canvas from 6b still to come; `koma-sources` row mentions `LocalSource::list` for sidecar discovery.
  - `docs/roadmap.md`: step 6 status line records 6a done and 6b–6d pending.
  - `docs/glossary.md`: add Sidecar, SDH (hearing-impaired), MicroDVD, TTML and VerticalAnchor (cue box vertical anchor) terms.
  - `docs/testing/strategy.md`: fuzz row lists the existing `demux`/`probe_mapping` targets and the five 6a parser targets (`subtitle_text`, `srt`, `webvtt`, `ttml`, `microdvd`) (seven in all) and their fixture seeds, and states that 6b Task 9 adds `libass_script` and `libass_chunk` (nine targets in total); note the fuzz job runs `cargo xtask ffmpeg build` and `eval "$(cargo xtask ffmpeg env)"`.
- [ ] **Step 5: Verify docs and commit**
  Run: `cargo xtask check-docs` — Expected: `[ok]`; `cargo xtask lint-tokens` remains `[ok]` (it checks `.slint` files only; the `style.rs` token test is the check for `koma-subs`).
  ```bash
  git add crates/koma-subs/README.md crates/koma-sources/README.md crates/koma-core/README.md docs/progress.md docs/verify-register.md docs/testing/sample-media.md docs/testing/strategy.md docs/architecture/overview.md docs/roadmap.md docs/glossary.md docs/superpowers/plans/2026-12-20-phase1-step6a-subtitle-parsers.md
  git commit -m "docs(subs): record step 6a subtitle parsers" -m "- document koma-subs APIs, limits and invariants
  - record synthetic fixtures and check verify rows V-95 to V-97
  - update progress, architecture, roadmap and glossary"
  ```

## Review 1 resolution
- **B1** fixed in Tasks 1, 9 and 11 and the "Shared files and merge order" table: 6a owns `style.rs`, `ass_writer.rs`, the four token rows, `ui-spec.md`, the mock-up and the module list; 6b adds the face-metric conversion after 6a-3b, drops its token edits, has the narrow V-95-only right to modify `ass_writer.rs`, and the second PR rebases shared docs/workflows.
- **B2** fixed in Task 1 Step 5 and the PR table: Task 1 ships with Task 3 (SRT) in PR 6a-1 so every shared helper has a caller at the gate; no dead-code attribute.
- **M1** fixed in Task 1 Step 5 and the 6a-1 table row: `Cargo.lock` is staged and listed.
- **M2** fixed in Task 8: byte-wise expected order is `[Subs Folder, a.mkv File, b.srt File]`.
- **M3** fixed in Task 8: `list(&self, dir: Option<&VPath>)`, `None` = source root, both tested; spec §6.3 already states this signature.
- **M4** fixed in Task 8: metadata + `is_dir` check, combinator entry collection via tested `entry_from`, non-UTF-8 names skipped, no Windows reserved-name IO test, symlink rule documented.
- **M5** fixed in Task 9 (and V-95/Task 11): U+2060 after backslash instead of `\\`, CR/NUL/C0 handling, tab to space, expected strings updated; basis verified 2026-12-20 against libass 0.17.5 and FFmpeg 9.1 sources and **[Verify] V-95** narrowed to U+2060 rendering invisibly with the bundled face; 6b Task 5 adds the round-trip render test and closes V-95 (PR 6b-2a); 6b Task 7 only verifies the closure.
- **M6** fixed in Task 9: `YCbCr Matrix: None` emitted and asserted (confirmed against FFmpeg 9.1 `libavcodec/ass.c:44` locally).
- **M7** fixed in Tasks 1, 4, 5 and 9: `VerticalAnchor`, WebVTT line alignment, TTML origin/extent/displayAlign/textAlign placement, writer `\an` + `\pos` defaults.
- **M8** fixed in Task 5: `xml:space` collapsing/preserve and `f`/`t`/frame-clock metrics with `ttp:frameRate`, `ttp:frameRateMultiplier`, `ttp:tickRate` and table tests.
- **M9** fixed in Tasks 1, 3, 4, 5 and 6 (R4): skip untimeable/non-positive cues, Err only when content yields no valid cue with the first bad line, MicroDVD `{n}{}` ends at the next cue's start.
- **M10** fixed in Tasks 1, 3 and 4: SRT `{\anN}` → Placement and other `{\...}` dropped; WebVTT timestamp tags dropped, `<rt>` content dropped, default colour classes mapped.
- **M11** fixed in Tasks 1, 2, 3, 4, 6 and 7: timestamp boundary fractions, NUL count/8×/4095-4096 tests, shared `cue::lines` CR tests, dotted sidecar and duplicate tests, MicroDVD fps/overflow tests.
- **M12** fixed in Tasks 9 and 11: 6b-1b Task 4 adds the face-metric conversion to `size_points` (no `size_for_height`/`outline_for_height`), 6b Task 5 adds the libass round-trip render test and the spec §7 cue → writer → libass event count/time proptest, and closes V-95 (PR 6b-2a); this plan's references point to those tasks.
- **M13** fixed in Task 10: `cargo xtask ffmpeg build` and env added to build/smoke commands and workflow, explicit `--target x86_64-unknown-linux-gnu`, seed mapping stated, manifest description/README updated, libass note for 6b.
- **M14** fixed in Task 7: BCP 47 primary subtag output, full ISO 639-1/2 table scope, 639-2/B→/T mapping and `hi` language/flag tests.
- **M15** fixed in Task 2 (and Task 11 sample-media removal): generated multi-sentence inputs with `encoding_rs`/`encode_utf16`, guessed encoding name asserted, no binary fixture blobs.
- **Minor 1** fixed in Task 2: `Iso2022JpDetection::Deny`.
- **Minor 2** fixed in Task 5: depth defined from the root element (root = 1), checked before descending, test 60/61 spans.
- **Minor 3** fixed in Tasks 1, 4 and 5: `green`/`lime` values, `rgb()`/`rgba()` parsing, WebVTT default colour classes mapped.
- **Minor 4** fixed in Task 1: unquoted/single-quoted/multiple `<font>` attributes and a no-op stack entry for colour-less fonts.
- **Minor 5** fixed in Task 9: colour reset writes `\c&H<style BBGGRR>&`; italic/bold/underline close with `0` tags.
- **Minor 6** fixed in Task 6: `{y:i|b|u}`, `{c:$BBGGRR}`, leading `/` mapped; other `{X:...}` dropped; garbled note removed.
- **Minor 7** fixed in Tasks 6 and 9: `u8` alpha constants `OUTLINE_ALPHA`/`BOX_ALPHA` checked against percentages; integer time math; MicroDVD range-check + justified allow.
- **Minor 8** fixed in Task 9: `REFERENCE_HEIGHT` cites spec §6.5/§12 call 7; margins cite `page-inset` and mock-up `.player.idle .cue{bottom:80px}`, checked in `style_constants_match_theme_tokens`.
- **Minor 9** fixed in Task 9: box colour/padding and `.cue span` literals use the new variables.
- **Minor 10** fixed in Tasks 9 and 11: `lint-tokens` is described as `.slint`-only; the `style.rs` include test is named as the enforcement.
- **Minor 11** fixed in the PR batch table: bottom-up estimates and split 6a-2 into 6a-2a/6a-2b and 6a-3 into 6a-3a/6a-3b.
- **Minor 12** fixed in the shared-file table, Task 1/8/9/11 and PR checkpoint: README and progress ownership assigned; `koma-core` README added to Task 9.
- **Minor 13** fixed in Task 11: bogus gap-removal instruction removed.
- **Minor 14** fixed in Tasks 2, 9 and 11: `[Verify]` markers placed in README/code and V-97 links to `theme-tokens.md#1-palette`.
- **Minor 15** fixed in Global Constraints and the PR checkpoint: coordinator appends the `Co-Authored-By:` trailer.
- **Minor 16** fixed in Task 11: ADR-0026 fuzz-timing deviation recorded in `docs/progress.md` (shared PR 6a-4).
- **Minor 17** fixed in Task 8: non-UTF-8 names skipped and tested per OS.
- **Minor 18** fixed in Task 7: fallback excludes stems of other video files, with `fallback_does_not_claim_another_video_stem`.
- **Minor 19** fixed in Task 9: zero-length rounded events clamp to 1 centisecond, covered by tests.
- **Minor 20** fixed in Task 1 and Task 4: `&lrm;`/`&rlm;` entities supported and tested.

## Review 2 resolution
No blockers were reported in review 2.
- **M1** fixed in Task 3: `{\an8}` expects Top/Center; added `{\an2}`, `{\an4}` and `{\an6}`, pinning every row and column value.
- **M2** fixed in Task 1: stable sort by start; input `[2..4, 1..3, 1..2]` expects full cues `[1..3, 1..2, 2..4]`, also pinning stability.
- **M3** fixed in Task 8: the real non-UTF-8 file-name test is `#[cfg(target_os = "linux")]`; pure `entry_from` tests cover the branch on Unix and Windows.
- **M4** fixed in Task 9 and the shared-file tables: every `ass_writer` font-size assertion reads `style::size_points(style)`/constants (only `size_points_maps_small_medium_large` holds 24/32/42 and 6b updates it); added the `ass_writer.rs` shared-file row giving 6b Task 5 the narrow V-95-only right to change escaping/placement with measured evidence.
- **M5** fixed in Global Constraints, Task 9 and Task 11: 6b Task 5 now owns the spec §7 cue → writer → libass event count/time proptest (with the `ASS_Event` layout declared there) and the round-trip render test; 6a references cite 6b Task 5 for both and for closing V-95 in the register (PR 6b-2a), with 6b Task 7 only verifying the closure.
- **M6** fixed in the PR table, Global Constraints, parallel map, merge order and PR checkpoint: 6a-3 is split into 6a-3a (Tasks 5+6 TTML/MicroDVD, ~160–200) and 6a-3b (Task 9 writer/style/tokens, ~70–90); `cargo mutants --list --in-diff` counts are recorded before each push; split threshold aligned near ~150 with named boundaries.
- **m1** fixed in Task 6: `const I64_LIMIT: f64 = 9_223_372_036_854_775_808.0`, checked `value < I64_LIMIT && value >= -I64_LIMIT`, justified `cast_possible_truncation`/`cast_precision_loss` only (no `cast_sign_loss`, no over-precise literal).
- **m2** fixed in Task 5: tick-rate default is `ttp:tickRate`, else effective frame rate × `subFrameRate` only when `ttp:frameRate` is declared, else 1 tick/s; `begin="5t"` with no parameters = 5 s test added.
- **m3** fixed in Task 5: container end is inherited and clips descendants; a `<p>` is skipped only when no end is resolvable; missing `tts:extent` is documented as zero height; non-percent region origins ignore placement without skipping the cue; tests added.
- **m4** fixed in Task 6: timing-error vs malformed classes defined (`{<int>}{<int or empty>}` with bad range/overflow/unresolved end → `InvalidTiming`; everything else → `Malformed`) with one test per case.
- **m5** fixed in Task 6: lowercase `{y:…}`/`{c:…}` apply to the current line only and uppercase `{Y:…}`/`{C:…}` to the whole cue; two-line tests added.
- **m6** fixed in Task 4: `Ok(vec![])` only for header plus blank/NOTE/STYLE/REGION blocks; non-blank text blocks without timing → `Malformed { line: first_text_line }`; both tested.
- **m7** fixed in Task 9: tab maps to a single space, other C0 controls dropped; test expects `d e`.
- **m8** fixed in Task 9: the escaping test gives the exact Rust literal `"\\h\\ha\\{b\\}\\\u{2060}c\\Nd e"` and `"a\\N\\h\\hb"`.
- **m9** fixed in Global Constraints, Task 9 and Task 11: libass 0.17.5 `ass_parse.c`/`ass_render.c` and FFmpeg 9.1 `libavcodec/ass.c` sources cited with date; V-95 narrowed to U+2060 invisibility with the bundled face and placement landing as computed; 6b Task 5 asked to assert backslash-cue image width equals the same cue without U+2060.
- **m10** fixed in Tasks 2, 9, 11 and the PR/shared tables: V-96 row and marker land in 6a-2a (`text.rs`), V-95/V-97 rows and markers in 6a-3b (`ass_writer.rs`/`style.rs`), task 11 adds README markers and only extends `Where`; `verify-register.md` is a shared rebase file with disjoint IDs.
- **m11** fixed in the Global Constraints, shared-file table, Tasks 9, 10 and 11: removed stale `size_for_height`/`outline_for_height` and `6a-3` references; added `pub mod fonts;` (6b-1b Task 4), named 6b Task 9's `libass_script`/`libass_chunk` targets in the workflow/fuzz rows, and made `strategy.md` name the existing `demux`/`probe_mapping`, 6a's five parser targets and 6b's two libass targets (nine total). The companion 6b plan's token spelling is 6b-plan-owned and outside this file's edit scope; 6a uses `@ 75%` throughout.
- **m12** fixed in Task 2: per-encoding minimums (300 non-ASCII characters for CP1251/Shift_JIS/GBK/Big5; 60 accented letters across 8 distinct sentences for Windows-1252).
- **m13** fixed in Task 7: flag-only `<video>[.forced][.sdh][.hi].<ext>` forms accepted with `language: None` (lone `hi` stays Hindi; `hi` with another flag is HI); tests added.
- **m14** fixed in Task 8 and Task 11: `entry_from` does no sorting (`list_checked` sorts after collection), and the recorded 6d rule is to call `list(Some("Subs"))` on any `Subs` entry regardless of `EntryKind` because symlinks are listed as `File`.
- **m15** fixed in Task 1 and Tasks 3–6: `push_break` keeps consecutive breaks, shared `trim_breaks` drops only leading/trailing breaks when each parser finalises a cue; tests in `cue.rs` and all four parsers.
- **m16** fixed in Task 7: language table comment records the ISO 639-2 registration authority source and date 2026-12-20; structural uniqueness/lowercase/length test added with `eng`, `fre`, `ger`, `chi`, `zho`, `English` mappings.
- **m17** fixed in Task 4: `<c...>`/`</c>` rewritten to balanced `<font>`/`</font>`, class suffixes stripped from `<i>`/`<b>`/`<u>`; nested colour and `<i.x>` tests added.
- **m18** fixed in Task 3: SRT parses only the first whitespace-separated token after `-->` and ignores trailing coordinates; test added.
- **Coordinator rulings S6–S8 (6b scope):** the 6a part of S6 (non-UTF-8 filename test only on Linux) is fixed in Task 8; the macOS patch/brew/RUNPATH, Windows pkg-config, and 6b safety/coverage/MIME/fuzz-runtime items belong to the 6b plan (read-only here) and are noted for the coordinator's 6b update; S2/S3/S4/S5 are applied as described in M4/M5/M6/M1/M2 above.

## Review 3 resolution

Binding rulings T1–T4 are applied; both review-3 files (6a and 6b) were read and every finding is mapped below. Findings whose fix is only in the companion 6b plan are marked companion-owned; the 6a references to those items are aligned to the adopted design.

### 6a review 3 findings

- **M1** — fixed in Global Constraints, Review Focus 5, Tasks 9 and 11, the shared-file `docs/verify-register.md` row, PR batches and the earlier resolution notes: V-95 is closed by 6b Task 5 (PR 6b-2a) citing `ass_writer_round_trip_renders_the_expected_events` and `ass_writer_events_round_trip_through_libass`; 6b Task 7 only verifies the closure. No "6b Task 7 closes V-95" text remains.
- **M2** — fixed in "Shared files and merge order", the shared-file `scheduled.yml` row and the PR batches: 6b-1a is Tasks 1–3 (ADR-0052, xtask stack, CI/Flatpak packages) and 6b-1b is Task 4 alone; CI/scheduled packages land in 6b-1a, the same PR as the first libass build; merge order is written as two chains (`6a-1 → 6b-1a` and `6a-3b + 6b-1a → 6b-1b → 6b-2a → 6b-2b`).
- **m1** — fixed in the shared-file table and Task 9: stale "6b-1" replaced with `6b-1b` (Task 4 fonts/style) and `6b-1a` (Task 3 packages).
- **m2** — fixed in the PR batches, Global Constraints, parallel map and PR checkpoint: removed the "aligned with 6b's ~90" wording; 6a uses spec §3's pure-Rust bound (split near ~150 mutants, hard limit 200 or the 900 s shard), while 6b's ~90 threshold is for libass/xtask code; 6a-3a is expected to split into a Task 5 TTML PR and a Task 6 MicroDVD PR above 150; 6b does not wait on 6a-3a.
- **m3** — companion-owned (no 6a edit): 6a already uses `@ 75%` throughout and its token test asserts that spelling; the 6b line 44 spelling is fixed in the 6b plan. Earlier resolution note reworded to avoid repeating the wrong token spelling.
- **m4** — fixed in the `scheduled.yml` shared row, Task 11 `strategy.md` and Task 10: wording now says the existing `demux`/`probe_mapping`, 6a's five parser targets and 6b's two libass targets (nine total), never "seven 6a targets".
- **m5** — fixed in Task 9 escaping text and test: tabs map to a space first, then leading spaces become `\h`; added `"\tx"` → `"\\hx"` to `escapes_braces_backslashes_control_chars_and_leading_spaces`.
- **m6** — fixed in Task 6: defined `<int>` field syntax (optional `-` then one or more ASCII digits); a field with that syntax that overflows `i64` (for example `{99999999999999999999}{1}x`) is `InvalidTiming`; added to `malformed_and_timing_error_lines_are_classified_separately`.
- **m7** — fixed in Task 3: a numeric line directly before a timing line is an index, any other numeric line is cue text; added `numeric_cue_text_that_is_not_an_index_is_kept` and Step 3 wording.
- **m8** — fixed in Task 5: `1000 1001` frameRateMultiplier at frameRate 24 with `begin="10f"` = `MediaTime::from_nanos(417_083_333)`; region placement uses integer hundredths with midpoints half rounded up, with the odd-extent test (`origin="20% 20%"`, `extent="60% 15.01%"`, `displayAlign="center"` → `line: Some(27.51 %)`).
- **m9** — fixed in Tasks 2, 9 and 11: the `Subtitles` register group is created once by whichever of 6a-2a/6a-3b lands first and appended to by the other.

### 6b review 3 findings affecting 6a / cross-plan agreement

- **B1** — fixed in the 6a merge order and shared-file table: 6b-1a = Tasks 1, 2, 3 (xtask stack + CI/Flatpak package edits + ADR), 6b-1b = Task 4 alone; CI/scheduled packages land in 6b-1a with the first libass build; Task 3 owns `xtask/README.md` and the Flatpak module lands with the patch files. Companion 6b plan moves Task 3 into 6b-1a.
- **M1** — fixed in 6a cross-references (Global Constraints, Task 9): 6b Task 5 declares the full `ASS_Event` layout including `render_priv` (80 bytes) with a size/offset layout test; the declaration and test belong to companion 6b Task 5.
- **M2** — fixed in 6a cross-references (Global Constraints, Review Focus 5, Task 9): 6b Task 5 asserts the exact U+2060 width equality (±1 px, no extra glyph) and the placement position assertions (`Placement { line: Some(25 %), anchor: Top, position: None, align: Center }` → top edge ±2 px of y = 270 and centre ±2 px of x = 960; `Bottom`/`Start` `\an1\pos(384,864)` → bottom ±2 px of 864 and left ±2 px of 384); V-95 is closed by Task 5 (PR 6b-2a) and Task 7 verifies.
- **M3** — companion-owned (no 6a text): canvas `checked_canvas_len` keeps only the `MAX_CANVAS_SIDE` side check and drops the unreachable product-overflow branch/test; the 6a plan has no canvas code or reference.
- **m1** — fixed in 6a Global Constraints, merge order, Task 9 and Task 11 progress note: `size_points` uses integer arithmetic `(em * (WIN_ASCENT + WIN_DESCENT) + UNITS_PER_EM / 2) / UNITS_PER_EM` with `u32` constants giving 32/43/56 and no `u32`↔`f32` casts; companion 6b Task 4 implements it.
- **m2** — fixed in 6a Task 9 cross-reference: the capital-H measurement is at 1920×1080 with ±1 px tolerance on the Character image only and never requires `Outline=0` (ass_writer emits `Outline=5`); companion 6b Task 5 implements it.
- **m3** — fixed/preserved: 6a already registers V-96 in 6a-2a and V-95/V-97 in 6a-3b, each in the PR that first adds its `[Verify]` marker; the shared table rule is restated for 6b (each row lands in the PR that first marks it; companion 6b Tasks 2/3/4/5).
- **m4** — fixed in 6a: mutant-budget splits are stated as two PRs on the named boundary, not commit splits; companion 6b names 6b-1a-i/6b-1a-ii.
- **m5** — fixed in the 6a shared `docs/verify-register.md` row: 6a rows V-95..V-97 land in 6a-2a/6a-3b and 6a-4 only extends `Where`; Task 5 closes V-95 citing both round-trip tests; companion 6b ownership row updated there.
- **m6** — fixed in 6a for stale PR names and target counts (see 6a m1/m4 and Task 11 `strategy.md`); the 6b line 27 `scheduled.yml`/`ci.yml` attribution is companion-owned and Task 3 is now in 6b-1a.
- **m7** — fixed in 6a merge order as two chains (`6a-1 → 6b-1a`; `6a-3b + 6b-1a → 6b-1b → 6b-2a → 6b-2b`, with 6a-2a/2b/3a/4 independent); companion 6b line 18 matches.
- **m8** — companion-owned (no 6a text): the Flatpak `nasm` fallback note belongs to companion 6b Task 3; 6a has no Flatpak manifest row.
- **m9** — fixed in the 6a shared `docs/progress.md` row and PR checkpoint: coordinator updates after each merge plus each plan's final task (6a Task 11, 6b Task 7); other parallel branches never edit it.
- **m10** — fixed in 6a Task 9 Steps 2 and 4: `cargo test -p koma-subs -- ass_writer:: style::`.
- **m11** — companion-owned (no 6a text): `load_script` takes the length as `usize` in companion 6b Task 5; 6a has no `script_len` reference.
- **m12** — fixed in 6a Task 11 commit subject: `docs(subs): record step 6a subtitle parsers` (44 characters).
