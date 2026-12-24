# ADR-0065: `ureq`, `rustls` with `ring`, and `webpki-root-certs` exception for `koma-net`

- **Status:** Accepted (2026-12-25)
- **Date:** 2026-12-25
- **Proposed by:** Gemini, during phase 1 step 9-1 (`feat/net-client`) · **Approval:** delegated per ADR-0010 / ADR-0029
- **Related:** [ADR-0010](0010-licensing-policy.md), [ADR-0029](0029-network-tls-and-credentials.md), [ADR-0048](0048-bsl-1-0-for-windows-clipboard-deps.md), [ADR-0064](0064-bsl-1-0-for-xxhash-rust.md)

## Context
[ADR-0029](0029-network-tls-and-credentials.md) requires `koma-net` to use one HTTP client on `rustls` with
operating-system certificate verification through `rustls-platform-verifier`, leaving the exact client crate to be
chosen when `koma-net` is built (V-40).

The downstream traits that consume `koma-net` (`koma_core::TitleSearch`, `koma-library::jobs`, and `koma-db`) are
blocking by design and run off the UI thread (ADR-0031). Two candidates were checked on crates.io on 2026-12-25:

- `ureq 3.6.0` (MIT OR Apache-2.0): synchronous/blocking, small dependency tree, no Tokio runtime required, exposes
  `rustls-no-provider`, `platform-verifier`, `socks-proxy`, and `gzip`, reads `HTTP_PROXY`, `HTTPS_PROXY`,
  `ALL_PROXY`, and `NO_PROXY` environment variables automatically, and offers an opt-in `win-system-proxy` feature
  (`dep:winreg`, reading Windows registry proxy settings without PAC/WPAD). It does not read macOS graphical proxy
  settings directly.
- `reqwest 0.13.5` (MIT OR Apache-2.0): async (Tokio, `hyper`, `h2`), defaults to `aws-lc-rs`, includes
  `rustls-platform-verifier` and `system-proxy` for Windows and macOS GUI proxy settings.

When `ureq 3.6.0` is resolved with `rustls-no-provider`, `platform-verifier`, `socks-proxy`, and `gzip` plus
`rustls 0.23.49` (`ring`, `std`, `tls12`), Cargo resolves:

- `ring 0.17.14`, declaring `license = "Apache-2.0 AND ISC"` (both already allowed by ADR-0010; its `LICENSE` file
  notes BoringSSL-derived Apache-2.0/ISC files and `once_cell` MIT/Apache-2.0 files). No `OpenSSL` licence exception
  is needed.
- `rustls-platform-verifier 0.7.1` (MIT OR Apache-2.0), which uses `rustls-native-certs` on desktop Unix,
  `windows-sys` (`Win32_Foundation`, `Win32_Security_Cryptography`) on Windows, and `security-framework` on Apple
  platforms. It lists `webpki-root-certs 1.0.12`
  (`CDLA-Permissive-2.0`) as a `target_arch = "wasm32"` dependency only (never compiled or shipped on Linux, Windows,
  or macOS). Because `deny.toml` inspects all targets, `cargo deny check licenses` flags `webpki-root-certs`
  (tracked as V-30 in [ADR-0010](0010-licensing-policy.md)).

## Decision
- Use `ureq 3.6` (`default-features = false`, features `rustls-no-provider`, `platform-verifier`, `socks-proxy`,
  `gzip`) with `rustls 0.23` (`default-features = false`, features `ring`, `std`, `tls12`) in `koma-net`. This
  closes V-40.
- Keep `ring` rather than `aws-lc-rs` so Windows CI and offline Flatpak builds do not require CMake or NASM.
  `rustls::crypto::ring::default_provider` is marked deprecated in `rustls 0.23.48` because `ring` does not implement
  post-quantum key exchange; `koma-net` keeps a single justified `#[allow(deprecated)]` until `aws-lc-rs` or a
  pure-Rust post-quantum provider fits the build constraints without adding CMake/NASM requirements.
- Add a crate-scoped exception in `deny.toml` for `webpki-root-certs` only:
  `{ crate = "webpki-root-certs", allow = ["CDLA-Permissive-2.0"] }`. This closes V-30 while keeping
  `CDLA-Permissive-2.0` out of the global allow list.
- Keep V-41 open in the verify register: environment-variable proxies work on all OSes through `ureq`, and reading
  Windows and macOS GUI proxy settings remains to be verified and wired on those machines.

## Consequences
- `koma-net`, `koma-metadata`, and `koma-artwork` remain free of Tokio, matching `koma-db` and `koma-library`, with
  fast compile and mutation-testing times.
- No bundled Mozilla root store (`webpki-root-certs`) is linked into Linux, Windows, or macOS binaries.
- `cargo deny check licenses` stays strict for unrelated crates introducing `CDLA-Permissive-2.0`.

## Alternatives considered
- **`reqwest 0.13`:** brings Tokio, `hyper`, `h2`, and `aws-lc-rs` into blocking metadata/artwork crates and slows
  per-crate builds and mutation tests.
- **`aws-lc-rs` crypto provider:** adds heavier C/CMake/NASM build requirements with no benefit for Koma's TLS needs.
- **Allowing `CDLA-Permissive-2.0` globally in `deny.toml`:** broader than needed while only the `wasm32`-scoped
  `webpki-root-certs` crate uses it.
