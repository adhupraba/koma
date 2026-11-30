# Release signing runbook

Implements [ADR-0023](../adr/0023-release-signing-readiness.md). Until these steps are done, releases are
unsigned and the signing steps in the release workflow are skipped automatically. Verify prices and portal
steps at the time of doing them — vendors change them.

## macOS (Developer ID + notarisation)
1. Enrol in the Apple Developer Program (US$99/year as of 2026-12-01; individuals cannot get a fee waiver).
2. Create a **Developer ID Application** certificate; export it as `.p12` with a password.
3. Create an App Store Connect API key for `notarytool` (key ID, issuer ID, `.p8` file).
4. Add GitHub repository secrets (names fixed when the workflow is written): certificate (base64), certificate
   password, API key ID, issuer ID, API key (base64).
5. Run the release workflow — it signs with the hardened runtime, submits for notarisation, and staples the ticket.

## Windows
Choose one:
- **SignPath Foundation** (free for qualifying OSS projects): requires an OSI-approved licence, fully automated
  builds from the public repository, MFA for all team members, and no proprietary components; SignPath becomes
  the named publisher. Ask them whether Slint's Royalty-free licence is acceptable **[Verify]**.
- **Microsoft Artifact Signing** (formerly Trusted Signing): paid monthly; eligibility and price **[Verify]**.
- A classic OV/EV certificate from a CA (paid yearly).
Then add the provider's credentials as repository secrets and run the release workflow.

## Linux
No signing purchase needed. Flathub submission uses the app ID `io.github.adhupraba.koma`; AppImage builds are
unsigned (optional GPG signature).

## Before the first public release
- [ ] Third-party notices complete (Settings → About → Licenses)
- [ ] FFmpeg source + configure flags published with the release
- [ ] TMDB attribution and Slint attribution reachable from a top-level menu
- [ ] API keys present as repository secrets (see [third-party services](../integrations/third-party-services.md))
