# ADR-0057: GPU tests take their device from `open_device`

- **Status:** Accepted (2026-12-23, under the owner's approval to merge completed work; not reviewed separately)
- **Date:** 2026-12-23
- **Proposed by:** Claude
- **Supersedes in part:** [ADR-0045](0045-gpu-code-tested-against-a-reference.md), only the point that the test device is
  the first adapter of the primary backends

## Context
The `koma-render` tests created their shared device from the first adapter of `Backends::PRIMARY`, while one test also
called `open_device`, which creates a second Vulkan instance. In CI on Linux that test binary then sometimes crashed
with a segmentation fault: the Vulkan loader (1.4.341) frees drivers that have no device while one instance enumerates,
and reads them while another instance names an object. Seen 2026-12-23.

## Decision
The test-support module creates its one device with `open_device`, so the test binary has one Vulkan instance. The
other rules of ADR-0045 stand: GPU tests run on a real adapter, fail when none exists and are never skipped.

## Consequences
- Tests choose the adapter as the application does: hardware before CPU, `WGPU_ADAPTER_NAME` honoured, DX12 on Windows.
- A Windows machine with a Vulkan driver no longer runs the tests on Vulkan. CI runners there only had DX12.
- Three `koma-player` tests still each call `open_device`; the same crash is possible in that binary.
