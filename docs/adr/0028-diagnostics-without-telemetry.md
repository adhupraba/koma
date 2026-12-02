# ADR-0028: Diagnostics without telemetry

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)
- **Related:** [ADR-0018](0018-no-telemetry.md), [ADR-0026](0026-security-model.md), [ADR-0031](0031-concurrency-and-lifecycle.md)

## Context
Koma sends no telemetry ([ADR-0018](0018-no-telemetry.md)), so local logs, crash reports and a bundle the user
chooses to share are the only support channel. File paths and titles are personal data (AGENTS.md §1.10);
server addresses, tokens and keys are secrets. FFmpeg, Skia and GPU drivers can crash without any Rust panic.

## Decision
- **Errors the user sees.** Transient failures (network, source offline) are retried quietly and shown as a
  status (for example "Not connected"); actionable failures become a toast or an inline message; a failure that
  stops a screen (a file that cannot be decoded) shows an inline error with the details needed for a report;
  start-up failures (no supported GPU, see [platforms](../platforms.md)) show a native message box, never a crash.
- **Logs.** `tracing` with rolling files in the OS's log or cache folder, five files of 10 MiB **[Call]**;
  level `info` by default, `debug` through a setting or `--log-level`; nothing per frame above `trace`.
- **Redaction.** Personal data and secrets never reach a log in clear text. File paths, file names, titles, user
  names and server addresses are logged through a `Redacted` wrapper that prints a short stable hash plus the file
  extension (for example `path#3fa2c1.mkv`); tokens, keys, passwords, `Authorization` headers and URL query
  strings are never logged at all **[Call]**. Unit tests cover the wrapper and the HTTP logging layer.
- **Panics.** A panic hook writes a crash report (message, location, backtrace, thread, Koma version) to a
  crash folder before the process exits. On the next start Koma says that it crashed and offers to open the
  folder; it sends nothing. Worker-thread panics are contained as described in [ADR-0031](0031-concurrency-and-lifecycle.md).
- **Native crashes.** Phase 1 relies on the operating system's own crash reports (Windows Error Reporting, macOS
  crash reports, systemd-coredump or the distribution's equivalent); the diagnostics bundle says where they are.
  An in-process minidump writer is evaluated later, only if those prove insufficient **[Call]**.
- **Diagnostics bundle.** "Export diagnostics…" in Settings → About (added to the [UI spec](../design/ui-spec.md)
  and mock-up before it is built) saves a `.zip`: Koma version and build, OS and version, GPUs and drivers, wgpu
  backend and adapter, composition mode ([ADR-0025](0025-video-and-ui-composition.md)), decode path of recent
  playbacks, FFmpeg version and configure flags, display modes and HDR state, settings without secrets, the
  redacted logs, crash reports and the last integrity-check result. The dialog lists the contents before
  saving. The bug-report template asks for this file.
- **Safe mode.** `--safe-mode`, also offered after two consecutive crashes during start-up **[Call]**: software
  decoding, single-layer composition ([ADR-0025](0025-video-and-ui-composition.md)), Koma's GPU caches cleared, no
  automatic resume of the last playback; settings are not changed.

## Consequences
- Bug reports carry enough detail without exposing the user's library or secrets.
- Logging code must use the redaction types; reviews and tests check it.

## Alternatives considered
- **Opt-in crash reporting service:** still deferred ([ADR-0018](0018-no-telemetry.md)).
- **Log everything and redact at export:** one missed field leaks data; rejected in favour of redaction at the source.
