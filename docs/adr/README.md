# Architecture Decision Records

Format and lifecycle: [ADR-0001](0001-record-architecture-decisions.md). Read this index before designing
anything. ADR-0024 was accepted on 2026-12-01. The owner approved the design on 2026-12-03, which accepted every
other ADR except the spike-gated ones (0003, 0005, 0025): those are accepted only when their spike passes.
On 2026-12-06 the owner delegated the open decisions to Claude: ADR-0003 and ADR-0025 (phase 1) were accepted after
spike S2 although its gate was not met, and ADR-0033, ADR-0034 and ADR-0035 were accepted. On the same day the owner approved ADR-0036, which
disables the required code-owner review while one person has write access. ADR-0005 waits for the Windows and macOS parts
of spike S1. On 2026-12-07 ADR-0037 recorded the Linux part of spike S4 (audio output and the IEC 61937 packer), accepted by
Claude with the owner's delegation.

| ADR | Title | Status |
|---|---|---|
| [0001](0001-record-architecture-decisions.md) | Record architecture decisions | Accepted |
| [0002](0002-rust-first-ffi-policy.md) | Rust-first with performance-critical FFI | Accepted |
| [0003](0003-slint-ui-with-skia-wgpu.md) | Slint UI with the Skia renderer on wgpu | Accepted (2026-12-06, although the S2 gate was not met; the zero-miss bar is an exit criterion of phase 1 step 11, on `koma-ui`) |
| [0004](0004-own-playback-engine-on-ffmpeg.md) | Own playback engine on FFmpeg demux/decode | Accepted |
| [0005](0005-zero-copy-hw-decode-into-wgpu.md) | Zero-copy hardware decode into wgpu (with the frame hand-off contract) | Proposed — accepted only if spike S1 passes (Linux part met 2026-12-06) |
| [0006](0006-sqlite-library-database.md) | SQLite for the library database | Accepted |
| [0007](0007-centralised-theme-tokens.md) | Centralised theme tokens as Slint globals | Accepted |
| [0008](0008-testing-and-coverage.md) | Testing: 100% functional coverage via coverage + mutation gates | Accepted (refined by 0045, 0061) |
| [0009](0009-api-keys.md) | Third-party API keys in an open-source app | Accepted |
| [0010](0010-licensing-policy.md) | Licensing and dependency policy | Accepted — binaries keep Slint's Royalty-free terms (owner, 2026-12-03); superseded in part by 0033 |
| [0011](0011-trunk-based-development.md) | Trunk-based development on main | Superseded by 0047 (2026-12-14); previously superseded in part by 0036 |
| [0012](0012-segment-based-playable-model.md) | Segment-based Playable model | Accepted |
| [0013](0013-input-model-and-focus.md) | All input methods, one focus engine, desktop layout | Accepted |
| [0014](0014-audio-output-and-passthrough.md) | Audio output and experimental passthrough | Accepted |
| [0015](0015-subtitle-stack.md) | Subtitle stack | Superseded by 0052 (2026-12-20) |
| [0016](0016-motion-system.md) | Motion system | Accepted |
| [0017](0017-fonts-and-icons.md) | Fonts and icons | Accepted |
| [0018](0018-no-telemetry.md) | No telemetry | Accepted |
| [0019](0019-workspace-and-crate-boundaries.md) | Workspace layout and crate boundaries | Accepted; superseded in part by 0075 (2026-12-30); refined by 0046, 0049 |
| [0020](0020-window-chrome-and-resizing.md) | Window chrome and resizing | Accepted |
| [0021](0021-media-server-libraries.md) | Media servers as library providers | Accepted |
| [0022](0022-spikes-outside-the-gated-workspace.md) | Spikes outside the gated workspace | Accepted |
| [0023](0023-release-signing-readiness.md) | Release signing readiness | Accepted; superseded in part by 0035 (Windows signing) |
| [0024](0024-marquee-visual-design.md) | Marquee visual design | Accepted (owner, 2026-12-01); glass over video is rendered per 0025 |
| [0025](0025-video-and-ui-composition.md) | Video and UI composition (one layer in phase 1; HDR output in phase 2) | Accepted for phase 1 (2026-12-06); HDR output is decided in phase 2 by a superseding ADR (S7 or S8) |
| [0026](0026-security-model.md) | Security model | Accepted; superseded in part by 0052 (2026-12-20) |
| [0027](0027-data-lifecycle.md) | Data lifecycle | Accepted; superseded in part by 0066 (2026-12-28) and 0073 (2026-12-29) |
| [0028](0028-diagnostics-without-telemetry.md) | Diagnostics without telemetry | Accepted |
| [0029](0029-network-tls-and-credentials.md) | Network, TLS and credentials | Accepted |
| [0030](0030-supply-chain-and-release-engineering.md) | Supply chain and release engineering | Accepted (superseded in part by 0058, 2026-12-23) |
| [0031](0031-concurrency-and-lifecycle.md) | Concurrency and lifecycle | Accepted; superseded in part by 0066 (2026-12-28) |
| [0032](0032-ffmpeg-build-and-shipping.md) | FFmpeg build and shipping | Superseded by 0038 (2026-12-10) |
| [0033](0033-ffmpeg-raw-bindings.md) | FFmpeg raw bindings crate | Accepted (2026-12-06) |
| [0034](0034-packaging-and-installers.md) | Packaging and installers | Accepted (2026-12-06, with plan 1b); superseded in part by 0044 (Flatpak trigger) |
| [0035](0035-windows-signing-provider.md) | Windows signing provider | Accepted (2026-12-06) |
| [0036](0036-review-requirement-with-one-maintainer.md) | Review requirement with one maintainer | Accepted (owner, 2026-12-06) |
| [0037](0037-linux-audio-output-and-iec61937-packer.md) | Linux audio output and the IEC 61937 packer (spike S4, Linux part); refines 0014 | Accepted for Linux (2026-12-07); the Windows and macOS parts of S4 are not yet run |
| [0038](0038-ffmpeg-build-adds-libswresample.md) | FFmpeg build adds libswresample (DSD and Opus decoding); supersedes 0032 | Accepted (owner, 2026-12-10) |
| [0039](0039-ncsa-for-the-fuzz-crate.md) | NCSA for the fuzz crate (`libfuzzer-sys`, never shipped) | Accepted (2026-12-11) |
| [0040](0040-pcm-audio-pipeline.md) | PCM audio pipeline: own tempo stage, `rubato` and `rtrb` | Accepted (2026-12-12) |
| [0041](0041-mutation-gate-shards.md) | Mutation gate split in two shards in CI; refines 0008 and 0030 | Accepted (owner, 2026-12-13); superseded in part by 0050 (2026-12-17) and 0067 (2026-12-28) |
| [0042](0042-mutation-tests-with-nextest.md) | Mutants' tests run with cargo-nextest, stopping at the first failure; refines 0008 | Accepted (owner, 2026-12-13); superseded in part by [0053](0053-cargo-test-for-fast-mutation-suites.md) (2026-12-21); superseded in part by [0054](0054-cargo-test-with-fail-fast-for-every-mutant.md) (2026-12-23) |
| [0043](0043-mutation-gate-checks-unviable-builds.md) | The mutation gate fails when a mutant did not build for another reason than rustc; refines 0008 | Accepted (owner, 2026-12-13) |
| [0044](0044-flatpak-check-on-every-pull-request.md) | The Flatpak check runs on every pull request and is required; supersedes part of 0034 | Accepted (owner, 2026-12-13) |
| [0045](0045-gpu-code-tested-against-a-reference.md) | GPU code is tested against an `f64` reference and counts toward coverage; refines 0008 | Accepted (2026-12-13) |
| [0046](0046-development-viewer-crate.md) | A development viewer crate, `koma-viewer`, until step 11; refines 0019 | Accepted (2026-12-13) |
| [0047](0047-pr-branch-workflow.md) | Pull-request branch workflow; supersedes 0011 | Accepted (2026-12-14) |
| [0048](0048-bsl-1-0-for-windows-clipboard-deps.md) | Boost Software License 1.0 for Slint's Windows clipboard crates; refines 0010 | Accepted (2026-12-14) |
| [0049](0049-unforgeable-hardware-tokens-in-core.md) | Unforgeable hardware tokens in `koma-core` and shared GPU setup in `koma-render`; refines 0019 | Accepted (2026-12-15) |
| [0050](0050-mutation-budget-900-s-and-in-place-ci.md) | Mutation gate budget of 900 s and in-place CI mutation runs; supersedes 0041 in part | Accepted (owner, 2026-12-17); superseded in part by 0067 (2026-12-28) |
| [0051](0051-slint-backdrop-blur-in-encoded-srgb.md) | Slint backdrop blur in encoded sRGB on UNORM window surfaces | Accepted (2026-12-20, owner delegation 2026-12-20) |
| [0052](0052-subtitles-rendered-through-libass.md) | Subtitles rendered through libass | Accepted (2026-12-20, owner approval 2026-12-20) |
| [0053](0053-cargo-test-for-fast-mutation-suites.md) | cargo test for fast crates in the mutation gate; supersedes 0042 in part | Accepted (2026-12-21, owner request 2026-12-21); superseded in part by [0054](0054-cargo-test-with-fail-fast-for-every-mutant.md) (2026-12-23) |
| [0054](0054-cargo-test-with-fail-fast-for-every-mutant.md) | cargo test with fail-fast for every mutant; supersedes 0042 and 0053 in part | Accepted (2026-12-23, owner approval of the merge) |
| [0055](0055-shared-test-build.md) | Test builds share dependency features (`koma-features`) and use lighter profiles | Accepted (2026-12-23, owner approval of the merge) |
| [0056](0056-mutated-module-tests-first.md) | The mutation gate runs the mutated module's tests first; builds on 0054 | Accepted (2026-12-23, owner approval to merge CI work) |
| [0057](0057-one-test-device-from-open-device.md) | GPU tests take their device from `open_device`; supersedes 0045 in part | Accepted (2026-12-23, approval to merge completed work) |
| [0058](0058-duplicate-versions-listed-on-demand.md) | Duplicate crate versions are listed on demand; supersedes 0030 in part | Accepted (2026-12-23, owner request to remove the warnings) |
| [0059](0059-unsafe-in-generated-slint-code.md) | Unsafe code in generated Slint modules; refines 0019, 0046 and 0049 | Accepted (2026-12-23, owner approval) |
| [0060](0060-grids-create-their-own-cells.md) | Grids create their own cells instead of a `ListView` of rows | Accepted (2026-12-23) |
| [0061](0061-mutants-of-other-systems-left-out.md) | Mutants of code for other systems are left out; refines 0008 | Accepted (2026-12-23) |
| [0062](0062-item-keys-and-file-identity.md) | Item keys and file identity; refines 0027 | Accepted; refined by 0073 (2026-12-29) |
| [0063](0063-watch-history-follows-the-content.md) | Watch history follows the content and stays with removed sources; refines 0027 and 0062 | Accepted; superseded in part by 0070 (2026-12-29) and 0073 (2026-12-29) |
| [0064](0064-bsl-1-0-for-xxhash-rust.md) | Boost Software License 1.0 for `xxhash-rust` (`notify 9.0.1`); refines 0010 | Accepted (2026-12-24) |
| [0065](0065-ureq-rustls-and-ring-for-koma-net.md) | `ureq`, `rustls` with `ring`, and `webpki-root-certs` exception for `koma-net`; refines 0010 and 0029 | Accepted (2026-12-25) |
| [0066](0066-named-threads-instead-of-tokio.md) | Named threads and channels instead of Tokio, and the shutdown order; supersedes 0027 and 0031 in part | Accepted (2026-12-28, Claude under the owner's delegation); superseded in part by 0072 (2026-12-29) and 0074 (2026-12-30) |
| [0067](0067-weekly-mutation-run-in-six-shards.md) | Weekly mutation run in six shards; supersedes 0041 and 0050 in part | Accepted (Claude, delegated by the owner, 2026-12-28) |
| [0068](0068-koma-patch-bounding-libass-memory.md) | A patch of Koma's own bounds the memory libass takes; refines 0052 | Proposed (2026-12-28) |
| [0069](0069-local-windows-and-macos-checks.md) | Local Windows and macOS checks with Wine and `cargo-zigbuild` | Accepted (owner, 2026-12-28) |
| [0070](0070-the-files-own-details-as-a-choice.md) | The file's own details are a choice; supersedes 0063 in part, refines 0062 | Accepted (2026-12-29, Claude under the owner's delegation) |
| [0071](0071-details-and-pictures-kept-for-180-days.md) | Details and pictures of other services are kept for at most 180 days; refines 0027 and 0029 | Accepted (2026-12-29, Claude under the owner's delegation) |
| [0072](0072-a-late-artwork-worker-does-not-keep-the-databases-open.md) | A late artwork worker does not keep the databases open; supersedes 0066 in part | Accepted (2026-12-29, Claude under the owner's delegation); extended by 0074 (2026-12-30) |
| [0073](0073-keep-user-history-until-removed.md) | Keep user history until the user removes it; supersedes 0027 and 0063 in part, refines 0062 | Accepted (2026-12-29, Claude under the owner's delegation) |
| [0074](0074-late-watch-threads-do-not-keep-the-databases-open.md) | Late watch threads do not keep the databases open; supersedes 0066 in part, extends 0072 | Accepted (2026-12-30, Claude under the owner's delegation) |
| [0075](0075-interface-logic-without-slint.md) | Interface logic without Slint in a crate of its own, `koma-ui-model`; supersedes 0019 in part | Accepted (2026-12-30, Claude under the owner's delegation) |
| [0076](0076-fair-mutex-for-library-db-writer.md) | Fair mutex for the `library.db` writer; refines 0027 and 0066 | Accepted (2026-12-30, Claude under the owner's delegation) |
| [0077](0077-linux-and-windows-arm64-support.md) | Linux and Windows arm64 builds, tests and packages | Accepted (2026-12-31, owner decision 2026-12-31; details under the owner's delegation) |
| [0078](0078-local-mutation-runs-write-less.md) | Local mutation runs build without debug information; refines 0050 and 0069 | Accepted (2027-01-02, Claude under the owner's delegation) |
