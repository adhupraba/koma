# Release signing runbook

Implements [ADR-0023](../adr/0023-release-signing-readiness.md). Until these steps are done, releases are
unsigned and the signing steps in the release workflow are skipped automatically. Verify prices and portal
steps at the time of doing them — vendors change them.

## Release matrix
`release.yml` packages on five jobs: `linux-x64` (`ubuntu-22.04`), `linux-arm64` (`ubuntu-22.04-arm`),
`windows-x64` (`windows-latest`), `windows-arm64` (`windows-11-arm`) and `macos` (`macos-latest`, Apple Silicon),
each uploading its installers as `koma-<label>`. The Linux x86_64 packages are `koma_<v>_amd64.deb` and
`koma_<v>_x86_64.AppImage`; the Linux arm64 packages are `koma_<v>_arm64.deb` and `koma_<v>_aarch64.AppImage`.
The Windows packages are `koma_<v>_x64-setup.exe` and `koma_<v>_arm64-setup.exe` (the arm64 installer is an x86
NSIS stub carrying the arm64 payload, [ADR-0077](../adr/0077-linux-and-windows-arm64-support.md)). Flatpak is
built separately and is x86_64 only. `publish` downloads all `koma-*` artefacts, creates the SBOM on its x86_64
host for all installers ([ADR-0077](../adr/0077-linux-and-windows-arm64-support.md)), writes `SHA256SUMS` and
attests every file.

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
  the named publisher. Ask them whether Slint's Royalty-free licence is acceptable **[Verify]** (V-32):
  official binaries are not under an OSI-approved licence as a whole (the owner kept Royalty-free 2.0 on 2026-12-03,
  [ADR-0010](../adr/0010-licensing-policy.md#binaries-under-slints-royalty-free-licence)). Also ask whether they can
  sign each file separately as `cargo-packager` requests it (application, uninstaller, installer) **[Verify]** (V-74).
- **Microsoft Artifact Signing** (formerly Trusted Signing): paid monthly; price **[Verify]**. Public-trust identities
  are offered only to individuals in the USA and Canada and to organisations in the USA, Canada, the EU and the UK
  (Microsoft Learn, Artifact Signing quickstart, checked 2026-12-06); whether the owner is eligible is open (V-52).
- A classic OV/EV certificate from a CA (paid yearly). Since 2023-06-01 the CA/Browser Forum Code Signing Baseline
  Requirements (§6.2.7.4.2) require the private keys of OV and EV code-signing certificates to be generated and kept
  in a hardware crypto module (FIPS 140-2 Level 2 or Common Criteria EAL 4+); sources: the CA/Browser Forum code
  signing requirements, Entrust's blog post "CA/Browser Forum Updates Requirements for Code Signing Certificate
  Private Keys" (2022-09) and DigiCert's blog post on improved code-signing key protection (checked 2026-12-06). A
  CA-issued certificate therefore cannot be exported as a PFX file into a secret for hosted CI. It means a USB token
  (not usable on hosted runners) or the CA's cloud-HSM signing service, which needs provider-specific signing code.
Then add the provider's branch to `cargo xtask sign-windows`, add its credentials as secrets of the protected `release`
environment and run the release workflow.

**signtool discovery.** The `Prepare Windows signing` step looks under
`%ProgramFiles(x86)%\Windows Kits\10\bin\<version>\<arch>\signtool.exe` (newest installed version first). On an
x64 runner it looks only for `x64`; when `RUNNER_ARCH` is `ARM64` it prefers `arm64\signtool.exe` and falls back to
`x64\signtool.exe`. With no `WINDOWS_CERTIFICATE` secret the Windows package stays unsigned; when a certificate is
set and no signtool is found, the step fails and lists the architectures it looked for. The found path is passed to
`cargo xtask sign-windows` as `KOMA_SIGNTOOL`.

**Decision (2026-12-06, Claude with the owner's delegation,
[ADR-0035](../adr/0035-windows-signing-provider.md)):** choose at the first public release, in this order: SignPath Foundation (free), then Artifact Signing, then a CA's cloud-HSM signing service (a classic certificate on
a token is not usable in hosted CI). Until then the release workflow's PFX branch
([ADR-0034](../adr/0034-packaging-and-installers.md)) works only with a certificate whose key can be exported, such
as a private-trust or test certificate. It proves the signing hook and the secret handling, not a publicly trusted
signature. The chosen provider adds its own branch to `cargo xtask sign-windows` at the first public release.

## Linux
No signing purchase needed. Flathub submission uses the app ID `io.github.adhupraba.koma`; AppImage builds are
unsigned (optional GPG signature). Linux arm64 packages use the same unsigned path ([ADR-0077](../adr/0077-linux-and-windows-arm64-support.md)).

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
