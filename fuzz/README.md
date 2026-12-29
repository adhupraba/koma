# koma-fuzz

Fuzz targets for `koma-ffmpeg`, `koma-library`, `koma-metadata` and `koma-subs` ([ADR-0026](../docs/adr/0026-security-model.md)), built with
`cargo-fuzz` on a dated nightly toolchain. `fuzz/` is a workspace of its own, excluded from the gated one (root
`Cargo.toml`), so the gates of `cargo xtask ci` (clippy, coverage, mutants, `cargo deny`) do not see it; its
`Cargo.lock` is committed. `libfuzzer-sys` 0.4.13 is licensed `(MIT OR Apache-2.0) AND NCSA`; NCSA, for the vendored
libFuzzer, is admitted for this crate only by [ADR-0039](../docs/adr/0039-ncsa-for-the-fuzz-crate.md) (the fuzz
binaries are never shipped). Check the licences with
`cargo deny --manifest-path fuzz/Cargo.toml check licenses`.

The workspace depends on `koma-ffmpeg` and `koma-subs` (which links libass), so every build and run needs the pinned
FFmpeg/libass build and its environment: `cargo xtask ffmpeg build` followed by `eval "$(cargo xtask ffmpeg env)"`.

## Targets
- `demux`: the input's bytes go into a `MemoryRandomAccess` (`koma-core`'s `fakes` feature) and through
  `Demuxer::open`; attachments and codec headers are read, each subtitle stream's decoder is fed until it has given 8
  subtitles, at most 10,000 packets are read, and each video and audio stream's decoder (one thread) is fed
  until it has given 8 frames, then drained at the end of the stream. Every frame's planes are read, and audio is
  converted to interleaved floats.
- `probe_mapping`: `ProbeData` built from `arbitrary::Unstructured` (at most 64 streams, 2,000 chapters and 64 custom
  channel ids per stream; enumeration codes near FFmpeg's values, every other field arbitrary), then `map_probe`.
  It reaches the mapping through `koma-ffmpeg`'s `fuzz` feature.
- `subtitle_text`: passes arbitrary bytes to `koma_subs::text::decode` and discards the result.
- `srt`, `webvtt`, `ttml`: decode arbitrary bytes with `koma_subs::text::decode` (returning early on an error), then
  parse with the matching parser (`koma_subs::srt::parse`, `koma_subs::webvtt::parse`,
  `koma_subs::ttml::parse`) and discard the result.
- `microdvd`: decodes arbitrary bytes with `koma_subs::text::decode`, then calls
  `koma_subs::microdvd::parse` and `koma_subs::microdvd::parse_with_frame_rate` with 25 fps and discards both
  results.
- `libass_script`: reuses one `koma_subs::Session` per fuzz process (320×180, zero margins), interprets valid UTF-8
  inputs as ASS scripts via `Session::load_script`, renders at fixed (0, 1,000, 10,000 ms) and three input-derived
  timestamps, and ignores typed errors.
- `libass_chunk`: reuses one `koma_subs::Session` per fuzz process, resets the track with a minimal ASS header per
  input, splits the input at NUL bytes (or into up to four slices) into a `codec_private` prefix and up to four
  1,000 ms chunks, renders at fixed and input-derived timestamps, and ignores typed errors.
- `file_name`: reads valid UTF-8 inputs as a file's path with `koma_library::name::parse` and checks that a file name
  always gives a title. Its corpus starts from a few made-up names.
- `nfo`: passes arbitrary bytes to `koma_metadata::parse_nfo` and discards the result. Its corpus starts from synthetic
  movie, show, and episode NFO documents.

Only Koma's Rust code is instrumented: FFmpeg's C code and libass itself are built without sanitizers or coverage,
since FFmpeg is fuzzed upstream ([step 3 design](../docs/superpowers/specs/2026-12-09-koma-ffmpeg-step3-design.md#fuzzing-adr-0026)).
The two libass targets therefore mainly guard the Rust bridge and its size/error limits.

## How to run
Install the toolchain and the tool once: `rustup toolchain install nightly-2026-12-10 --profile minimal` and
`cargo install --locked cargo-fuzz@0.13.2`. Then, from the repository root, after `cargo xtask ffmpeg build`:

```sh
cargo xtask ffmpeg build
eval "$(cargo xtask ffmpeg env)"
cargo +nightly-2026-12-10 check --manifest-path fuzz/Cargo.toml
mkdir -p fuzz/corpus/demux
find crates/koma-ffmpeg/tests/media -type f ! -name 'generate*' -exec cp {} fuzz/corpus/demux/ \;
for target in subtitle_text srt webvtt ttml microdvd libass_script libass_chunk file_name nfo; do
  mkdir -p "fuzz/corpus/$target"
done
cp crates/koma-subs/tests/fixtures/formats/* fuzz/corpus/subtitle_text/
cp crates/koma-subs/tests/fixtures/formats/sample.srt fuzz/corpus/srt/
cp crates/koma-subs/tests/fixtures/formats/sample.vtt fuzz/corpus/webvtt/
cp crates/koma-subs/tests/fixtures/formats/sample.ttml fuzz/corpus/ttml/
cp crates/koma-subs/tests/fixtures/formats/sample.sub fuzz/corpus/microdvd/
cp crates/koma-ffmpeg/tests/media/subs-ass.ass fuzz/corpus/libass_script/
cp crates/koma-ffmpeg/tests/media/subs-ass.ass fuzz/corpus/libass_chunk/
printf '%s\0%s' "$(cat crates/koma-ffmpeg/tests/media/subs-ass.ass)" "0,0,Default,,0,0,0,,Hello" > fuzz/corpus/libass_chunk/chunk.bin
printf '%s' 'Tin Comet (2005)/Season 1/[Group] Tin Comet - S01E01-E02 - Dusk [1080p][1A2B3C4D].mkv' > fuzz/corpus/file_name/episode
printf '%s' 'Glass.Harbour.1994.Extended.Cut.CD1.1080p.WEB-DL.AAC5.1.H.264-GROUP.mkv' > fuzz/corpus/file_name/film
printf '%s' '<movie><title>Glass Harbour</title><year>1994</year><uniqueid type="tmdb">42</uniqueid></movie>' > fuzz/corpus/nfo/movie.nfo
printf '%s' '<tvshow><title>Static Bloom</title><uniqueid type="tvdb">99</uniqueid></tvshow>' > fuzz/corpus/nfo/tvshow.nfo
printf '%s' '<episodedetails><title>Pilot</title><season>1</season><episode>1</episode></episodedetails>' > fuzz/corpus/nfo/episode.nfo
cargo +nightly-2026-12-10 fuzz run --target x86_64-unknown-linux-gnu demux -- -max_total_time=60
cargo +nightly-2026-12-10 fuzz run --target x86_64-unknown-linux-gnu probe_mapping -- -max_total_time=60
cargo +nightly-2026-12-10 fuzz run --target x86_64-unknown-linux-gnu subtitle_text -- -max_total_time=60
cargo +nightly-2026-12-10 fuzz run --target x86_64-unknown-linux-gnu srt -- -max_total_time=60
cargo +nightly-2026-12-10 fuzz run --target x86_64-unknown-linux-gnu webvtt -- -max_total_time=60
cargo +nightly-2026-12-10 fuzz run --target x86_64-unknown-linux-gnu ttml -- -max_total_time=60
cargo +nightly-2026-12-10 fuzz run --target x86_64-unknown-linux-gnu microdvd -- -max_total_time=60
cargo +nightly-2026-12-10 fuzz run --target x86_64-unknown-linux-gnu libass_script -- -max_total_time=60
cargo +nightly-2026-12-10 fuzz run --target x86_64-unknown-linux-gnu libass_chunk -- -max_total_time=60
cargo +nightly-2026-12-10 fuzz run --target x86_64-unknown-linux-gnu file_name -- -max_total_time=60
cargo +nightly-2026-12-10 fuzz run --target x86_64-unknown-linux-gnu nfo -- -max_total_time=60
```

The `subtitle_text` corpus is seeded from all four fixture files under
`crates/koma-subs/tests/fixtures/formats/`; each parser target is seeded from its own fixture (`sample.srt`,
`sample.vtt`, `sample.ttml` and `sample.sub`). `libass_script` is seeded from
`crates/koma-ffmpeg/tests/media/subs-ass.ass`; `libass_chunk` is seeded from `subs-ass.ass` plus a synthetic
Matroska-style event line after a NUL separator. The explicit target is needed because the prebuilt `cargo-fuzz` is a
musl binary and would otherwise build for its own target.

`fuzz/target/`, `fuzz/corpus/` and `fuzz/artifacts/` are git-ignored. The weekly `fuzz` job of
[`scheduled.yml`](../.github/workflows/scheduled.yml) runs all eleven targets for 10 minutes each the same way and
uploads `fuzz/artifacts/` when it fails.

A 60-second run on the Linux development machine (2026-12-12, seeded with the test clips for `demux`) found no crash:
`demux` made 8,252 runs (135 per second, libFuzzer's `cov` 676), `probe_mapping` 457,817 runs (7,505 per second,
`cov` 499). On 2026-12-21, smoke runs of the five subtitle targets with `-runs=1000` each and their seeded fixtures
found no crash (`cov` at the end: `subtitle_text` 1,901, `srt` 2,461, `webvtt` 2,727, `ttml` 3,691, `microdvd`
2,369). On 2026-12-22, smoke runs of the two libass targets with `-runs=1000` each found no crash (`cov` at the end:
`libass_script` 87, `libass_chunk` 129). On 2026-12-24 a 60-second run of `file_name` found no crash (218,014 runs,
`cov` 1,792). On 2026-12-29 a 121-second run of `nfo` with four synthetic seeds, `-rss_limit_mb=2048` and
`-max_len=16384` found no crash (3,372,868 runs). Inputs of that length cannot show how the memory for namespaces grows,
which the review of step 11, pull request 5b, found by hand; `parse_nfo` now refuses such files.

## A crash
Reproduce it with
`cargo +nightly-2026-12-10 fuzz run --target x86_64-unknown-linux-gnu <target> fuzz/artifacts/<target>/<file>`, fix it,
and add a regression test to the crate it is in that feeds the same input (from memory, as the other tests
do). Never commit an input that holds personal data or third-party media.
