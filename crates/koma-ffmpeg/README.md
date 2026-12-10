# koma-ffmpeg

Koma's only FFmpeg binding: a thin safe wrapper over `ffmpeg-sys-next` ([ADR-0004](../../docs/adr/0004-own-playback-engine-on-ffmpeg.md), [ADR-0033](../../docs/adr/0033-ffmpeg-raw-bindings.md)).

## Purpose
Step 3a links the FFmpeg that `cargo xtask ffmpeg build` installs ([ADR-0038](../../docs/adr/0038-ffmpeg-build-adds-libswresample.md), superseding ADR-0032)
and checks at run time that the loaded libraries are the ones Koma was built for. Step 3b adds demuxing and decoding.
`unsafe` is confined to the `ffi` module ([ADR-0019](../../docs/adr/0019-workspace-and-crate-boundaries.md)).

## Public API
- `Versions { avutil, avcodec, avformat }` — major versions.
- `compiled_versions()` and `runtime_versions()` — the headers' majors and the loaded libraries' majors.
- `check_versions(compiled, runtime)` — pure comparison; `Err(FfmpegError::VersionMismatch { library, compiled, runtime })` names the first library that differs.
- `check_runtime()` — the run-time versions when they match the compiled ones.
- `FfmpegError` (non-exhaustive).

## Invariants
- The run-time major versions of libavutil, libavcodec and libavformat equal the compiled ones.
- The build is LGPL only: the tests assert the licence string of the loaded libavcodec.
- Every `unsafe` call has a `// SAFETY:` comment.

## How to test
Run `cargo xtask ffmpeg build` once, then `eval "$(cargo xtask ffmpeg env)"` and `cargo test -p koma-ffmpeg`, or simply
`cargo xtask ci`. Without the `ffmpeg env` variables the test binary fails to load the libraries (it does not fall
back to a system FFmpeg of another major version).

The build runs bindgen (through `ffmpeg-sys-next`), which loads libclang, so install it first (sources: the
[bindgen requirements](https://rust-lang.github.io/rust-bindgen/requirements.html) and the
[clang-sys README](https://github.com/KyleMayes/clang-sys#environment-variables), checked 2026-12-10):
- Linux: `sudo apt install libclang-dev`.
- Windows: LLVM (`winget install LLVM.LLVM`); set `LIBCLANG_PATH` to its `bin` folder if bindgen does not find it.
- macOS: the Xcode command line tools; clang-sys searches the `xcode-select` toolchain directory. **[Verify]** that
  they alone suffice (V-84); `brew install llvm` is the documented alternative.
