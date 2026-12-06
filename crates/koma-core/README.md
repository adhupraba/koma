# koma-core

Koma's domain types and traits: the vocabulary the other crates share. It has no IO, no threads, no async runtime
and no dependency on another Koma crate ([ADR-0019](../../docs/adr/0019-workspace-and-crate-boundaries.md)). It grows
step by step: each phase 1 step adds the types its consumers need, test-first
([spec](../../docs/superpowers/specs/2026-12-07-koma-core-playback-types-design.md)).

## Public API
- `MediaTime` — a signed time in nanoseconds (`i64`, about ±292 years): `ZERO`, `from_nanos`, `as_nanos`,
  `from_millis` (`None` on overflow), `as_millis` (truncates toward zero), `checked_add`, `checked_sub`,
  `from_ticks(ticks, base)` and `to_ticks(base)`.
- `TimeBase` — a container's time unit `num / den` seconds: `new(num, den)` (`None` unless both are positive),
  `num()`, `den()`.

## Invariants
- Tick conversions compute in `i128` and round to the nearest value with halves away from zero, as FFmpeg's
  `av_rescale_q` (`AV_ROUND_NEAR_INF`); a result that does not fit in `i64` is `None`, never a wrapped value.
- No `unsafe`, no IO, no panics in non-test code.

## How to test
`cargo test -p koma-core`: unit tests in each module, property tests in `tests/properties.rs`.
