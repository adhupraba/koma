# Owner requirements and decisions

> Source of truth for **what the project owner asked for**, captured from the founding design conversation
> (2026-11-30 → 2026-12-01). Statements are paraphrased closely; direct quotes are marked. Items marked
> **(Claude proposal, not objected)** were proposed by Claude and the owner proceeded without objecting.
> Exact original wording that names third-party products, plus reference-material locations, is kept in the
> git-ignored `docs/private/` folder on the owner's machines.

## 1. Product vision
- A desktop video player for **Windows, macOS and Linux** with the look, feel and feature set of the best
  premium media players — defined for Koma in the [UI spec](../design/ui-spec.md) — with **Koma's own colour
  scheme, fonts, icons and branding**.
- Open source under the **MIT license**. Goal (owner, paraphrased): become the go-to open-source, high-quality,
  best-looking video player on the market.
- The **full premium feature set** (including features usually sold as paid upgrades) is in scope, free for
  everyone — no paywall/upgrade UI.
- Top priorities, in the owner's words: "top quality playback, u[i], ux, animations and transitions are top
  priority as always for me".

## 2. Technology
- Original ask: "PURE RUST is mandatory for best performance possible".
- After discussion the owner accepted **Rust-first**: FFI is allowed, **but** "if you are using FFI please make
  sure that we get the absolute best performance possible" and "having support for all codecs is very
  important".
- UI framework: **Slint**, on the condition that it delivers high-quality UI, best anti-aliasing, good
  transitions and animations, and the best possible fps — "preferably 120+ fps".
- Follow best Rust practices.

## 3. Features explicitly requested
- Metadata, artwork and ratings integrations with third-party services.
- "best library management".
- Fluid UI and animations.
- Subtitle support: local **and** integrated downloadable.
- Must-have integrations: **ratings, metadata, artwork, subtitles**.
- **Trakt**: deprioritised — "we can integrate Trakt later".
- **All input models from day one** (mouse, keyboard, gamepad, remote, touch/trackpad), using the **desktop
  layout**; a separate TV-mode layout only "later on if needed".

## 4. Scope cuts and deferrals (owner decisions)
- **DVD**: skip entirely.
- **Blu-ray** (folder/ISO): not now, but addable later "without any friction or lots of refactoring".
- **TV-mode (10-foot) layout**: later, if needed.
- **Trakt**: later.

## 5. Engineering process
- Claude does **the complete development**.
- **Modular**: "build pieces and integrate them together".
- **Testing**: "each and every piece of code to be unit testable with 100% functional coverage from the get
  go. not just line coverage for the sake of it." Genuinely untestable/unreachable code may be excluded — "but
  don't misuse this".
- **Guardrails** in `AGENTS.md` and `CLAUDE.md`, including crisp, concise commit messages (max 4–5 short
  bullets, no verbose jargon).
- **Don't over-engineer**: complex logic only when required; otherwise as simple as possible — without
  sacrificing output quality.
- **Centralised, reusable theme/design store**; swapping the colour scheme later must be easy. Approach
  delegated to Claude.
- **Knowledge base**: architecture, ADRs, docs — so any human or AI agent can pick up work without reading the
  whole codebase.
- **Git**: trunk-based development on `main`; "each commit should be production ready. the quality must be
  maintained at high standards."
- **Name**: **Koma** (コマ, Japanese for a single film frame; `koma` was free on crates.io on 2026-12-01).
- **No hallucination; capture everything; review all docs with another agent** (owner instruction).
- **Legal caution** (owner concern, 2026-12-01): public docs don't name or reference other commercial products
  as design sources, and don't contain the owner's local paths.

## 6. Development environment and CI (owner decision, 2026-12-01)
- Local build and testing: the owner switches between **Windows 11, Ubuntu and macOS** machines, so development
  and real-hardware testing can happen on each OS.
- CI: **GitHub-hosted runners** (no self-hosted runners).

## 6a. Hosting, identity and signing (owner decisions, 2026-12-01)
- Repository **github.com/adhupraba/koma**, public from the start, on the owner's **personal GitHub account** for now; organisation later "when the need arises".
- The owner's e-mail may appear in commit **metadata**; it must not be written in commit **messages**.
- Apple and Windows **code signing at release time**, with "no to less friction".

## 7. Third-party API keys (owner question and answer)
Keys are **not committed**. Official release builds get project keys injected at build time from CI secrets;
source builders supply their own; every user can override every key in Settings. Ratings via MDBList use the
**user's own** MDBList account. The owner confirmed this mixed model on 2026-12-01. Details: [third-party services](../integrations/third-party-services.md).

## 8. Owner's test hardware
| Machine | Notes |
|---|---|
| Ubuntu laptop (x86_64) — primary dev box | NVIDIA RTX 4060 Max-Q/Mobile (AD107M) + AMD Phoenix1 iGPU; Wayland. Internal panel (eDP) driven by the **AMD iGPU**; HDMI by the **NVIDIA GPU** (sysfs, 2026-12-01). XWayland reported 3840x2400@164.99 Hz for the internal panel (physical resolution not verified). |
| External monitor | Samsung **Odyssey G40B** over HDMI (NVIDIA). EDID (2026-12-01): native **1920x1080**, timings at 60, 120 and 239.76 Hz; **HDR10 (SMPTE ST 2084)**, BT.2020, desired max luminance ≈ 400 cd/m². |
| Windows 11 PC (x86_64) | Available for local development and testing. |
| MacBook Air M5 (2026, Apple Silicon) | Available for local development and testing. Display capabilities (XDR/EDR headroom, refresh rate) **[Verify]**. |
| Windows on ARM | **Not available.** |
| AV receiver / Dolby Atmos soundbar | **Not available.** |

## 9. Reference material
Owner-provided reference captures and sample media exist **only on the owner's machines**. Their locations
and analysis are in the git-ignored `docs/private/` folder. Third-party screenshots, artwork and the owner's
media file names are never committed. The resulting Koma design is in the [UI spec](../design/ui-spec.md);
sample-media *shapes* (synthetic names) are in [sample media](../testing/sample-media.md).

## 10. Claude proposals carried forward (not objected by owner)
- Zero telemetry; crash logs stay local.
- English first, localisation-ready (Fluent).
- Linux packaging: Flatpak + AppImage first, `.deb` later.
- Fonts/icons: Inter (OFL-1.1) and Phosphor (MIT) — Apple's SF Pro / SF Symbols are licensed for Apple
  platforms only.
- No upgrade/paywall UI; everything free.
- Offline downloads ("Synced") in scope; all source types in scope; MEGA late.
- Cross-device sync deferred.
- Advanced upscaling via FSR 1 (MIT); AI upscaling via an MIT-licensed CNN compute shader, later phase.
- Ambient mode as a render pass, mid phase.
- "Show in file manager" per OS.
- Platforms: tier 1 = Windows 11 x86_64, macOS (Apple Silicon) at the version the owner's MacBook Air runs,
  Linux x86_64; best effort = macOS 14–15, Windows 10, Windows arm64, Linux arm64; Intel Macs not targeted.
- Audio passthrough implemented and spec-tested but labelled **experimental** until verified on real hardware
  (owner has no receiver).
