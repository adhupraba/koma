# koma-fuzz

Fuzz targets for `koma-ffmpeg` ([ADR-0026](../docs/adr/0026-security-model.md)), built with `cargo-fuzz` on a dated
nightly toolchain. `fuzz/` is a workspace of its own, excluded from the gated one (root `Cargo.toml`), so the
gates of `cargo xtask ci` (clippy, coverage, mutants, `cargo deny`) do not see it; its `Cargo.lock` is committed.
`libfuzzer-sys` 0.4.13 is licensed `(MIT OR Apache-2.0) AND NCSA`; NCSA, for the vendored libFuzzer, is admitted for this
crate only by [ADR-0039](../docs/adr/0039-ncsa-for-the-fuzz-crate.md) (the fuzz binaries are never shipped). Check the
licences with `cargo deny --manifest-path fuzz/Cargo.toml check licenses`.

## Targets
- `demux`: the input's bytes go into a `MemoryRandomAccess` (`koma-core`'s `fakes` feature) and through
  `Demuxer::open`; at most 10,000 packets are read, and each video and audio stream's decoder (one thread) is fed
  until it has given 8 frames, then drained at the end of the stream. Every frame's planes are read, and audio is
  converted to interleaved floats.
- `probe_mapping`: `ProbeData` built from `arbitrary::Unstructured` (at most 64 streams, 2,000 chapters and 64 custom
  channel ids per stream; enumeration codes near FFmpeg's values, every other field arbitrary), then `map_probe`.
  It reaches the mapping through `koma-ffmpeg`'s `fuzz` feature.

Only Koma's code is instrumented: FFmpeg's C code runs on the crafted bytes but is built without sanitizers or
coverage, since FFmpeg is fuzzed upstream ([step 3 design](../docs/superpowers/specs/2026-12-09-koma-ffmpeg-step3-design.md#fuzzing-adr-0026)).

## How to run
Install the toolchain and the tool once: `rustup toolchain install nightly-2026-12-10 --profile minimal` and
`cargo install --locked cargo-fuzz@0.13.2`. Then, from the repository root, after `cargo xtask ffmpeg build`:

```sh
eval "$(cargo xtask ffmpeg env)"
mkdir -p fuzz/corpus/demux
find crates/koma-ffmpeg/tests/media -type f ! -name 'generate*' -exec cp {} fuzz/corpus/demux/ \;
cargo +nightly-2026-12-10 fuzz run demux -- -max_total_time=60
cargo +nightly-2026-12-10 fuzz run probe_mapping -- -max_total_time=60
```

`fuzz/target/`, `fuzz/corpus/` and `fuzz/artifacts/` are git-ignored. The weekly `fuzz` job of
[`scheduled.yml`](../.github/workflows/scheduled.yml) runs each target for 10 minutes the same way and uploads
`fuzz/artifacts/` when it fails.

A 60-second run on the Linux development machine (2026-12-12, seeded with the test clips for `demux`) found no crash:
`demux` made 8,252 runs (135 per second, libFuzzer's `cov` 676), `probe_mapping` 457,817 runs (7,505 per second,
`cov` 499).

## A crash
Reproduce it with `cargo +nightly-2026-12-10 fuzz run <target> fuzz/artifacts/<target>/<file>`, fix it, and add a
regression test to `koma-ffmpeg` that feeds the same input (from memory, as the other tests do). Never commit an
input that holds personal data or third-party media.
