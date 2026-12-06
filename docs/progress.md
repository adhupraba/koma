# Progress

Where work stands and where to pick up. Read this first; update it in every pull request.

Last updated: 2026-12-06

## Now
- Phase 1 step 1 (workspace, gates, CI, packaging, releases) is done since 2026-12-06: [plan 1a](superpowers/plans/2026-12-03-phase1-step1a-workspace-gates-ci.md) and [plan 1b](superpowers/plans/2026-12-06-phase1-step1b-packaging-release.md); see [roadmap, phase 1 step 1](roadmap.md#phase-1--core-player-and-library-local--smb).
- The Linux parts of spikes S1 and S2 are done. [ADR-0003](adr/0003-slint-ui-with-skia-wgpu.md) and [ADR-0025](adr/0025-video-and-ui-composition.md) (phase 1) are accepted; [ADR-0005](adr/0005-zero-copy-hw-decode-into-wgpu.md) waits for the Windows and macOS parts of S1.

## Next action
Spike S4 (audio: multichannel PCM on all OSes, IEC 61937 packer spec tests) is next in the owner's order of
2026-12-03 ([roadmap](roadmap.md)); its Linux part can run now, the Windows and macOS parts need the owner's machines.
Alongside it, phase 1 step 2: `koma-core` domain types and traits, which depends on no spike (as step 1 was built
alongside S1 and S2). Neither has a spec or plan yet. Workflow: brainstorm, then a spec in
`docs/superpowers/specs/`, then a plan in `docs/superpowers/plans/`, then test-driven implementation, `cargo xtask
ci` and a short-lived pull request; spike code stays in the git-ignored `spikes/` folder and its outcome goes into an
ADR ([ADR-0022](adr/0022-spikes-outside-the-gated-workspace.md)). Spike S6 (SMB) comes before step 10.

## In flight
None: no open pull requests, no active plan.

## Waiting on the owner
Open owner rows of the [verify register](verify-register.md):
- V-01: the MacBook Air runs macOS 26 or later.
- V-03: MacBook Air display, EDR headroom and refresh rate.
- V-04: can the Odyssey G40B be connected to the Windows PC for HDR tests.
- V-32: SignPath Foundation accepts binaries with Slint's Royalty-free terms.
- V-34: cost and terms of the commercial Slint licence (only if option 3 is picked).
- V-51: Flathub verification if the repository moves to an organisation.
- V-52: Windows signing provider and Microsoft Artifact Signing eligibility.
- V-75: record the Windows PC's display in the hardware matrix.
- Run the Windows and macOS parts of spike S1 on the owner's machines.

## Deferred findings
Plan 1b: labelled items (M2 to M14) come from the [final whole-branch review on PR #7](https://github.com/adhupraba/koma/pull/7#issuecomment-7459479057), the others from the per-task reviews of Tasks 4 to 7 of the plan:
- SBOM covers the host target only (`--target all`, M2).
- Check that every seeded cargo-packager tool exists after seeding (M3).
- A previous Windows install can satisfy the installed-file check on a developer machine (M5).
- `koma` reads arguments with `std::env::args`; switch to `args_os` when paths become arguments (M6).
- PowerShell paths break on a user name with an apostrophe (M7).
- Uncached release builds before the first public release (M8).
- `tools::seed` is unused outside tests (M9).
- DMG has no Applications link and the app is not stapled inside (M12).
- `koma.flatpak` has no version in its name (M14).
- sign-windows: add a test for an empty password with the other variables set, and keep the `io::ErrorKind` when signtool cannot start.
- check-identity parsing: unreadable files are reported as missing, `id:` is matched at line start, metainfo `<name>` is matched as text.
- cargo-packager is compiled on a cache miss.
- PFX and signtool paths are passed through `GITHUB_ENV` (paths, not secrets).
- release-check reports every git failure as "not on origin/main".
- The notarytool submission id is parsed with sed.
- Weak negative assertion in `empty_signing_identity_signs_ad_hoc`.
- `System::remove_dir_all` no longer removes files (callers pass folders).

Plan 1a (from its reviews, [PR #2](https://github.com/adhupraba/koma/pull/2)):
- Exclusion-glob matchers disagree on a trailing `dir/**`.
- Heading-slug edge cases (`_emphasis_`, entities, closing hashes, image alt text).
- Checkout `persist-credentials` in ci.yml.
- Spec wording "list ≡ exclusion regex".
- Tool versions in CONTRIBUTING are not pinned.

## How to update this file
- Update it in the same pull request as the change it describes.
- Keep "Now" and "Next action" current.
- "In flight" lists open pull requests and the active plan with its task number.
- Remove a deferred finding when it is fixed.
- Inside a plan, each task's commit ticks that task's checkboxes in the plan file, so the plan plus `git log` show the resume task. The git-ignored `.superpowers/` ledgers are local scratch, not the record.
