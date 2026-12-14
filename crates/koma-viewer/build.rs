//! Compiles `ui/viewer.slint` into Rust bindings for `koma-viewer`.
#![forbid(unsafe_code)]

fn main() {
    #[allow(clippy::expect_used)] // invariant: build script fails the build on invalid Slint UI
    slint_build::compile("ui/viewer.slint").expect("compile ui/viewer.slint");

    #[cfg(target_os = "linux")]
    link_runtime_font_libs();
}

/// On Linux hosts that have `libfontconfig.so.1` and `libfreetype.so.6` without the `-dev` `.so` symlinks,
/// creates local symlinks inside `OUT_DIR` so Skia links cleanly without system dev packages.
#[cfg(target_os = "linux")]
fn link_runtime_font_libs() {
    use std::os::unix::fs::symlink;
    use std::path::{Path, PathBuf};

    let Ok(out_dir) = std::env::var("OUT_DIR") else {
        return;
    };
    let linkfix = PathBuf::from(out_dir).join("linkfix");
    let mut added = false;
    let arch_dir = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "/usr/lib/aarch64-linux-gnu",
        _ => "/usr/lib/x86_64-linux-gnu",
    };
    let search_dirs = [arch_dir, "/usr/lib64", "/usr/lib"];
    for (dev_name, runtime_name) in [
        ("libfontconfig.so", "libfontconfig.so.1"),
        ("libfreetype.so", "libfreetype.so.6"),
    ] {
        let has_dev = search_dirs
            .iter()
            .any(|dir| Path::new(dir).join(dev_name).exists());
        if has_dev {
            continue;
        }
        if let Some(target) = search_dirs
            .iter()
            .map(|dir| Path::new(dir).join(runtime_name))
            .find(|path| path.exists())
            && std::fs::create_dir_all(&linkfix).is_ok()
        {
            let link = linkfix.join(dev_name);
            let _ = std::fs::remove_file(&link);
            if symlink(&target, &link).is_ok() {
                added = true;
            }
        }
    }
    if added {
        println!("cargo:rustc-link-search=native={}", linkfix.display());
    }
}
