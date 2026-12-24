# koma-features

No code. Its manifest makes `cargo test -p <crate>` resolve third-party crates exactly as `cargo test --workspace`
does, so a per-crate build (every mutant and every mutation baseline) reuses what the workspace build made
([ADR-0055](../../docs/adr/0055-shared-test-build.md)).

## Public API
None.

## Invariants
- Other crates depend on it under `[dev-dependencies]` only, so the program and its packages gain no features. Tests
  and examples of a crate do get them.
- It adds no crate or version to `Cargo.lock` that the workspace does not already use. `cargo xtask check-features`, part
  of `cargo xtask ci`, fails on an entry that no other package depends on.
- Every workspace crate has the dev-dependency; a new crate needs it too.

## How to test
After a change of dependencies, run this for each crate. It must compile workspace crates only:

```sh
cargo test --workspace --no-run
cargo test -p <crate> --tests --no-run
```

A third-party crate in the second output means one of two differences. Add it here with the version and features that
`cargo tree --workspace -e normal,build,dev -f '{p} {f}'` shows:

- its features differ: list it under `[dependencies]`, or `[build-dependencies]` for a crate that only build scripts
  and procedural macros use;
- the workspace uses it both in the program and in build scripts, and this build only in build scripts: list it under
  `[dependencies]`. Cargo passes `-C lto=off` to the shared build only, so the two are not interchangeable.

`cargo remove` also deletes `[profile.dev.package.…]` entries from the root `Cargo.toml` when it finds no workspace member that
depends on the crate directly, such as those of `naga` and `wgpu-core` (Cargo 1.95.0, seen 2026-12-24). Check the diff after using it.

Entries for one operating system go in its `[target.'cfg(…)'.…]` table. After a major version bump of a dependency,
update or remove the old entry, or both versions are built.
