# Phase 1 Step 9-1 Plan: `koma-net`

Date: 2026-12-25
Spec: [koma-net design](../specs/2026-12-25-koma-net-design.md)
Branch: `feat/net-client`

## Tasks

1. **Dependencies and ADR-0065:** Verify `ureq` 3.6 + `rustls` (`ring`) + `platform-verifier` resolves with no `webpki-roots` on desktop, record the exact crate-scoped `CDLA-Permissive-2.0` exception for `wasm32`-only `webpki-root-certs` in `deny.toml` and `docs/adr/0065-ureq-rustls-and-ring-for-koma-net.md` (+ `docs/adr/README.md`).
2. **Redaction and policy (`redact.rs`, `policy.rs`, `rate_limit.rs`):** Write failing tests first for `short_hash`, `redact_url`, `validate_url`, `resolve_redirect`, `user_agent`, `parse_retry_after`, `retry_delay`, `is_retryable_status`, and `RateLimiter::reserve_delay`, then implement.
3. **HTTP client and fake (`client.rs`, `fake.rs`):** Write failing tests first for `OfflineFlag`, redacted `Debug`/`Display`, offline enforcement, retry loop (idempotent only, `Retry-After`, interrupt, max retries), redirect loop (cap, downgrade refusal, header stripping), bounded body reads, and loopback `TcpListener` integration tests, then implement `NetClient` and `FakeHttpClient`.
4. **Disk cache (`cache.rs`):** Write failing tests first for cache miss/hit, TTL expiry, atomic write, max-bytes cap, LRU eviction, corrupt-file handling, and `clear()`, then implement `DiskCache`.
5. **Docs and verification:** Add `crates/koma-net/README.md`, update `docs/verify-register.md` (close V-40, update V-41), `docs/architecture/overview.md`, `docs/progress.md`, and `docs/roadmap.md`. Verify `cargo tree -p koma-net` has no `webpki-roots` and run `cargo xtask ci --base origin/main` (100.00% coverage, 0 missed mutants, `cargo deny` green).
6. **Review and merge:** Run independent whole-branch review (`pro` subagent) to `APPROVE`, push, open PR, post ADR-0036 review comment, wait for all active required CI checks (10 total; 7 active while macOS CI is off), squash-merge, fast-forward `main`, and append to ledger.
