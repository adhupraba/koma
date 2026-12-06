# Release signing runbook

Implements [ADR-0023](../adr/0023-release-signing-readiness.md). Until these steps are done, releases are
unsigned and the signing steps in the release workflow are skipped automatically. Verify prices and portal
steps at the time of doing them — vendors change them.

## macOS (Developer ID + notarisation)
1. Enrol in the Apple Developer Program (US$99/year as of 2026-12-01; individuals cannot get a fee waiver).
2. Create a **Developer ID Application** certificate; export it as `.p12` with a password.
3. Create an App Store Connect API key for `notarytool` (key ID, issuer ID, `.p8` file).
4. Add GitHub secrets to the `release` environment (see [Secret names](#secret-names)): certificate (base64,
   `APPLE_CERTIFICATE`), its password (`APPLE_CERTIFICATE_PASSWORD`), the identity name
   (`APPLE_SIGNING_IDENTITY`), API key (base64, `APPLE_API_KEY`), key ID (`APPLE_API_KEY_ID`) and issuer ID
   (`APPLE_API_ISSUER`).
5. Run the release workflow — it signs with the hardened runtime, submits for notarisation, and staples the ticket.

## Windows
Choose one:
- **SignPath Foundation** (free for qualifying OSS projects): requires an OSI-approved licence, fully automated
  builds from the public repository, MFA for all team members, and no proprietary components; SignPath becomes
  the named publisher. Ask them whether Slint's Royalty-free licence is acceptable **[Verify]**: official binaries
  are not under an OSI-approved licence as a whole (the owner kept Royalty-free 2.0 on 2026-12-03,
  [ADR-0010](../adr/0010-licensing-policy.md#binaries-under-slints-royalty-free-licence)).
- **Microsoft Artifact Signing** (formerly Trusted Signing): paid monthly; eligibility and price **[Verify]**.
- A classic OV/EV certificate from a CA (paid yearly).
Then add the provider's credentials as secrets of the protected `release` environment and run the release workflow.

## Linux
No signing purchase needed. Flathub submission uses the app ID `io.github.adhupraba.koma`; AppImage builds are
unsigned (optional GPG signature).

## Secret names
All are secrets of the protected `release` environment; the workflow reads them only in the steps that need them.

- `APPLE_CERTIFICATE` (base64 `.p12`), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`
- `APPLE_API_KEY` (base64 `.p8`), `APPLE_API_KEY_ID`, `APPLE_API_ISSUER`
- `WINDOWS_CERTIFICATE` (base64 PFX), `WINDOWS_CERTIFICATE_PASSWORD`, `WINDOWS_TIMESTAMP_URL`

## Before the first public release
- [ ] Third-party notices complete (Settings → About → Licenses)
- [ ] FFmpeg source + configure flags published with the release
- [ ] TMDB attribution and Slint attribution reachable from a top-level menu
- [ ] API keys present as secrets of the protected `release` environment (see [third-party services](../integrations/third-party-services.md))
- [ ] `SHA256SUMS`, SBOM and build attestations published with the artefacts ([ADR-0030](../adr/0030-supply-chain-and-release-engineering.md))
- [ ] Private vulnerability reporting enabled (Settings → Advanced Security) for [SECURITY.md](../../SECURITY.md)
- [ ] Release definition of done in [ADR-0030](../adr/0030-supply-chain-and-release-engineering.md) met
