# ADR-0029: Network, TLS and credentials

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)
- **Related:** [ADR-0009](0009-api-keys.md), [ADR-0021](0021-media-server-libraries.md), [ADR-0026](0026-security-model.md)

## Context
Koma talks to metadata services, image CDNs, the user's own servers and shares, and later cloud services. Home
media servers and NAS devices often use self-signed certificates or plain HTTP; SMB, FTP and WebDAV can run
without encryption. The design assumed the OS keychain everywhere.

## Decision
- **HTTP and TLS.** `koma-net` uses one HTTP client on rustls **[Call]**; certificates are verified by the
  operating system's verifier through `rustls-platform-verifier` ("supports verifying TLS certificates in rustls
  with the operating system verifier", MIT OR Apache-2.0, version 0.7.1 on crates.io, checked 2026-12-01), so
  roots the user or an administrator installed work and no bundled root store is needed. The exact client crate
  is chosen when `koma-net` is built **[Verify]**.
- **Verification is never turned off globally.** For a self-signed certificate on one of the user's own sources,
  Koma shows its SHA-256 fingerprint and, with explicit consent, pins it for that source only (trust on first
  use). A changed certificate blocks the connection and asks again.
- **Plaintext.** Plain HTTP, FTP and unencrypted SMB are allowed only for sources the user adds; Koma warns before
  sending credentials over an unencrypted connection. SMB uses signing and encryption when the server offers them
  (verified per crate in spike S6). Third-party services are reached over HTTPS only.
- **Redirects and schemes.** Only `https` and `http` URLs are followed; a redirect from HTTPS to HTTP is refused.
- **Proxies.** The system proxy configuration is honoured **[Verify]** per OS with the chosen client.
- **Timeouts and retries.** Connect 10 s, read 30 s **[Call]**; automatic retries with backoff only for idempotent
  requests; per-provider rate limits as in [third-party services](../integrations/third-party-services.md).
- **Credentials.** Passwords, tokens and user API keys are stored with `keyring` ("All-in-One Rust Keyring",
  MIT OR Apache-2.0, version 4.2.0, checked 2026-12-01) in the Windows Credential Manager, the macOS Keychain or the
  Linux Secret Service, under the app ID of [ADR-0023](0023-release-signing-readiness.md). Flatpak access through
  the Secret portal is **[Verify]**. The database stores only a reference to each secret.
- **No credential store available.** Secrets are kept in memory for the session only and the user is told; they
  are never written to disk in plain text.
- **Lifecycle.** OAuth tokens are refreshed by `koma-net`; signing out of an account or removing a source deletes
  its secrets; uninstalling cannot remove keychain entries on every OS, so the [privacy statement](../privacy.md)
  explains how to remove them.
- **Offline mode.** A setting stops every request to third-party internet services (metadata, artwork, ratings,
  subtitle search, update check); the user's own sources keep working. The setting is added to the
  [UI spec](../design/ui-spec.md) and mock-up before it is built.

## Consequences
- Enterprise and user-installed roots work; self-signed home servers work with an explicit, per-source decision.
- Linux systems without a Secret Service ask for passwords again after each restart.

## Alternatives considered
- **Bundled root certificates (webpki-roots):** ignores roots the user installed. Rejected as the default.
- **A global "ignore certificate errors" switch:** rejected; it silently exposes every connection.
- **Encrypted credentials file as fallback:** the key would have to live next to it. Rejected.
