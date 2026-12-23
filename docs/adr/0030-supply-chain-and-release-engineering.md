# ADR-0030: Supply chain and release engineering

- **Status:** Accepted · superseded in part by [ADR-0058](0058-duplicate-versions-listed-on-demand.md) (duplicate versions
  are no longer reported by the gate)
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)
- **Related:** [ADR-0010](0010-licensing-policy.md), [ADR-0011](0011-trunk-based-development.md), [ADR-0023](0023-release-signing-readiness.md), [ADR-0026](0026-security-model.md), [ADR-0032](0032-ffmpeg-build-and-shipping.md)

## Context
Koma ships binaries that bundle hundreds of crates and several C/C++ libraries, and Skia's build script downloads
prebuilt binaries. Versioning, changelog, CI layout, dependency updates, SBOMs and provenance were undefined.

## Decision
- **Toolchain.** Pinned in `rust-toolchain.toml`; the minimum supported Rust version is the pinned toolchain.
  Slint 1.19.1 declares `rust-version = "1.95"` (`slint-1.19.1/Cargo.toml:14`). The toolchain is bumped
  deliberately, together with Slint and wgpu upgrades.
- **`deny.toml` policy.** Licences per [ADR-0010](0010-licensing-policy.md); RustSec advisories denied, an ignore
  needs a written reason and an expiry date; crates only from crates.io (a git dependency needs an ADR); wildcard
  versions and yanked crates denied; duplicate versions reported.
- **Scheduled checks.** Advisories daily: a new advisory opens an issue and is fixed or ignored with a reason
  within 7 days **[Call]**. C/C++ advisories weekly ([ADR-0026](0026-security-model.md)). Full mutation run,
  fuzzing and nightly branch coverage run on schedules, outside the commit gate.
- **Dependency updates.** Dependabot for Cargo and GitHub Actions, weekly and grouped **[Call]**; every update
  passes the full gate. Slint, wgpu, Skia and FFmpeg are upgraded by hand (tilde pin, ADR-0003; ADR-0032).
- **GitHub Actions.** Third-party actions pinned by full commit SHA; workflow tokens default to
  `contents: read`; release jobs get only the permissions they need; signing and API-key secrets live in a
  protected `release` environment that requires the owner's approval.
- **CI pipeline.** Every change runs `cargo xtask ci` on Linux, Windows and macOS hosted runners; arm64 builds run
  their tests on hosted arm64 runners where GitHub offers them for public repositories (per GitHub's runner
  reference, cited in the 2026-12-01 review) **[Verify]** per OS. FFmpeg and dav1d builds are cached by version
  and configure hash. Coverage is enforced per OS for the code compiled on that OS. Target: under 30 minutes per
  run **[Call]**.
- **Reproducible inputs.** `Cargo.lock`, the pinned toolchain, and FFmpeg, dav1d and Skia sources or binaries
  pinned by version and SHA-256. Release builds do not use Skia's unpinned binary download; how to pin or build
  Skia from source is **[Verify]** when packaging starts.
- **Release artefacts.** Built only by CI from a version tag on `main`. Each release publishes `SHA256SUMS`, a
  CycloneDX SBOM (Rust crates plus hand-maintained entries for FFmpeg, dav1d, libass, FreeType, HarfBuzz, FriBidi,
  fontconfig, SQLite and Skia; tool **[Verify]**), the FFmpeg source and configure flags
  ([ADR-0032](0032-ffmpeg-build-and-shipping.md)), and GitHub artifact attestations made with `actions/attest` and
  checkable with `gh attestation verify` (GitHub Docs, checked 2026-12-01).
- **Versioning.** SemVer, `0.MINOR.PATCH` until 1.0 **[Call]**; the single source is `[workspace.package] version`
  in the root `Cargo.toml`, read by packaging and the About screen; tags are `vX.Y.Z`.
- **Changelog.** `CHANGELOG.md`, created at the first release, drafted from Conventional Commits and edited by
  hand; release notes say when a release migrates the database ([ADR-0027](0027-data-lifecycle.md)).
- **Channels and fixes.** Stable releases on GitHub Releases; CI artefacts from `main` are for testing and are
  not published as releases **[Call]**. Fixes go forward on `main` and ship as a patch release. Only if `main`
  already holds unreleased schema changes does a short-lived release branch start from the last tag.
- **Store channels** (Flathub, winget, Homebrew) and the Windows installer type are decided with packaging in
  phase 1 **[Verify]** against `cargo-packager`.
- **Release definition of done.** All gates green on all OSes, the hardware matrix pass for the release, notices
  and attributions complete, SBOM, checksums and attestations published, changelog written, the
  [signing runbook](../release/signing.md) applied when its secrets exist.

## Consequences
- Anyone can check what a release contains and that CI built it.
- Upstream advisories can turn `main` red without a code change; the 7-day rule handles that.

## Alternatives considered
- **Renovate instead of Dependabot:** equally possible; Dependabot needs no extra app **[Call]**.
- **Release branches for every release:** extra work with no benefit while fixes go forward on `main`.
