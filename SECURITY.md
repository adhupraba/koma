# Security policy

## Reporting a vulnerability
Please report security problems **privately**, not in public issues, pull requests or discussions.

1. Open the repository's **Security** tab, go to **Advisories** and choose **Report a vulnerability** (GitHub
   private vulnerability reporting).
2. Describe the problem, the affected version or commit, the platform, and the steps or a sample file that
   reproduce it. Share crafted media files only through the private report.

If the button is not available, open a public issue that asks for a private contact and contains no details of
the problem.

## What happens next
- You get an acknowledgement within 7 days.
- The fix is developed privately. Critical and high-severity problems reachable from untrusted input, in Koma or
  in a bundled C/C++ library (FFmpeg, dav1d, libass, FreeType, HarfBuzz, FriBidi, SQLite, Skia), ship in a release
  within 14 days of a fix being available ([ADR-0026](docs/adr/0026-security-model.md)); others ship with the next
  release.
- A GitHub security advisory is published with the release; reporters are credited unless they ask not to be.
- Problems in a bundled library are also reported to its maintainers.

## Supported versions
Koma has not been released yet. After the first release, only the latest release receives security fixes until
1.0.

## Scope
Koma's code, its build and release pipeline, and the libraries it bundles. Koma's threat model, input limits and
hardening rules are in [ADR-0026](docs/adr/0026-security-model.md).
