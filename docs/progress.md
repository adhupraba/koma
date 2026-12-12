# Progress

Where work stands and where to pick up. Read this first; update it in every pull request.

Last updated: 2026-12-12

## Now
- Phase 1 step 3a (the FFmpeg build) is done since 2026-12-10: pull request #15 added the pin file and the pure recipe, #14 added `cargo xtask ffmpeg build` and `ffmpeg env`, the gates refusing a stale build, and the CI steps, and the `koma-ffmpeg` crate (a run-time version and licence check over `ffmpeg-sys-next`) followed in its own pull request. The change was split because the macOS mutation run of the whole of it took 785.9 s against the 600 s budget. CI builds FFmpeg cold in 4 to 7 minutes per OS and caches it by the pin file; the cold Windows build under `Enter-VsDevShell` and the macOS install-name and run-path checks have passed.
- Phase 1 step 3 (`koma-ffmpeg` and the local file source) is done once pull request 3b-6 merges (2026-12-12): `koma-ffmpeg` opens a demuxer over `RandomAccess`, reads packets, seeks, decodes video and audio in software into reusable frames and converts samples to `f32`, with fuzz targets run by a weekly job; `koma-sources` reads local files. See the [step 3 spec](superpowers/specs/2026-12-09-koma-ffmpeg-step3-design.md), the [3b plan](superpowers/plans/2026-12-10-phase1-step3b-ffmpeg-wrapper.md) and the [crate README](../crates/koma-ffmpeg/README.md).
- Phase 1 step 1 (workspace, gates, CI, packaging, releases) is done since 2026-12-06: [plan 1a](superpowers/plans/2026-12-03-phase1-step1a-workspace-gates-ci.md) and [plan 1b](superpowers/plans/2026-12-06-phase1-step1b-packaging-release.md); see [roadmap, phase 1 step 1](roadmap.md#phase-1--core-player-and-library-local--smb).
- The Linux parts of spikes S1 and S2 are done. [ADR-0003](adr/0003-slint-ui-with-skia-wgpu.md) and [ADR-0025](adr/0025-video-and-ui-composition.md) (phase 1) are accepted; [ADR-0005](adr/0005-zero-copy-hw-decode-into-wgpu.md) waits for the Windows and macOS parts of S1.
- The Linux part of spike S4 (audio) is done since 2026-12-07: [ADR-0037](adr/0037-linux-audio-output-and-iec61937-packer.md) picks `cpal`'s PulseAudio host with a fixed buffer for Linux and records a spike packer that matched FFmpeg's `spdif` muxer byte for byte on the tested streams.
- Phase 1 step 2 (`koma-core` playback types) is done since 2026-12-07: [spec](superpowers/specs/2026-12-07-koma-core-playback-types-design.md), [plan](superpowers/plans/2026-12-07-phase1-step2-koma-core.md), [crate README](../crates/koma-core/README.md). `koma-core` holds media time, source paths, the Playable and the `RandomAccess` byte-stream contract; later steps add their own types to it.
- The Windows and macOS parts of spikes S1 and S4 are deferred since 2026-12-09 and have not been run: the owner has no access to the Windows PC or the MacBook Air for now. Phase 1 continues on Linux in the meantime (see Next action).

## Next action
Phase 1 step 4 (`koma-player`: the engine, the clock, the threads, the frame scheduler and the interrupts), from the [roadmap](roadmap.md) and the [design doc](superpowers/specs/2026-12-01-koma-design.md); write its spec and plan first. Step 3 is done once pull request 3b-6 merges. Until the Windows and macOS parts of S1 and S4 have run
([session plan](superpowers/plans/2026-12-07-spikes-s1-s4-windows-macos.md)), ADR-0005 stays Proposed, no step builds
the Windows or macOS hardware-decode hand-off, and step 4 leaves Windows and macOS multichannel output open. The
hand-off contract and the Linux paths may be built as ADR-0005 proposes, since its Linux part met the go criterion;
Windows and macOS use its software-decode upload meanwhile. If their spike parts change the contract, `koma-ffmpeg`,
`koma-player` and `koma-render` follow. Spike S6 (SMB) comes before step 10.

## In flight
Pull request 3b-6 on `feat/step3b-6-ffmpeg-demux` (Tasks 11 to 17 of the [3b plan](superpowers/plans/2026-12-10-phase1-step3b-ffmpeg-wrapper.md), pushed once as one pull request on the owner's instruction of 2026-12-11, because CI takes 30 to 40 minutes and macOS runners are scarce): the demuxer (`Demuxer::open`, packets, active streams, keyframe seeking), the video decoder and `VideoFrame` pictures, sample conversion to `f32`, the audio decoder and `AudioFrame`, and the `cargo-fuzz` targets with a weekly job (ADR-0039 admits the NCSA licence for the fuzz crate). Mutants on the diff of this branch against `origin/main`, after the whole-branch review's fixes: 207 mutants in 109 s on Linux with three cores, 183 caught, 24 unviable, none missed, none timed out. A first run showed 4 timeouts (mutations that made test loops or FFmpeg reads run forever); commit 3e8e576 bounds the test loops (`MAX_PACKETS`), zeroes the AVIO buffer and ends `read_packet` on any non-zero code. The first CI run (2026-12-11) still timed out on two mutants and took 949 s on macOS against the 600 s budget. Since then the read callback returns the count it copied by, the test sources and frame loops are bounded too, and CI runs the mutation gate with incremental builds and the checkout's `target/` (see the [testing strategy](testing/strategy.md)); the whole workspace (844 mutants) also runs without a timeout.

Earlier pull requests of step 3: step 3a is merged (pull requests #15, #14 and the `koma-ffmpeg` crate). Step 3b was planned in nine pull requests; the owner decided on 2026-12-10 to build `libswresample` (DSD decoding; it also restores FFmpeg's Opus decoder, which needs it), to map custom channel layouts and to add a `TooManyStreams` error (spec amended, ADR-0038). PR 3b-1 (`koma-core` picture types, `koma-sources` safe joining and the local file source) is merged as pull request #17 (mutants on its diff: 36 in 12 s on Linux, 32 caught, 4 unviable). PR 3b-2 (`xtask` builds `libswresample` and checks `CONFIG_SWRESAMPLE` and `CONFIG_OPUS_DECODER`) is merged as pull request #20 (mutants on its diff: 8 in 9 s on Linux, all caught). PR 3b-3 (Tasks 5 to 7: the generated test clips, `koma_ffmpeg::init` with the error mapping and the log callback, and FFmpeg reading through `RandomAccess` via AVIO) is merged as pull request #21 (mutants on its diff: 54 in 18 s on Linux, 40 caught, 14 unviable). PR 3b-4 (Tasks 8 and 9: media time and text conversions, and the FFmpeg value tables for pixel formats, sample formats, colours and channel positions) is merged as pull request #22 (mutants on its diff: 34 in 16 s on Linux, 28 caught, 6 unviable). PR 3b-5 (Task 10: `MediaInfo` from plain probe data) is merged as pull request #23 (f62872c; mutants on its diff: 23 in 12 s on Linux, 18 caught, 5 unviable).

## Waiting on the owner
Open owner rows of the [verify register](verify-register.md):
- V-01: the MacBook Air runs macOS 26 or later.
- V-03: MacBook Air display, EDR headroom and refresh rate.
- V-04: can the Odyssey G40B be connected to the Windows PC for HDR tests.
- V-32: SignPath Foundation accepts binaries with Slint's Royalty-free terms.
- V-34: cost and terms of the commercial Slint licence (only if option 3 is picked).
- V-51: Flathub verification if the repository moves to an organisation.
- V-52: Windows signing provider and Microsoft Artifact Signing eligibility.
- V-75: record the Windows PC's display in the hardware matrix.
- V-84: a Mac with only the Xcode command line tools lets bindgen find libclang.
- Run the Windows and macOS parts of spikes S1 and S4 on the owner's machines ([session plan](superpowers/plans/2026-12-07-spikes-s1-s4-windows-macos.md)):
  deferred by the owner on 2026-12-09 until they have access to the machines again. They come before ADR-0005 is
  accepted, before the Windows and macOS hardware-decode paths are built and before Windows and macOS multichannel
  output is settled in `koma-audio`.

## Deferred findings
Phase 1 step 3b, PR 3b-6 (whole-branch review, 2026-12-12):
- Step 4: after a seek on MPEG-TS, `koma-player` must drop frames until a keyframe. FFmpeg 9.1 indexes every TS packet as a keyframe, so `Demuxer::seek` can land on a non-keyframe (pinned by a test, see the [koma-ffmpeg README](../crates/koma-ffmpeg/README.md)).
- Step 4: a failed seek leaves the read position undefined; `koma-player` must seek again before reading.
- Step 4: `VideoFrame::plane` gives `None` for a valid HEVC picture with a left crop window, where stride × rows ends past the buffer (R37); fix: length = stride × (rows − 1) + the visible bytes of a row.
- Step 4 or 5: `libdav1d` row padding may be uninitialised under `plane`'s `&[u8]` (V-85, see the [koma-ffmpeg README](../crates/koma-ffmpeg/README.md#invariants)).
- A source that panics while FFmpeg probes gives a successful open, and in `read_packet` a silent end of file; fix: `Reader::read` stores a "panicked" error before calling the source and restores the previous one after.
- CI: the gate never builds `--features fuzz` or `fuzz/`; `fuzz/Cargo.lock` is covered by neither Dependabot nor the `cargo deny` advisories; the FFmpeg restore, build and save steps are copied three times (a composite action later).
- Tests: no end-to-end test of FFmpeg's generic stream-limit message (`streams-257.mkv` reaches the Matroska one); `send_packet` after `send_end_of_stream` is untested; the test helper `decode()` turns a read error into the end of the file; the zero padding of short input in `samples.rs` is unpinned; no end-to-end test decodes a negative pts.

Phase 1 step 3b, PR 3b-3 (plan, 2026-12-10):
- Forward FFmpeg's log to `tracing` with redaction (ADR-0028); `koma_ffmpeg::init()` silences it for now and only notices the stream-limit message.

Phase 1 step 3b, PR 3b-1 (whole-branch review, 2026-12-10):
- Step 4: `koma-player` must not block stop, seek or shutdown on a local open, read or size call; see the [koma-sources README](../crates/koma-sources/README.md).

Phase 1 step 3a (whole-branch review, 2026-12-10):
- Add a Windows post-install check that `lib/avcodec.lib` exists (`link_check` is `None` on Windows).
- A UNC workspace path becomes `\\server\share\...` and `msys_path` cannot convert it; unsupported, could be refused next to the whitespace check.
- Style and wording: vague "not a small number" pin message; no empty check on `dav1d.options`; `words(&["-S"])` and `step()` against literals; curl hint wording; MSYS2 probes run before `MSYSTEM` is set; `map(String::as_str)` duplication; the separator is inferred from the root; `normalize` drops `..` above the root; dead `Err` channel in `build`; magic command counts in the gates tests; the dev shell is entered on a CI cache hit; `vswhere` without `-products` or `-requires`.

Phase 1 step 2, from the [final whole-branch review on PR #11](https://github.com/adhupraba/koma/pull/11#issuecomment-7464444586):
- `Debug` of `VPath`, and of `Segment`, `Chapter`, `Track` and `Playable` through it, prints paths and titles; log them
  only through ADR-0028's `Redacted` wrapper once it exists.
- The time-base round-trip property draws denominators from 1 000 only; bound the ticks per base to bring back 1/1,
  1/25 and 1/30. Its regression file keeps a seed of the abandoned strategy.
- Step 10: decide whether `StaleNetworkFileHandle` and `ResourceBusy` map to `SourceError::Unavailable`.

Plan 1b: labelled items (M2 to M14) come from the [final whole-branch review on PR #7](https://github.com/adhupraba/koma/pull/7#issuecomment-7459479057), the others from the plan's per-task reviews:
- SBOM covers the host target only (`--target all`, M2).
- Check that every seeded cargo-packager tool exists after seeding (M3).
- A previous Windows install can satisfy the installed-file check on a developer machine (M5).
- `koma` reads arguments with `std::env::args`; switch to `args_os` when paths become arguments (M6).
- PowerShell paths break on a user name with an apostrophe (M7).
- Uncached release builds before the first public release (M8).
- `tools::seed` is unused outside tests (M9).
- DMG has no Applications link and the app is not stapled inside (M12).
- `koma.flatpak` has no version in its name (M14).
- sign-windows: add a test for an empty password with the other variables set, and keep the `io::ErrorKind` when signtool cannot start.
- check-identity parsing: unreadable files are reported as missing, `id:` is matched at line start, metainfo `<name>` is matched as text.
- cargo-packager is compiled on a cache miss.
- PFX and signtool paths are passed through `GITHUB_ENV` (paths, not secrets).
- release-check reports every git failure as "not on origin/main".
- The notarytool submission id is parsed with sed.
- Weak negative assertion in `empty_signing_identity_signs_ad_hoc`.
- `System::remove_dir_all` no longer removes files (callers pass folders).

Plan 1a (from the plan's reviews; merged in [PR #2](https://github.com/adhupraba/koma/pull/2)):
- Exclusion-glob matchers disagree on a trailing `dir/**`.
- Heading-slug edge cases (`_emphasis_`, entities, closing hashes, image alt text).
- Checkout `persist-credentials` in ci.yml.
- Spec wording "list ≡ exclusion regex".
- Tool versions in CONTRIBUTING are not pinned.

## How to update this file
- Update it in the same pull request as the change it describes.
- Keep "Now" and "Next action" current.
- "In flight" lists open pull requests and the active plan with its task number.
- Remove a deferred finding when it is fixed.
- Inside a plan, each task's commit ticks that task's checkboxes in the plan file, so the plan plus `git log` show the resume task. The git-ignored `.superpowers/` ledgers are local scratch, not the record.
