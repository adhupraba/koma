# ADR-0035: Windows signing provider

- **Status:** Accepted (2026-12-06)
- **Date:** 2026-12-06
- **Proposed by:** Claude · **Approval:** Claude, with the owner's delegation, 2026-12-06
- **Supersedes:** [ADR-0023](0023-release-signing-readiness.md) in part (its Windows signing steps)
- **Related:** [ADR-0010](0010-licensing-policy.md), [ADR-0034](0034-packaging-and-installers.md), [signing runbook](../release/signing.md)

## Context
ADR-0023 says enabling signing means adding secrets, with no code change. That holds for macOS. For Windows, facts
checked on 2026-12-06:
- Since 2023-06-01 the CA/Browser Forum Code Signing Baseline Requirements (§6.2.7.4.2) require the private keys of OV
  and EV code-signing certificates to be generated and kept in a hardware crypto module (FIPS 140-2 Level 2 or Common
  Criteria EAL 4+). Sources: the CA/Browser Forum code signing requirements, Entrust's blog post "CA/Browser Forum
  Updates Requirements for Code Signing Certificate Private Keys" (2022-09) and DigiCert's blog post on improved
  code-signing key protection. A CA-issued certificate therefore cannot be exported as a PFX file into a secret for
  hosted CI.
- Microsoft Artifact Signing offers public-trust identities only to individuals in the USA and Canada and to
  organisations in the USA, Canada, the EU and the UK (Microsoft Learn, Artifact Signing quickstart). Whether the owner
  is eligible is open (V-52).
- SignPath Foundation signs open-source projects for free if they use an OSI-approved licence, build automatically from
  the public repository and use MFA. Whether it accepts binaries with Slint's Royalty-free terms **[Verify]** (V-32).
- `cargo-packager` calls the signing program for the application, the uninstaller and the installer separately
  ([ADR-0034](0034-packaging-and-installers.md)). Whether SignPath can sign each file as it is requested **[Verify]**
  (V-74).

## Decision
- Choose the provider at the first public release, in this order: SignPath Foundation, then Artifact Signing, then a
  CA's cloud-HSM signing service.
- On Windows, enabling signing means adding that provider's branch to `cargo xtask sign-windows` and its secrets.
  ADR-0023's "adding secrets only" holds for macOS only.
- The PFX branch of ADR-0034 stays as the hook's tested path and secret handling. It works only with a certificate
  whose key can be exported (a private-trust or test certificate) and does not give a publicly trusted signature.

## Consequences
- Windows builds stay unsigned until the first public release.
- One code change is needed at signing time (the provider's branch), with tests like the PFX branch.

## Alternatives considered
- A classic certificate on a USB token: cannot be used on hosted runners.
- A self-hosted runner that holds a token: maintenance and security cost that a hosted provider avoids.
