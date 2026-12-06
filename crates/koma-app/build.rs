//! Build script: Windows program metadata and icon from `[package.metadata.winresource]` (ADR-0034). Wiring only
//! (excluded from coverage, see docs/testing/coverage-exclusions.md).

#![forbid(unsafe_code)]

fn main() -> std::io::Result<()> {
    // The target, not the host, decides (winresource README): the build script runs on the host.
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("icons/icon.ico");
        resource.compile()?;
    }
    Ok(())
}
