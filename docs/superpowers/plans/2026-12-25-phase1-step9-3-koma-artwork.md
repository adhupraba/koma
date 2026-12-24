# Phase 1 step 9-3 — `koma-artwork` pipeline

Date: 2026-12-25
Spec: [koma-artwork design](../specs/2026-12-25-koma-artwork-design.md)
Related: [ADR-0010](../../adr/0010-licensing-policy.md), [ADR-0026](../../adr/0026-security-model.md),
[ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0029](../../adr/0029-network-tls-and-credentials.md)

## Goal

Create `crates/koma-artwork` with safe artwork filename matching, bounded decoding/resizing, BlurHash encoding and
decoding, contrast-clamped room wash colour extraction (V-28), 256 MiB VRAM LRU budget tracking, and cached HTTPS
fetching over `koma-net`.

## Changes

1. Add `crates/koma-artwork` to workspace `Cargo.toml` with `image 0.25.10` (`jpeg`, `png`, `webp`), `blurhash 0.2.3`
   (`MIT OR Apache-2.0`), `koma-core`, `koma-net`, `thiserror`, `tracing`, and `url`.
2. Implement `local.rs`, `decode.rs`, `blurhash.rs`, `colour.rs`, `budget.rs`, and `fetch.rs` with unit tests.
3. Update `crates/koma-artwork/README.md`, `docs/architecture/overview.md`, `docs/progress.md`, and
   `docs/roadmap.md`.

## Verification

- Verify `cargo deny` passes with no new licence exceptions.
- Verify 100.00% coverage and zero missed mutants via `cargo xtask ci --base origin/main`.
