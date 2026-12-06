# ADR-0023: Release signing readiness

- **Status:** Accepted; superseded in part by [ADR-0035](0035-windows-signing-provider.md) (Windows signing)
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
The owner wants Apple and Windows code signing done at release time, with little or no friction. Unsigned
builds trigger Gatekeeper (macOS) and SmartScreen (Windows) warnings. Apple notarisation needs a Developer ID
certificate, the hardened runtime, a secure timestamp and no `get-task-allow` entitlement (Apple developer
forums, checked 2026-12-01). The Apple Developer Program costs US$99/year; Windows options include SignPath
Foundation (free for qualifying open-source projects) or a paid signing service.

## Decision
- **Identity fixed now and never changed:** app ID `io.github.adhupraba.koma` (Flatpak ID, macOS bundle ID,
  Windows AppUserModelID, keychain service, data folders), product name "Koma", publisher name — all in one
  config file read by packaging and the app. It stays the same even if the repository later moves to an
  organisation (Flathub verification for that case is **[Verify]** at submission time).
- **Signing-ready from phase 1:** macOS builds enable the hardened runtime with a checked-in minimal
  entitlements file and are ad-hoc signed (`codesign -s -`) and verified in CI, so real signing only swaps the
  identity. Windows artefacts carry full version/publisher metadata. Installer tooling must support signing
  hooks (`cargo-packager` signing support **[Verify]**; otherwise a CI step).
- **Secret-gated release steps:** the release workflow contains the signing and notarisation steps from day one;
  each runs only when its secrets exist (Apple certificate + notarytool API key; Windows signing credentials)
  and is skipped otherwise. Enabling signing = adding secrets; no code or workflow rewrite.
- **Runbook:** [docs/release/signing.md](../release/signing.md) lists the one-time owner steps.

## Consequences
- Unsigned builds until the owner enrols; first signed release needs only the runbook steps.
- Entitlements must be kept minimal and reviewed when platform features are added.

## Alternatives considered
- Add signing only when needed: rejected — late discovery of hardened-runtime or packaging problems.
- Sign from day one: rejected by the owner (release-time).
