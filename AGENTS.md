# AGENTS.md — rules for every contributor (human or AI)

Koma is an MIT-licensed, Rust-first desktop video player (Windows, macOS, Linux) with a premium
media-player feature set and its own look: the **Marquee** design, defined in the
[design source](docs/design/README.md). **Read [docs/README.md](docs/README.md) first**, then
the [owner requirements](docs/requirements/owner-requirements.md), the
[design doc](docs/superpowers/specs/2026-12-01-koma-design.md) and the [ADR index](docs/adr/README.md).
Do not read the whole codebase to orient yourself — the docs exist so you don't have to.

## 1. Non-negotiables (owner requirements)
1. **Quality first:** playback, UI, UX, animations and transitions are the top priority. Never trade them
   away for convenience.
2. **Look and feel = the [design source](docs/design/README.md)**: the [UI spec](docs/design/ui-spec.md),
   [theme tokens](docs/design/theme-tokens.md) and the [interactive mock-up](docs/design/mockup/README.md) of the
   Marquee design, locked by the owner ([ADR-0024](docs/adr/0024-marquee-visual-design.md)). Never invent behaviour
   they contradict. Never name, imitate the branding of, or reuse assets (names, logos, icons, artwork, text)
   from any other product — in the app, the repository, commit messages or release notes; never commit
   reference screenshots or third-party artwork. Product references and their analysis live only in the
   git-ignored `docs/private/` folder.
3. **Rust-first.** FFI only per [ADR-0002](docs/adr/0002-rust-first-ffi-policy.md), with zero-copy, no
   per-frame allocation, and `unsafe` only in the crates/modules allowed by [ADR-0019](docs/adr/0019-workspace-and-crate-boundaries.md).
4. **100% functional coverage** ([ADR-0008](docs/adr/0008-testing-and-coverage.md),
   [ADR-0045](docs/adr/0045-gpu-code-tested-against-a-reference.md)): tests first; coverage and mutation gates
   must pass; GPU/shader code is tested against an `f64` CPU reference on a real adapter (no golden images,
   never skipped); exclusions only for logic-free adapters listed in
   [coverage-exclusions.md](docs/testing/coverage-exclusions.md). Misusing exclusions is a defect.
5. **PR-branch development into `main`** ([ADR-0047](docs/adr/0047-pr-branch-workflow.md), superseding
   [ADR-0011](docs/adr/0011-trunk-based-development.md)): every change is developed on a branch from `main`
   and reaches `main` only through a squash-merged pull request. Batch related plan tasks into PRs sized for
   the per-shard mutation budget ([ADR-0050](docs/adr/0050-mutation-budget-900-s-and-in-place-ci.md),
   [ADR-0054](docs/adr/0054-cargo-test-with-fail-fast-for-every-mutant.md)). Eleven CI checks are listed in the
   committed `.github/rulesets/main-protection.json` and the live ruleset (updated 2026-12-31, id 28830149):
   `gate` and `package` on Linux and Windows x86_64 and arm64; `mutants` on Linux x86_64 and Windows x86_64
   only (the arm64 gate jobs run `cargo xtask ci --no-mutants`, and the x64 gate jobs run it with `--shard 0/2`);
   and `flatpak`
   ([ADR-0044](docs/adr/0044-flatpak-check-on-every-pull-request.md),
   [ADR-0077](docs/adr/0077-linux-and-windows-arm64-support.md)). A recorded independent review
   ([ADR-0036](docs/adr/0036-review-requirement-with-one-maintainer.md)) is also required. macOS is off in
   pull-request CI by owner request (2026-12-23; restoring it needs `gate / macos`, `mutants / macos` and
   `package / macos` back in CI and the ruleset; [docs/progress.md](docs/progress.md)).
6. **Don't over-engineer:** simplest design that meets the quality bar. No trait without ≥2 implementations
   (a needed test fake counts). No speculative configuration. Complex only where quality demands it.
7. **Theme tokens only** ([ADR-0007](docs/adr/0007-centralised-theme-tokens.md)): no colour, length or
   duration literals outside `crates/koma-ui/ui/theme/`.
8. **MIT-compatible dependencies only** ([ADR-0010](docs/adr/0010-licensing-policy.md)); no GPL/AGPL. Slint is
   allowed only under its Royalty-free 2.0 licence (explicit exception) — never resolve a `cargo deny` failure
   by allowing GPL-3.0. Crate-scoped exceptions in `deny.toml` (`ffmpeg-sys-next` `WTFPL` per
   [ADR-0033](docs/adr/0033-ffmpeg-raw-bindings.md); `libfuzzer-sys` `NCSA` for `fuzz/` only per
   [ADR-0039](docs/adr/0039-ncsa-for-the-fuzz-crate.md)) require an ADR. Keep `AboutSlint` and third-party
   notices reachable from a top-level menu.
9. **No hallucination:** verify facts (APIs, licences, crate features, measurements) from sources before
   relying on them and record checked external facts with a date; mark unverified assumptions **[Verify]** in
   docs; never present a guess as a fact.
10. **Privacy:** never put personal data in the repository — e-mail addresses, absolute home paths with user
   names, the owner's media file names, library contents, or AI chat session links (`claude.ai/code/session_…`,
   `Claude-Session:` trailers). Use synthetic examples.

## 2. Workflow for any change
1. Start from [docs/progress.md](docs/progress.md), then read the relevant docs/ADRs and the target crate's
   `README.md`. Create a branch from `main` (when using extra git worktrees, place them on disk outside `/tmp`,
   run gates with `TMPDIR` on disk, and symlink `.ffmpeg` to the main checkout so builds do not hit tmpfs limits).
2. Settle open design questions upfront before writing code; new features follow brainstorm → spec
   (`docs/superpowers/specs/`) → plan (`docs/superpowers/plans/`, batched into PR-sized chunks within the
   mutation budget) → test-driven implementation → verification. If the change alters architecture, a policy,
   or adds a notable dependency → write or supersede an ADR first.
3. Write failing tests for the behaviour → implement → refactor, with a spec/quality review per task. Write
   code, commit messages, PRs, docs and ADRs in normal, complete English (terse chat styles do not apply to
   repository content).
4. Stage new `.rs` files (`git add`) and run `cargo xtask ci` (fmt, clippy, exclusions check, token lint, docs
   check, identity check, `cargo deny`, coverage, doc tests, mutants on diff). `cargo xtask ci` requires a
   current FFmpeg build (`cargo xtask ffmpeg build`; direct `cargo` runs on FFmpeg crates need
   `eval "$(cargo xtask ffmpeg env)"`). Before opening or updating a PR, run `cargo xtask ci --base origin/main`.
   On Linux, also run `cargo xtask windows --base origin/main` and `cargo xtask macos` first
   ([ADR-0069](docs/adr/0069-local-windows-and-macos-checks.md); `cargo xtask cross-setup` once): they find most Windows and
   macOS failures before CI does.
   Before claiming anything is done, report the actual `cargo xtask ci` output. Generated code (Slint output,
   bindgen) is excluded from coverage by path and listed in the exclusions file.
5. Update docs in the PR: [docs/progress.md](docs/progress.md) (status and deferred findings), crate READMEs,
   architecture overview, ADR index, roadmap status, [docs/verify-register.md](docs/verify-register.md), and
   glossary terms.
6. Commit following §6, open the pull request using [the PR template](.github/PULL_REQUEST_TEMPLATE.md) (with
   the gate summary), and record an independent whole-branch review as a PR comment
   ([ADR-0036](docs/adr/0036-review-requirement-with-one-maintainer.md)). Once all required checks are green and
   the review comment is posted, AI agents may squash-merge the PR directly
   ([ADR-0047](docs/adr/0047-pr-branch-workflow.md)); release tags and non-draft releases require owner approval.
7. On the owner's Linux desktop, send a notification (`notify-send "Koma" "<short reason>"`) when an AI agent
   is waiting on owner input or finishes a long autonomous run.

## 3. Rust rules
- Edition 2024; toolchain pinned in `rust-toolchain.toml`; `Cargo.lock` committed; workspace-level `[lints]`
  (clippy `all` + selected `pedantic`), warnings are errors. Slint uses a tilde version requirement while its
  unstable wgpu and winit features are enabled.
- Enforce in non-test code: `clippy::unwrap_used`, `clippy::expect_used`, `clippy::panic`, `clippy::todo`,
  `clippy::unimplemented`, `clippy::dbg_macro`, `clippy::print_stdout`, `clippy::print_stderr` (deny). Tests
  relax these via `clippy.toml` (`allow-unwrap-in-tests`, `allow-expect-in-tests`, `allow-panic-in-tests`,
  `allow-dbg-in-tests`, `allow-print-in-tests`) or a module-level `#[allow]` on `#[cfg(test)]` modules.
- Errors: `thiserror` in libraries, `anyhow` only in `koma-app` and `xtask`. No `unwrap`/`expect`/`panic!` in
  non-test code except documented invariants (`expect("invariant: …")`) reviewed as such.
- `unsafe`: crates allowed to contain it use `#![deny(unsafe_code)]` and put a justified
  `#[allow(unsafe_code)]` on the one module that needs it (`forbid` can't be overridden per module); every
  `unsafe` block has a `// SAFETY:` comment; crates that include generated Slint code
  (`koma-ui`, `koma-viewer`) use `#![deny(unsafe_code)]` at the root, allow it only on the module that includes that
  code, and put `#![forbid(unsafe_code)]` in every other module
  ([ADR-0059](docs/adr/0059-unsafe-in-generated-slint-code.md)); all other crates use `#![forbid(unsafe_code)]`.
- Async: never block in async code (use `spawn_blocking`); never block the UI thread (no IO, DB, decode,
  network, heavy computation).
- Hot paths (decode, render, audio callback): no allocation per frame/buffer, no locks in the audio
  callback (lock-free SPSC), no logging per frame above `trace`.
- Public items documented (`missing_docs` for library crates); examples in docs compile.
- Prefer std and small, well-maintained crates; new dependency → check licence (`cargo deny`), maintenance,
  pure-Rust alternatives; notable ones get an ADR.
- Logging via `tracing`; no `println!` in library code.

## 4. UI rules
- Screens/components in `.slint`; state in Rust view-models (unit-tested); Slint components tested with the
  headless testing backend.
- Every interactive element: focusable in the focus engine, visible focus ring, accessible label, reachable
  by keyboard/gamepad ([ADR-0013](docs/adr/0013-input-model-and-focus.md)).
- Motion uses `Motion` tokens ([ADR-0016](docs/adr/0016-motion-system.md)); reduced motion turns every animation off.
- Lists/grids are virtualised (`Shelf` and `Grid` create only the items near the visible part,
  [ADR-0060](docs/adr/0060-grids-create-their-own-cells.md)); artwork is loaded asynchronously with placeholder
  + crossfade.
- User-visible strings go through Fluent (`.ftl`) keys, supplied to Slint from Rust, not `@tr` ([i18n](docs/i18n.md)).
- `.slint` files hold no decision logic beyond binding view-model properties (coverage cannot measure it).
- Menus, sheets, tooltips and toasts are Koma-drawn in-window overlays, not `PopupWindow`, `ContextMenuArea` or
  `Tooltip` ([slint-mapping.md](docs/design/slint-mapping.md)).
- Video and glass over video follow [ADR-0025](docs/adr/0025-video-and-ui-composition.md) (phase 1: one layer, real
  blur, SDR output; keep its rules for later HDR output). Shaders and GPU rendering are tested against an `f64`
  CPU reference on a real adapter (no golden images, never skipped;
  [ADR-0045](docs/adr/0045-gpu-code-tested-against-a-reference.md)).
- Build screens to the UI spec and match the mock-up. A new screen or state is added to the UI spec and the
  mock-up first; if they disagree, the spec wins and the mock-up is fixed in the same change.
- The mock-up uses only techniques listed in [slint-mapping.md](docs/design/slint-mapping.md); keep it that way.

## 5. Spikes and fuzzing
Throwaway experiments live in the git-ignored `spikes/` folder (excluded in the root `Cargo.toml`), outside
the workspace and the gates, and are never committed ([ADR-0022](docs/adr/0022-spikes-outside-the-gated-workspace.md)). Record every spike's
question, setup, measurements and outcome in an ADR. Rewrite production code test-first; never copy spike
code in wholesale. Fuzz targets live in `fuzz/` (also excluded in the root `Cargo.toml`, running on a dated
nightly toolchain per [ADR-0026](docs/adr/0026-security-model.md) and
[ADR-0039](docs/adr/0039-ncsa-for-the-fuzz-crate.md)).

## 6. Commit messages (mandatory)
Every commit message (branch commits and PR squash commit messages) must be **crisp and concise**. Follow these rules exactly:
1. **Subject line:** Conventional Commits `type(scope): summary` — imperative mood, lowercase, no trailing
   period, **≤ 50 characters** (hard limit 72). Types: `feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `build`,
   `ci`, `chore`.
2. **Body (optional):** a blank line, then **at most 5 bullets** (4 is usually enough). Each bullet is one short
   line (≤ 72 characters) saying what changed and, only when not obvious, why.
3. **Plain words only:** no verbose jargon, buzzwords, marketing, filler ("this commit", "various
   improvements"), line-by-line restatement of the diff, file lists or emojis. Never write e-mail addresses
   or other personal data in a commit message (author metadata is set by git config).
4. **Trailers** (e.g. `Co-Authored-By:`) go last, after a blank line, and do not count as bullets.
5. If the change can't be described in a short subject plus ≤ 5 bullets, the commit is too big — split it.

Good:
```
feat(player): add accurate seek on scrub release

- decode and drop frames until the target pts
- keep keyframe seek while dragging
- cover both paths with state-machine tests
```
Bad: `feat: implemented comprehensive enhancements to the playback subsystem leveraging a robust…`

## 7. Never
- Commit secrets/API keys, `.env`, reference screenshots, third-party artwork, personal data, or media files
  that are not redistributable.
- Put AI chat session links (`claude.ai/code/session_…`, `Claude-Session:` trailers or equivalent) in commit
  messages, PR descriptions or public comments.
- Force-push PR branches (`--force` / `--force-with-lease`); keep pushes fast-forward.
- Change display modes (`gdctl set`) or launch fullscreen GPU runs on the owner's desktop without asking first.
- Add GPL/AGPL code or FFmpeg `--enable-gpl`/`--enable-nonfree`.
- Use `#[allow(...)]` without a comment justifying it.
- Skip or weaken a gate to make a commit pass.
- Use a local image file as artwork unless it has a recognised artwork name (see design doc §8.4).
- Add telemetry ([ADR-0018](docs/adr/0018-no-telemetry.md)), or log personal data or secrets unredacted
  ([ADR-0028](docs/adr/0028-diagnostics-without-telemetry.md)).
- Discuss a vulnerability in public; follow [SECURITY.md](SECURITY.md).

## 8. Knowledge capture
- Decisions → ADR (`docs/adr/`, lifecycle in ADR-0001): Proposed ADRs may be edited; Accepted ADRs are only
  superseded by new ones.
- Design specs → `docs/superpowers/specs/YYYY-MM-DD-<topic>-design.md`; plans → `docs/superpowers/plans/`.
- Every crate: `README.md` with purpose, public API, invariants, how to test.
- Facts learned the hard way (driver quirks, API gotchas) → the relevant crate README or design doc
  section, with date and source.
- Every open **[Verify]** has a row in [docs/verify-register.md](docs/verify-register.md); add the row with the
  marker and close it when the fact is confirmed.

## 9. Reference material (local only)
Reference captures live outside the repository; their locations and analysis are in the git-ignored
`docs/private/` folder on the owner's machines.
Analyse large videos token-efficiently: decode to small frames locally (e.g. GStreamer), detect motion,
inspect contact sheets — never load raw media into an AI context.
