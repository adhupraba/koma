//! Build script: Windows program metadata and icon from `[package.metadata.winresource]` (ADR-0034) and
//! per-OS runtime library search paths (`DT_RUNPATH` on Linux, `LC_RPATH` on macOS). Wiring only (excluded
//! from coverage, see docs/testing/coverage-exclusions.md); it selects by `cfg`, never by `if`.

#![forbid(unsafe_code)]
// Cargo reads a build script's instructions from its output.
#![allow(clippy::print_stdout)]

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=Cargo.toml");
    println!("cargo::rerun-if-changed=icons/icon.ico");
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("icons/icon.ico");
    resource.compile()
}

#[cfg(target_os = "linux")]
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-link-arg-bin=koma=-Wl,--enable-new-dtags");
    println!("cargo::rustc-link-arg-bin=koma=-Wl,-rpath,$ORIGIN/../lib/koma:$ORIGIN/../lib");
}

#[cfg(target_os = "macos")]
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-link-arg-bin=koma=-Wl,-rpath,@executable_path/../Frameworks");
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
}
