//! Build script: Windows program metadata and icon from `[package.metadata.winresource]` (ADR-0034). Wiring only
//! (excluded from coverage, see docs/testing/coverage-exclusions.md); it selects by `cfg`, never by `if`.

#![forbid(unsafe_code)]

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("icons/icon.ico");
    resource.compile()
}

#[cfg(not(windows))]
fn main() {}
