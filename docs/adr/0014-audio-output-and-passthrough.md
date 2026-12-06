# ADR-0014: Audio output and experimental passthrough

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)
- **Related:** refined for Linux by [ADR-0037](0037-linux-audio-output-and-iec61937-packer.md) (spike S4: output host, channel positions, packer tests)

## Context
All codecs must play. The owner has no AV receiver or Atmos soundbar.

## Decision
- Default: decode everything to float PCM; resample (`rubato`), downmix/channel-map, volume boost with limiter, delay; output via `cpal`.
- Passthrough (AC-3, E-AC-3, TrueHD/Atmos, DTS, DTS-HD): IEC 61937 packing in Rust with spec-driven unit tests; per-OS bitstream output. Shipped as **experimental** until verified on real hardware by a tester.

## Consequences
- Atmos height channels / DTS:X objects require passthrough to a receiver.

## Alternatives considered
- Passthrough-first: rejected — cannot be verified by the owner and fails without a receiver.
