# ADR-0018: No telemetry

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
Privacy-respecting OSS player.

## Decision
No analytics or telemetry. Logs and crash reports stay local; users can export them manually for bug reports. How logs, crash reports, redaction, the diagnostics bundle and safe mode work: [ADR-0028](0028-diagnostics-without-telemetry.md). What does leave the device (metadata requests, update check): [privacy statement](../privacy.md).

## Consequences
- Debugging relies on good local logs and user-submitted reports.

## Alternatives considered
- Opt-in crash reporting service: deferred — revisit only if the owner asks.
