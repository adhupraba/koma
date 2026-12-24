# `koma-net` design

Date: 2026-12-25
Status: Proposed (implemented in phase 1 step 9-1)
Related: [ADR-0010](../../adr/0010-licensing-policy.md), [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md), [ADR-0026](../../adr/0026-security-model.md), [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0029](../../adr/0029-network-tls-and-credentials.md), [ADR-0065](../../adr/0065-ureq-rustls-and-ring-for-koma-net.md)

## 1. Purpose

`koma-net` is Koma's single HTTP client crate for metadata services, artwork CDNs, update checks, and future HTTP-based user sources. It enforces:

- TLS certificate verification through the operating system verifier (`rustls-platform-verifier`) with no bundled root store.
- HTTPS-only requests for third-party services; plain HTTP is permitted only when a caller explicitly opts in for one of the user's own sources.
- Safe redirect handling: only `http` and `https` schemes are followed, HTTPS-to-HTTP downgrades are refused, redirect hops are capped at 10, and sensitive headers (`Authorization`, `Cookie`, `Proxy-Authorization`) are stripped on cross-origin redirects.
- Timeouts: 10 s connect and 30 s response-header read by default (ADR-0029).
- Bounded response bodies: 8 MiB default for JSON/text responses and 32 MiB ceiling for artwork downloads (ADR-0026).
- Offline mode: a shared `OfflineFlag` stops every third-party internet request before opening a connection or resolving DNS, while user-configured sources keep working.
- Per-provider rate limiting and idempotent retry with exponential backoff honoring `Retry-After`.
- An on-disk TTL/LRU response cache with atomic writes and SHA-256 hashed filenames so URLs, titles, and API keys never appear on disk in filenames.
- Redacted logging and error messages: query strings, userinfo, paths, headers, tokens, and API keys never reach `Debug`, `Display`, or `tracing` output (ADR-0028).

## 2. Crate boundaries

`koma-net` uses `#![forbid(unsafe_code)]` and `#![deny(missing_docs)]`. It depends on `koma-core` (for `Interrupt`), `ureq` (blocking HTTP client with `rustls-no-provider`, `platform-verifier`, `socks-proxy`, and `gzip`), `rustls` (`ring`, `std`, `tls12`), `url`, `sha2`, `thiserror`, and `tracing`. It does not depend on Tokio: callers run requests on worker threads or `spawn_blocking` (ADR-0031), matching `koma-core::TitleSearch` and `koma-db`.

## 3. Modules

- `redact`: `short_hash` (first 8 lowercase hex characters of SHA-256) and `redact_url` (`<scheme>://<host>[:<port>]#<hash>`, stripping userinfo, path text, query string, and fragment; `invalid-url#<hash>` for unparseable input).
- `policy`: `SchemePolicy`, `Method`, `ProviderId`, timeout/size/redirect constants, `user_agent`, `validate_url`, `resolve_redirect`, `is_retryable_status`, `parse_retry_after`, and `retry_delay`.
- `rate_limit`: `RateLimiter` tracking per-provider next-allowed timestamps behind a `Mutex`, with a pure `reserve_delay` calculation so tests do not sleep.
- `client`: `OfflineFlag`, `HttpRequest`, `HttpResponse`, `NetError`, `HttpClient` trait, `RetryConfig`, and `NetClient` (wrapping `ureq::Agent` with manual redirect handling, offline checks, rate limiting, bounded reads, and idempotent retries).
- `cache`: `DiskCache` storing fixed-header binary entries (`[magic: 8][created_secs: u64][ttl_secs: u64][status: u32]` + body) under SHA-256 filenames, with atomic temp-file writes, TTL expiry, and LRU eviction capped by `max_bytes`.
- `fake` (`#[cfg(any(test, feature = "fakes"))]`): `FakeHttpClient` for deterministic offline tests in `koma-net`, `koma-metadata`, and `koma-artwork`.

## 4. Redaction and security rules

- `HttpRequest::Debug` omits headers, query strings, paths, and request bodies.
- `HttpResponse::Debug` omits headers, full URLs, and response bodies.
- `NetError` never embeds raw URLs, query strings, header values, or API keys.
- `resolve_redirect` checks every hop against `SchemePolicy` and rejects `https` -> `http` transitions even under `SchemePolicy::AllowHttp`.
- `origin` comparison checks `(scheme, host_str, port_or_known_default)`. If the origin changes across a redirect, `Authorization`, `Cookie`, and `Proxy-Authorization` are removed from the forwarded request.
- `Read::take(max_bytes + 1)` reads at most one byte past the configured limit and returns `NetError::BodyTooLarge` instead of allocating unbounded memory.
- `DiskCache` ignores entries larger than `max_bytes`, drops corrupted or truncated cache files on read, and writes through a temporary sibling file before renaming into place.

## 5. Testing strategy

- Unit tests cover URL redaction, scheme validation, redirect resolution and origin comparison, `Retry-After` parsing and exponential backoff, rate limiter spacing, offline-mode rejection, retry/interrupt control flow, and disk cache expiry, corruption recovery, size limits, and LRU eviction.
- Local loopback HTTP tests on `127.0.0.1:0` verify live `ureq` execution, redirects, cross-origin/hop header handling, bounded body reads, error status mapping, and `User-Agent` transmission without external network access.
- Non-generic function-pointer seams are used for the sleeper and transport hook so coverage stays at 100.00% without monomorphization gaps.
