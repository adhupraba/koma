//! Compiles the interface, the tests' window and the theme's probe component into Rust bindings.
#![forbid(unsafe_code)]

fn main() {
    compile("ui/app.slint", false);
    compile("tests/test-window.slint", true);
    compile("tests/theme-probe.slint", false);
}

/// Writes `<name>.rs` in `OUT_DIR`. The tests find elements by their ids, which are debug information.
fn compile(file: &str, debug_info: bool) {
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles)
        .with_debug_info(debug_info);
    #[allow(clippy::expect_used)] // invariant: build script fails the build on invalid Slint UI
    slint_build::compile_with_config(file, config).expect(file);
}
