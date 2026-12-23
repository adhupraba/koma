//! Compiles the theme's probe component, which only the tests use, into Rust bindings.
#![forbid(unsafe_code)]

fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    #[allow(clippy::expect_used)] // invariant: build script fails the build on invalid Slint UI
    slint_build::compile_with_config("tests/theme-probe.slint", config).expect("theme-probe.slint");
}
