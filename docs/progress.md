# Progress

Where work stands and where to pick up. Read this first; update it in every pull request.

Last updated: 2026-12-10

## Now
- Phase 1 step 3a (the FFmpeg build) is in progress on pull request #14: `cargo xtask ffmpeg build` and `ffmpeg env`, the gate refusing a stale build, and the CI steps. The `koma-ffmpeg` crate moved out of this pull request (its macOS mutation run exceeded the 10-minute budget) and is the next pull request. The whole-branch review fixes (whitespace paths, the macOS dav1d install name, cleaning cached bindings) are in; the cold Windows build under `Enter-VsDevShell` and the macOS `otool -L` check have not run in CI yet.
- Phase 1 step 1 (workspace, gates, CI, packaging, releases) is done since 2026-12-06: [plan 1a](superpowers/plans/2026-12-03-phase1-step1a-workspace-gates-ci.md) and [plan 1b](superpowers/plans/2026-12-06-phase1-step1b-packaging-release.md); see [roadmap, phase 1 step 1](roadmap.md#phase-1--core-player-and-library-local--smb).
- The Linux parts of spikes S1 and S2 are done. [ADR-0003](adr/0003-slint-ui-with-skia-wgpu.md) and [ADR-0025](adr/0025-video-and-ui-composition.md) (phase 1) are accepted; [ADR-0005](adr/0005-zero-copy-hw-decode-into-wgpu.md) waits for the Windows and macOS parts of S1.
- The Linux part of spike S4 (audio) is done since 2026-12-07: [ADR-0037](adr/0037-linux-audio-output-and-iec61937-packer.md) picks `cpal`'s PulseAudio host with a fixed buffer for Linux and records a spike packer that matched FFmpeg's `spdif` muxer byte for byte on the tested streams.
- Phase 1 step 2 (`koma-core` playback types) is done since 2026-12-07: [spec](superpowers/specs/2026-12-07-koma-core-playback-types-design.md), [plan](superpowers/plans/2026-12-07-phase1-step2-koma-core.md), [crate README](../crates/koma-core/README.md). `koma-core` holds media time, source paths, the Playable and the `RandomAccess` byte-stream contract; later steps add their own types to it.
- The Windows and macOS parts of spikes S1 and S4 are deferred since 2026-12-09 and have not been run: the owner has no access to the Windows PC or the MacBook Air for now. Phase 1 continues on Linux in the meantime (see Next action).

## Next action
Merge pull request #14 (the FFmpeg build) once its CI is green on all three OSes, in particular the cold Windows
build and the macOS link check. Then the next pull request is the `koma-ffmpeg` crate (Task 5 of the
[step 3a plan](superpowers/plans/2026-12-09-phase1-step3a-ffmpeg-build.md): a version and licence check over
`ffmpeg-sys-next`), followed by step 3b. Phase 1 step 3 ([ADR-0032](adr/0032-ffmpeg-build-and-shipping.md)) also adds the local-file `RandomAccess` as the first module of
`koma-sources` (spec of step 2). Until the Windows and macOS parts of S1 and S4 have run
([session plan](superpowers/plans/2026-12-07-spikes-s1-s4-windows-macos.md)), ADR-0005 stays Proposed, no step builds
the Windows or macOS hardware-decode hand-off, and step 4 leaves Windows and macOS multichannel output open. The
hand-off contract and the Linux paths may be built as ADR-0005 proposes, since its Linux part met the go criterion;
Windows and macOS use its software-decode upload meanwhile. If their spike parts change the contract, `koma-ffmpeg`,
`koma-player` and `koma-render` follow. Spike S6 (SMB) comes before step 10.

## In flight
Pull request #14: the FFmpeg build, [plan for step 3a](superpowers/plans/2026-12-09-phase1-step3a-ffmpeg-build.md) Tasks 1 to 4 and Task 6 Steps 1 to 4 are done and the review fixes are applied; Task 6 Step 5 (CI green on all three OSes) is still open. Task 5 (the `koma-ffmpeg` crate with a version check) is the next pull request.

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
- Run the Windows and macOS parts of spikes S1 and S4 on the owner's machines ([session plan](superpowers/plans/2026-12-07-spikes-s1-s4-windows-macos.md)):
  deferred by the owner on 2026-12-09 until they have access to the machines again. They come before ADR-0005 is
  accepted, before the Windows and macOS hardware-decode paths are built and before Windows and macOS multichannel
  output is settled in `koma-audio`.

## Deferred findings
Phase 1 step 3a (whole-branch review, 2026-12-10):
- `koma-ffmpeg` (next pull request): comment or `u32::try_from` for the `unsigned_abs()` on the version constants; name libclang in CONTRIBUTING (Linux `libclang-dev`; Windows LLVM with `LIBCLANG_PATH`; macOS the Xcode command line tools, **[Verify]**) and in the crate README, because `ffmpeg-sys-next` runs bindgen.
- Add a Windows post-install check that `lib/avcodec.lib` exists (`link_check` is `None` on Windows).
- A UNC workspace path becomes `\\server\share\...` and `msys_path` cannot convert it; unsupported, could be refused next to the whitespace check.
- Style and wording: vague "not a small number" pin message; no empty check on `dav1d.options`; `words(&["-S"])` and `step()` against literals; curl hint wording; MSYS2 probes run before `MSYSTEM` is set; `map(String::as_str)` duplication; the separator is inferred from the root; `normalize` drops `..` above the root; dead `Err` channel in `build`; magic command counts in the gates tests; the dev shell is entered on a CI cache hit; `vswhere` without `-products` or `-requires`.

Phase 1 step 2, from the [final whole-branch review on PR #11](https://github.com/adhupraba/koma/pull/11#issuecomment-7464444586):
- `Debug` of `VPath`, and of `Segment`, `Chapter`, `Track` and `Playable` through it, prints paths and titles; log them
  only through ADR-0028's `Redacted` wrapper once it exists.
- The time-base round-trip property draws denominators from 1 000 only; bound the ticks per base to bring back 1/1,
  1/25 and 1/30. Its regression file keeps a seed of the abandoned strategy.
- Step 3: the Windows local source must join a `VPath` component by component and reject drive prefixes (`C:`),
  alternate data streams (`a.mkv:s`), device names (`CON`) and components ending in a dot or space; `VPath` accepts
  them by design.
- Step 3: check for FFmpeg's `AV_NOPTS_VALUE` before `MediaTime::from_ticks`.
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
