# Architecture Decision Records

Format and lifecycle: [ADR-0001](0001-record-architecture-decisions.md). Read this index before designing
anything. ADR-0024 is Accepted; every other ADR is **Proposed** until the owner's approval pass. Spike-gated ADRs
are accepted only when their spike passes. Two ADRs contain proposals marked **owner decision pending**.

| ADR | Title | Status |
|---|---|---|
| [0001](0001-record-architecture-decisions.md) | Record architecture decisions | Proposed |
| [0002](0002-rust-first-ffi-policy.md) | Rust-first with performance-critical FFI | Proposed |
| [0003](0003-slint-ui-with-skia-wgpu.md) | Slint UI with the Skia renderer on wgpu | Proposed — accepted only if spike S2 passes; licence consequence pending (see 0010) |
| [0004](0004-own-playback-engine-on-ffmpeg.md) | Own playback engine on FFmpeg demux/decode | Proposed |
| [0005](0005-zero-copy-hw-decode-into-wgpu.md) | Zero-copy hardware decode into wgpu (with the frame hand-off contract) | Proposed — accepted only if spike S1 passes |
| [0006](0006-sqlite-library-database.md) | SQLite for the library database | Proposed |
| [0007](0007-centralised-theme-tokens.md) | Centralised theme tokens as Slint globals | Proposed |
| [0008](0008-testing-and-coverage.md) | Testing: 100% functional coverage via coverage + mutation gates | Proposed |
| [0009](0009-api-keys.md) | Third-party API keys in an open-source app | Proposed |
| [0010](0010-licensing-policy.md) | Licensing and dependency policy | Proposed — Slint licence consequence: **owner decision pending** |
| [0011](0011-trunk-based-development.md) | Trunk-based development on main | Proposed — merge model: **owner decision pending** |
| [0012](0012-segment-based-playable-model.md) | Segment-based Playable model | Proposed |
| [0013](0013-input-model-and-focus.md) | All input methods, one focus engine, desktop layout | Proposed |
| [0014](0014-audio-output-and-passthrough.md) | Audio output and experimental passthrough | Proposed |
| [0015](0015-subtitle-stack.md) | Subtitle stack | Proposed |
| [0016](0016-motion-system.md) | Motion system | Proposed |
| [0017](0017-fonts-and-icons.md) | Fonts and icons | Proposed |
| [0018](0018-no-telemetry.md) | No telemetry | Proposed |
| [0019](0019-workspace-and-crate-boundaries.md) | Workspace layout and crate boundaries | Proposed |
| [0020](0020-window-chrome-and-resizing.md) | Window chrome and resizing | Proposed |
| [0021](0021-media-server-libraries.md) | Media servers as library providers | Proposed |
| [0022](0022-spikes-outside-the-gated-workspace.md) | Spikes outside the gated workspace | Proposed |
| [0023](0023-release-signing-readiness.md) | Release signing readiness | Proposed |
| [0024](0024-marquee-visual-design.md) | Marquee visual design | Accepted (owner, 2026-12-01); glass over video is rendered per 0025 |
| [0025](0025-video-and-ui-composition.md) | Video and UI composition (one layer in phase 1; HDR output in phase 2) | Proposed — phase 1 accepted only if spike S2 passes; HDR output decided in phase 2 (S7 or S8) |
| [0026](0026-security-model.md) | Security model | Proposed |
| [0027](0027-data-lifecycle.md) | Data lifecycle | Proposed |
| [0028](0028-diagnostics-without-telemetry.md) | Diagnostics without telemetry | Proposed |
| [0029](0029-network-tls-and-credentials.md) | Network, TLS and credentials | Proposed |
| [0030](0030-supply-chain-and-release-engineering.md) | Supply chain and release engineering | Proposed |
| [0031](0031-concurrency-and-lifecycle.md) | Concurrency and lifecycle | Proposed |
| [0032](0032-ffmpeg-build-and-shipping.md) | FFmpeg build and shipping | Proposed |
