# Contributing to Koma

Thank you for your interest. Koma is at the start of phase 1 of the [roadmap](docs/roadmap.md): the workspace and
its gates exist, and the application crates follow.

## Read first
- [AGENTS.md](AGENTS.md) is the rulebook for every contributor, human or AI: non-negotiables, workflow, Rust and UI
  rules, commit messages.
- [docs/README.md](docs/README.md) is the knowledge base: owner requirements, design doc, ADRs, design source.
- [Code of Conduct](CODE_OF_CONDUCT.md).

## Licence of contributions
Koma is MIT-licensed. By contributing you agree that your contribution is licensed under the same
[MIT licence](LICENSE). Do not add code or assets under other licences except dependencies allowed by
[ADR-0010](docs/adr/0010-licensing-policy.md).

## Development setup
- Rust: install `rustup`; `rust-toolchain.toml` pins the toolchain and `rustup` installs it automatically.
- Gate tools: `cargo install --locked cargo-llvm-cov cargo-mutants cargo-deny` (CI pins the versions in
  `.github/workflows/ci.yml`). The mutation gate runs every mutant's tests with `cargo test`, stopping at the first
  failing test ([ADR-0054](docs/adr/0054-cargo-test-with-fail-fast-for-every-mutant.md)).
- Sound, on Linux: `sudo apt install libasound2-dev`. `koma-audio` needs it to build, also when a sound server runs.
- FFmpeg and libass: Koma builds its own LGPL FFmpeg 9.1, dav1d and the pinned libass stack from pinned sources
  ([ADR-0038](docs/adr/0038-ffmpeg-build-adds-libswresample.md), superseding ADR-0032), so install the build tools once, then run the build.
  - Linux: `sudo apt install nasm meson ninja-build zlib1g-dev patch pkg-config libclang-dev libva-dev libdrm-dev
    libfontconfig1-dev libfreetype-dev libharfbuzz-dev libfribidi-dev` (plus `curl`, `tar`, `make`
    and a C compiler; Vulkan 1.4 headers are pinned in `xtask/ffmpeg.toml`).
  - macOS: the Xcode command line tools (`xcode-select --install`; bindgen should find libclang in them, unconfirmed:
    **[Verify]** V-84; `brew install llvm` is the documented fallback), then `brew install meson ninja pkgconf`.
    Use the Xcode command line tools' `/usr/bin/patch` (Homebrew has no `patch` formula). No `nasm` is required:
    on arm64 libass's assembly uses the compiler and its `configure.ac` skips the nasm check.
  - Windows: Visual Studio with the C++ tools and CMake (the x64 tools, or the arm64 tools for a native Windows arm64
    build), `pip install meson ninja`, and MSYS2 (default folder
    `C:\msys64`; set `KOMA_MSYS2` to its folder if it is elsewhere). Install the MSYS2 packages for the architecture,
    in an MSYS2 shell:
    - x64: `pacman -S --noconfirm --needed make pkgconf nasm diffutils patch mingw-w64-ucrt-x86_64-pkgconf`
    - arm64: `pacman -S --noconfirm --needed make pkgconf nasm diffutils patch mingw-w64-clang-aarch64-pkgconf`

    From PowerShell, call `C:\msys64\usr\bin\pacman.exe` with the same arguments, choosing the arm64 command on
    Windows on Arm (CI chooses by `$env:RUNNER_ARCH -eq 'ARM64'`). MSYS2's `pkgconf` serves FFmpeg's MSYS shell,
    while the native program that `build.rs` selects via `PKG_CONFIG` for Meson is `C:\msys64\ucrt64\bin\pkgconf.exe`
    on x64 and `C:\msys64\clangarm64\bin\pkgconf.exe` on arm64 (and Meson receives the native prefix pkg-config path).
    Rename `C:\msys64\usr\bin\link.exe` to `link.exe.msys2`, because it hides the MSVC linker. Run the build from a
    Developer PowerShell for Visual Studio (the x64 shell, or the arm64 Developer PowerShell / `-arch=arm64
    -host_arch=arm64` for a native arm64 build), and do not run the gate from Git Bash with an MSVC environment
    loaded (rustc would pick Git's `link`). Windows arm64 also needs LLVM's `clang` and `clang-cl` on `PATH` (the
    `windows-11-arm` runner has LLVM 22.1.8, Apache-2.0 with LLVM exception, checked 2026-12-31 in
    [design §2](docs/superpowers/specs/2026-12-31-arm64-ci-packaging-design.md#2-constraints-and-facts-checked-2026-12-31)):
    FFmpeg is configured with `--arch=aarch64 --as=clang`, dav1d builds with `CC=clang-cl` (restored to `cl` before
    FFmpeg), and libass's aarch64 `.S` files are assembled with `clang --target=arm64-pc-windows-msvc` by Koma's
    `koma-clang-arm64-asm` patch; no GPL `gas-preprocessor.pl` is used
    ([ADR-0077](docs/adr/0077-linux-and-windows-arm64-support.md)). On Windows arm64, set
    `RUSTFLAGS='-C linker=rust-lld'` for `cargo xtask ci` (PowerShell: `$env:RUSTFLAGS = '-C linker=rust-lld'`;
    bash: `RUSTFLAGS='-C linker=rust-lld' cargo xtask ci`); package builds do not need it. Only the coverage gate
    fails without it:
    LLVM's Windows runtime padding-handling defect exposed by `link.exe`'s three-byte `.lprfn` gap leaves profraw
    symbol names empty, while `rust-lld` writes readable profiles (confirmed 2026-12-31 in run 52979423655,
    12m46s; V-138 closed).
    `ffmpeg-sys-next` runs bindgen, which needs LLVM's libclang: `winget install LLVM.LLVM`, and set `LIBCLANG_PATH`
    to its `bin` folder if bindgen does not find it.
  - libclang is for bindgen, which `ffmpeg-sys-next` runs when `koma-ffmpeg` builds. Sources: the [bindgen requirements](https://rust-lang.github.io/rust-bindgen/requirements.html)
    and the [clang-sys README](https://github.com/KyleMayes/clang-sys#environment-variables), checked 2026-12-10.
  - Clone Koma to a path without whitespace (not `C:\Users\a b\koma` or `/home/a b/koma`): FFmpeg's `configure`
    splits the pkg-config flags at spaces, so `cargo xtask ffmpeg build` refuses such a path before it downloads anything.
  - `cargo xtask ffmpeg build` downloads the pinned sources, checks their hashes and builds FFmpeg 9.1 plus the
    libass stack into `.ffmpeg/install`. Linux builds only libass against the system fontconfig, FreeType, HarfBuzz
    and FriBidi; Windows and macOS build the whole stack as shared libraries (Windows with Meson and MSVC, macOS
    with Meson for FreeType, HarfBuzz and FriBidi and autotools for libass), with `--wrap-mode=nofallback` on every
    libass-stack Meson setup (FreeType, HarfBuzz, FriBidi, and libass on Windows) so no unpinned fallback is used. The first run takes a few minutes on a CI runner (4 to 7 minutes on
    2026-12-09) and longer on slower machines; later runs do nothing until `xtask/ffmpeg.toml` changes.
    `cargo xtask ci` refuses to run without a current build.
  - For a plain `cargo test` or `cargo build` of a crate that links FFmpeg, set the environment first:
    `eval "$(cargo xtask ffmpeg env)"` (POSIX shells; on Windows the command prints PowerShell lines).
- Regenerating the committed test clips of `koma-ffmpeg` (`sh crates/koma-ffmpeg/tests/media/generate.sh`, rarely needed)
  takes a system `ffmpeg` with the encoders libx264, libx265, libaom-av1, libopus, aac, ac3, flac, srt and png; it is
  used only as a tool ([sample media](docs/testing/sample-media.md#generated-test-clips-committed)).
- Fuzzing (optional; [ADR-0026](docs/adr/0026-security-model.md)): `rustup toolchain install nightly-2026-12-10 --profile minimal`
  and `cargo install --locked cargo-fuzz@0.13.2`, then `eval "$(cargo xtask ffmpeg env)"` and
  `cargo +nightly-2026-12-10 fuzz run demux -- -max_total_time=60` from the repository root; the targets, seeding
  and what to do with a crash are in [`fuzz/README.md`](fuzz/README.md).
- API keys for local builds: copy `.env.example` to `.env` and fill in your own keys; never commit them
  ([ADR-0009](docs/adr/0009-api-keys.md)). Without keys, only the online features are disabled.
- Before every commit: `git add` new files, then `cargo xtask ci` (format, lint, tests, coverage, mutation testing
  on the diff, token lint, licence and advisory checks, docs checks). All gates must pass; the order and the
  rules of each are in the [testing strategy](docs/testing/strategy.md#2-gates-run-by-cargo-xtask-ci-before-every-commit-repeated-in-ci).
- On Linux, `cargo xtask windows` and `cargo xtask macos` check the code for the other two systems before you push, with Wine and
  `cargo-zigbuild`; `cargo xtask cross-setup` prepares them and names what is missing
  ([what they cover](docs/testing/strategy.md#checks-for-windows-and-macos-on-linux)).

## Packaging locally
`cargo xtask package` builds and checks the installers for the OS and architecture you run it on (Linux and Windows
x86_64 and arm64; macOS arm64). It checks the architecture too: the `.deb` `Architecture` field (`amd64`/`arm64`),
the AppImage name (`_x86_64`/`_aarch64`), the NSIS name (`_x64`/`_arm64-setup.exe`) and on Windows the installed
`koma.exe` PE machine (`0x8664`/`0xAA64`). The Windows arm64 installer is an x86 NSIS stub wrapping the arm64 app;
Flatpak is Linux x86_64 only ([ADR-0077](docs/adr/0077-linux-and-windows-arm64-support.md)). Install the packager
once: `cargo install --locked cargo-packager@0.11.8`. Besides it, the command calls these host tools:
- Linux: `dpkg-deb` (checks the `.deb`), `curl` and `sha256` tooling for the pinned build tools. It runs the built
  AppImage to check `--version`.
- macOS: `codesign` and `hdiutil` (ad hoc signing when no signing identity is given).
- Windows: the system `tar.exe` (unpacks the pinned NSIS files) and PowerShell. It **installs Koma silently for the
  current user** (`%LOCALAPPDATA%\Koma`) to check the result.

## Continuous integration
- `.github/workflows/ci.yml` runs `cargo xtask ci` on Linux and Windows x86_64 and arm64 for every pull request
  (mutation testing covers the diff from the base branch) and for every push to `main` (the last commit). The arm64
  gate jobs (`gate / linux-arm64`, `gate / windows-arm64`) run `cargo xtask ci --no-mutants`: every gate except
  mutation testing, with no arm64 mutants jobs ([ADR-0077](docs/adr/0077-linux-and-windows-arm64-support.md)). On
  x86_64 the mutants are split in two shards ([ADR-0050](docs/adr/0050-mutation-budget-900-s-and-in-place-ci.md)):
  `gate / linux-x64` and `gate / windows-x64` run every gate with the first shard, `mutants / linux-x64` and
  `mutants / windows-x64` run `cargo xtask mutants` with the second. The committed and live rulesets list the same
  eleven checks: four gate checks, two mutants checks on x86_64 only, four package checks and `flatpak`. macOS is
  off in pull-request CI since 2026-12-23 by owner request (see
  [docs/progress.md](docs/progress.md)); `release.yml` still builds on macOS for tags and dry runs.
- `.github/workflows/package.yml` runs `cargo xtask package` on `linux-x64` (`ubuntu-22.04`), `linux-arm64`
  (`ubuntu-22.04-arm`), `windows-x64` (`windows-latest`) and `windows-arm64` (`windows-11-arm`) (setup in
  `.github/actions/prepare-packaging`) and uploads the installers as `koma-<label>` artefacts for 14 days. Its four
  checks (`package / linux-x64`, `package / linux-arm64`, `package / windows-x64`, `package / windows-arm64`) are
  listed in the committed ruleset. `.github/workflows/flatpak.yml` builds, validates and smoke-tests the x86_64
  Flatpak bundle (`koma-flatpak`) on every pull request and push to `main`; its `flatpak` check is listed in the
  committed ruleset ([ADR-0044](docs/adr/0044-flatpak-check-on-every-pull-request.md)). The package checks
  (`package` per OS under the previous names) have been required since 2026-12-06, `mutants` (per OS,
  [ADR-0050](docs/adr/0050-mutation-budget-900-s-and-in-place-ci.md)) and `flatpak` since 2026-12-13. The
  architecture-qualified names and arm64 checks were added to the committed `.github/rulesets/main-protection.json`
  and applied to the live ruleset (id 28830149) on 2026-12-31 ([ADR-0077](docs/adr/0077-linux-and-windows-arm64-support.md));
  the API verified 11 required contexts.
- `.github/workflows/scheduled.yml` checks RustSec advisories daily (a failure opens an `advisory` issue), and weekly
  runs `cargo xtask mutants-full` in six shards and each fuzz target for 10 minutes (crashing inputs are uploaded as the
  `fuzz-artifacts` artefact).
- Dependabot proposes grouped Cargo and GitHub Actions updates weekly; Slint, wgpu and Skia are upgraded by hand.

## Repository settings
Two rulesets protect `main` ([ADR-0047](docs/adr/0047-pr-branch-workflow.md), superseding [ADR-0011](docs/adr/0011-trunk-based-development.md)); their definitions live in
`.github/rulesets/` and a repository admin applies a changed file with
`gh api --method POST repos/adhupraba/koma/rulesets --input .github/rulesets/<file>.json` (or `--method PUT` on
`repos/adhupraba/koma/rulesets/<id>` to update one).
- `main-protection.json`: no bypass; no deletion or force push, linear history, changes only through pull requests
  merged by squash (so every commit on `main` passed the required gates on Linux and Windows x86_64 and arm64) with
  resolved review threads, and eleven checks from GitHub Actions (app 15368), run on the latest base:
  `gate / linux-x64`, `gate / linux-arm64`, `gate / windows-x64`, `gate / windows-arm64`,
  `mutants / linux-x64`, `mutants / windows-x64`, `package / linux-x64`, `package / linux-arm64`,
  `package / windows-x64`, `package / windows-arm64`, and `flatpak`. The committed ruleset lists these eleven checks
  and matches the live `main protection` ruleset (id 28830149), updated on 2026-12-31 and verified through the API
  (active, no bypass actors, 11 required contexts). Previously the live ruleset required seven checks (`gate`,
  `mutants` and `package` on Linux and Windows, plus `flatpak`; required from 2026-12-06 for `gate` and `package`
  per OS, and from 2026-12-13 for `mutants`
  ([ADR-0050](docs/adr/0050-mutation-budget-900-s-and-in-place-ci.md)) and
  `flatpak` ([ADR-0044](docs/adr/0044-flatpak-check-on-every-pull-request.md))); the architecture-qualified names
  and the arm64 gate and package checks were applied on 2026-12-31
  ([ADR-0077](docs/adr/0077-linux-and-windows-arm64-support.md)). macOS checks are not in the committed or live
  ruleset while macOS CI is off; to restore them, add `gate / macos`, `mutants / macos` and `package / macos` to
  the committed ruleset, move the live ruleset, and uncomment the macOS matrix entries
  ([docs/progress.md](docs/progress.md)).
- `code-owner-review.json`: one approval on every pull request, from a code owner when it touches a path in
  `.github/CODEOWNERS`, dismissed by new pushes; repository admins (role 5) may bypass it on pull requests only; the
  bypass never covers the checks of `main-protection.json`. **It is disabled since 2026-12-06**
  ([ADR-0036](docs/adr/0036-review-requirement-with-one-maintainer.md)): one person has write access and the author
  cannot approve their own pull request. The independent review is still recorded on every pull request. To enable it
  again, run `gh api --method PUT repos/adhupraba/koma/rulesets/28830150 -f enforcement=active`.
- Environment `release` (created 2026-12-06): the owner is the required reviewer, and deployments are allowed only
  from branch `main` and tags `v*`. The `package` jobs of `release.yml` run in it, so every release run waits for that approval.
  A manual run (`workflow_dispatch`) is always a dry run that keeps the files as an artefact; the first one (run
  47668286724 on 2026-12-06) succeeded.
- Field names checked on 2026-12-03 against GitHub's REST description
  (`github/rest-api-description`, `descriptions/api.github.com/api.github.com.json`, schemas
  `repository-ruleset-bypass-actor`, `repository-rule-pull-request`, `repository-rule-required-status-checks`).
- Applied on 2026-12-06 (ruleset ids 28830149 and 28830150). Checked the same day: GraphQL
  `bypassActors.repositoryRoleName` names role 5 `admin`, and the REST API reports `current_user_can_bypass:
  never` for "main protection". GitHub adds `require_extra_approval_for_unattributed_changes: true` to each
  `pull_request` rule; it only affects pull requests that Copilot opens without a human collaborator.

## Making a change
1. Read the relevant docs and ADRs; for an architecture or policy change, write or supersede an ADR first.
2. Write failing tests, then the code (100 % functional coverage, [ADR-0008](docs/adr/0008-testing-and-coverage.md)).
3. Update the docs in the same change, including [docs/progress.md](docs/progress.md).
4. Commit messages follow AGENTS.md §6, and so does the squash commit message of the pull request.
5. Every change, the maintainers' included, is developed on a PR branch and reaches `main` through a squash-merged
   pull request; the template lists the checks, and CI runs the gate on Linux and Windows x86_64 and arm64 (arm64
   without mutation testing) and packages the four pull-request installers (release CI also packages macOS)
   ([ADR-0047](docs/adr/0047-pr-branch-workflow.md),
   [ADR-0077](docs/adr/0077-linux-and-windows-arm64-support.md)). macOS is off in pull-request CI by owner request
   ([docs/progress.md](docs/progress.md)).

## Please never
- commit personal data, reference screenshots, third-party artwork or media files;
- name or imitate other products in code, docs or commit messages;
- add GPL or AGPL code.

## Reporting problems
- Bugs and feature ideas: use the issue templates. For bugs, attach the diagnostics bundle from Settings → About
  once it exists, and check it first.
- Security problems: follow [SECURITY.md](SECURITY.md), never a public issue.
