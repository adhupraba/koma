# Owner requirements and decisions

> Source of truth for **what the project owner asked for**, captured from the founding design conversation
> (2026-11-30 → 2026-12-01). Statements are paraphrased closely; direct quotes are marked. Items marked
> **(Claude proposal, not objected)** were proposed by Claude and the owner proceeded without objecting.
> Exact original wording that names third-party products, plus reference-material locations, is kept in the
> git-ignored `docs/private/` folder on the owner's machines.

## 1. Product vision
- A desktop video player for **Windows, macOS and Linux** with the look, feel and feature set of the best
  premium media players — defined for Koma in the [design source](../design/README.md) — with **Koma's own colour
  scheme, fonts, icons and branding**.
- **Design locked (owner, 2026-12-01):** the **Marquee** direction, with the page colour taken from artwork:
  "i love the design. we can lock this design" ([ADR-0024](../adr/0024-marquee-visual-design.md)).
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
- **Decision (owner, 2026-12-01, after the Slint capability review):** "we'll proceed with rust and Slint itself" —
  no framework switch — and a spike of "the hdr video bottom sheet and glass panel top sheet", including its
  performance. The approach recorded from that decision ([ADR-0025](../adr/0025-video-and-ui-composition.md), spike S7):
  **two layers**, Koma's own video layer under a transparent Slint window that draws the controls, with **fake
  glass** over video (a blurred 48 × 24 copy of the current frame behind each panel).
- **Decision (owner, 2026-12-03, after the Linux part of S7):** start development without HDR output. Phase 1
  draws the video inside the Slint window (SDR output, HDR content tone-mapped, real blur over video); HDR output
  and its composition (two layers or a Koma-owned swap chain) are decided in phase 2. Glass over video may then
  differ between SDR and HDR; revisited in phase 2.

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
  maintained at high standards." Changes reach `main` through short-lived pull requests with the gate required
  on Linux, Windows and macOS (owner decision 2026-12-03, §11). **Current state (2026-12-31):** macOS is off in
  pull-request CI since 2026-12-23 (owner request; release builds still run on macOS), and arm64 Linux and Windows
  gates and packages were added on 2026-12-31 ([ADR-0077](../adr/0077-linux-and-windows-arm64-support.md)); the
  committed `.github/rulesets/main-protection.json` and the live `main protection` ruleset (id 28830149, updated
  2026-12-31) list the same 11 checks (four gate, two x86_64 mutants, four package, `flatpak`;
  [docs/progress.md](../progress.md)).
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
| Windows on ARM | **Not available** (CI-only coverage: arm64 build, tests and package, no hardware validation; [ADR-0077](../adr/0077-linux-and-windows-arm64-support.md)). |
| Linux on arm64 | **Not available** (CI-only coverage as for Windows on ARM). |
| AV receiver / Dolby Atmos soundbar | **Not available.** |

## 9. Reference material
Owner-provided reference captures and sample media exist **only on the owner's machines**. Their locations
and analysis are in the git-ignored `docs/private/` folder. Third-party screenshots, artwork and the owner's
media file names are never committed. The resulting Koma design is in the [design source](../design/README.md);
sample-media *shapes* (synthetic names) are in [sample media](../testing/sample-media.md).

## 10. Claude proposals carried forward (not objected by owner)
- Zero telemetry; crash logs stay local.
- English first, localisation-ready (Fluent).
- Linux packaging: Flatpak + AppImage first, `.deb` later.
- Fonts/icons: Big Shoulders Display and Instrument Sans (OFL-1.1, chosen with the Marquee design; Inter
  before that) and Phosphor (MIT) — Apple's SF Pro / SF Symbols are licensed for Apple platforms only.
- No upgrade/paywall UI; everything free.
- Offline downloads ("Synced") in scope; all source types in scope; MEGA late.
- Cross-device sync deferred.
- Advanced upscaling via FSR 1 (MIT); AI upscaling via an MIT-licensed CNN compute shader, later phase.
- Ambient mode as a render pass, mid phase.
- "Show in file manager" per OS.
- Platforms: tier 1 = Windows 11 x86_64, macOS (Apple Silicon) at the version the owner's MacBook Air runs,
  Linux x86_64; best effort = macOS 14–15, Windows 10, Windows arm64, Linux arm64 (Windows arm64 and Linux arm64
  are built, tested and packaged in CI on every pull request and release, with no mutation testing and without
  owner hardware; [ADR-0077](../adr/0077-linux-and-windows-arm64-support.md)); Intel Macs not targeted.
- Audio passthrough implemented and spec-tested but labelled **experimental** until verified on real hardware
  (owner has no receiver).

## 11. Owner decisions of 2026-12-03
1. **Design approved:** "do all" in answer to Claude's proposals — the design doc (revision 3) and ADRs 0001–0032 are
   approved; the spike-gated ADR-0003, ADR-0005 and ADR-0025 are accepted when spikes S1 and S2 pass.
2. **Merge model:** short-lived pull requests merged the same day, with `cargo xtask ci` required on Linux, Windows
   and macOS before merge, rulesets on `main`, and CODEOWNERS review for `unsafe` modules, CI, licence and
   security files (disabled since 2026-12-06, ADR-0036). Still trunk-based ([ADR-0011](../adr/0011-trunk-based-development.md)).
   *Historical decision of 2026-12-03;* current state (2026-12-31): macOS is off in pull-request CI since
   2026-12-23 and Linux/Windows arm64 checks were added on 2026-12-31; see §5, [ADR-0077](../adr/0077-linux-and-windows-arm64-support.md)
   and [docs/progress.md](../progress.md).
3. **Slint licence:** keep Royalty-free 2.0; Koma is described as open-source (MIT) code with the binary terms
   stated ([ADR-0010](../adr/0010-licensing-policy.md#binaries-under-slints-royalty-free-licence)).
4. **Start of implementation:** spikes S2 and S1 first, on Linux, as one throwaway program; phase 1 step 1
   (workspace, gates, CI) is built alongside while the Windows and macOS parts of the spikes wait for the owner's
   machines.
5. **Owner decisions of 2026-12-06:** The owner time-boxed the S2 fixes and directed that
   development start afterwards; the owner delegated the open decisions to Claude: the S2 outcome (ADR-0003, and ADR-0025 for
   phase 1), ADR-0033, plan 1b and ADR-0034, the withdrawn 120 Hz run, the glass-over-video check, the Windows signing
   provider and the app icon. This replaces item 1 for
   ADR-0003 and ADR-0025: they are accepted although spike S2's gate was not met on Linux, with the zero-miss bar
   moved to a phase 1 exit criterion ([ADR-0003](../adr/0003-slint-ui-with-skia-wgpu.md#decision)). ADR-0005 still
   waits for spike S1.
6. **Owner decision of 2026-12-07:** for spike S4 the owner told Claude to "do whatever else is required for this
   task", delegating its Linux outcome and ADR-0037 to Claude.
7. **Owner decision of 2026-12-09:** with no access to the Windows PC or the MacBook Air for now, the owner deferred
   the Windows and macOS parts of spikes S1 and S4 and directed that development continue; phase 1 goes on from step 3
   on Linux ([roadmap](../roadmap.md#phase-0--spikes)).
8. **Owner decisions of 2026-12-24:** a film or show with a clear file name appears in Films or Shows at once; Koma does not guess
   when it is not sure and lists the titles that need review; "Add to Watching" is dropped; one notice at the first start says that
   titles are looked up online; → and ← stop at the ends of a row; the scanner may be tried read-only on the owner's own folder,
   with no file name from it in the repository; ADR-0062 is accepted
   ([design doc §18](../superpowers/specs/2026-12-01-koma-design.md#18-resolved-owner-decisions)).
9. **Owner decision of 2026-12-31:** Linux arm64 and Windows arm64 get tests and packaging on every pull request and
   release, with mutation testing skipped on arm64; both stay best effort with no owner hardware
   ([ADR-0077](../adr/0077-linux-and-windows-arm64-support.md)).

## 12. Pending owner decisions (raised 2026-12-01)
Written as proposals with Claude's recommendation; nothing changes until the owner decides. None is needed before
phase 1 step 9: the 960 px minimum
window width versus Windows 11 snap zones ([ADR-0020](../adr/0020-window-chrome-and-resizing.md)); design additions
for the offline-mode setting (proposed in both since 2026-12-24) and "Export diagnostics…" (UI spec and mock-up first).
