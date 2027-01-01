# koma-net

Koma's single HTTP client crate ([ADR-0029](../../docs/adr/0029-network-tls-and-credentials.md),
[ADR-0065](../../docs/adr/0065-ureq-rustls-and-ring-for-koma-net.md),
[design](../../docs/superpowers/specs/2026-12-25-koma-net-design.md)). It uses `ureq` with `rustls` (`ring`) and
operating-system certificate verification through `rustls-platform-verifier`, with no bundled root store on desktop
platforms.

## Public API
- `HttpClient`, `NetClient`, `OfflineFlag`, `RetryConfig`, `HttpRequest`, `HttpResponse`, `NetError` (`client`).
- `SchemePolicy`, `Method`, `ProviderId`, `RedirectTarget`, `CONNECT_TIMEOUT`, `READ_TIMEOUT`, `MAX_REDIRECTS`,
  `MAX_JSON_BYTES`, `MAX_IMAGE_BYTES`, `user_agent`, `validate_url`, `resolve_redirect`, `parse_retry_after`,
  `retry_delay`, `is_redirect_status`, `is_retryable_status` (`policy`).
- `RateLimiter` (`rate_limit`): per-provider request pacing.
- `DiskCache`, `CachedEntry`, `CacheError` (`cache`): SHA-256-keyed, TTL/LRU on-disk cache with atomic writes. It is
  the JSON cache and, in a folder of its own, the picture store
  ([ADR-0071](../../docs/adr/0071-details-and-pictures-kept-for-180-days.md)): `get` and `put` by key,
  `name_of` and `get_named` by file name, `put_content` by the hash of the bytes, `sweep` (which ends between two files
  when its `Interrupt` is triggered) and `clear`. An entry says
  when it was `stored`.
- `redact_url`, `short_hash` (`redact`): safe URL redaction helpers (ADR-0028). `short_hash` is that of `koma-core`,
  so that one name has one hash in every log line.
- `fake::FakeHttpClient` (behind feature `fakes` or tests): scripted offline test client.

## Invariants
- `#![forbid(unsafe_code)]`; blocking by design, no Tokio runtime (callers run requests off the UI thread, ADR-0031).
- Third-party requests default to `SchemePolicy::HttpsOnly`, and none goes out while `OfflineFlag` is enabled: it is
  looked at before any pacing, so that the answer is at once, and again before each try and each redirect. `NetClient::send`
  runs each HTTP hop on a helper thread (`koma-net`, holding no databases) and checks `Interrupt` every 25 ms, so
  in-flight requests return `NetError::Interrupted` promptly.
- Redirects are followed manually (at most `MAX_REDIRECTS`), `https` -> `http` downgrades are refused, and
  `Authorization`, `Cookie` and `Proxy-Authorization` are stripped on cross-origin redirects.
- A cache lists its folder at its first write, after a read removed an entry or `clear` was called, and when the counted size
  passes the limit; it then removes what was read longest ago until no more than nine tenths are left. A write makes the
  folder again when it was removed. Clones share the count, so one
  folder is opened once and cloned: a second `DiskCache::open` of it counts on its own.
- An entry is expired after its lifetime, and when it was stored more than a day in the future (a clock that was wrong).
  A lifetime of `Duration::MAX` has no end. An expired entry is removed when it is read or by `sweep`, which also
  removes the expired leftovers (`.part`) of writes that were stopped; nothing calls `sweep` yet.
- Response bodies are bounded with `Read::take(max_bytes + 1)` before allocation completes.
- Query strings, userinfo, paths, headers, tokens, API keys and bodies never appear in `Debug`, `Display`, cache
  filenames or `tracing` output (ADR-0028).
- Environment-variable proxies (`HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`, `NO_PROXY`) are honoured by `ureq`; Windows
  (`win-system-proxy`) and macOS GUI proxy settings remain tracked under V-41.
- `ureq 3.6.1` logs full paths/query strings at `log::Level::Trace` and proxy username initials at `Debug` (its
  source, checked 2027-01-01); any future `tracing-log` bridge must suppress `ureq` below `warn`.

## How to test
`cargo test -p koma-net`. All tests run offline (unit tests and a local loopback `TcpListener`).
