//! Makes the linker find Koma's own libass library before any system copy.
//!
//! Mirrors `crates/koma-ffmpeg/build.rs`: on Unix, symlinks `<FFMPEG_DIR>/lib` into `OUT_DIR`
//! so Cargo puts it ahead of pkg-config directories. Wiring only (excluded from coverage, see
//! docs/testing/coverage-exclusions.md); it selects by `cfg`, never by `if`.
//!
//! [Verify] V-108: `koma-subs/build.rs` finds the libass import library/DLL installed by
//! Meson/MSVC on Windows in `FFMPEG_DIR\lib`; Open until the 6b-2a Windows CI run; close with
//! the observed path.

// Cargo reads a build script's instructions from its output.
#![allow(clippy::print_stdout)]

#[cfg(not(unix))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::env;
    use std::path::PathBuf;

    println!("cargo::rerun-if-env-changed=FFMPEG_DIR");
    println!("cargo::rerun-if-changed=build.rs");
    let ours = env::var("FFMPEG_DIR").map_err(|error| format!("FFMPEG_DIR: {error}"))?;
    let lib = PathBuf::from(ours).join("lib");
    println!("cargo::rustc-link-search=native={}", lib.display());
    println!("cargo::rustc-link-lib=ass");
    Ok(())
}

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::path::PathBuf;
    use std::{env, fs, os};

    println!("cargo::rerun-if-env-changed=FFMPEG_DIR");
    println!("cargo::rerun-if-changed=build.rs");
    let ours = env::var("FFMPEG_DIR").map_err(|error| format!("FFMPEG_DIR: {error}"))?;
    let ours = PathBuf::from(ours).join("lib");
    let link = PathBuf::from(env::var("OUT_DIR")?).join("ffmpeg");
    // What an earlier build left, if anything: the link itself, never the folder behind it.
    let _ = fs::remove_dir_all(&link);
    os::unix::fs::symlink(ours, &link)
        .map_err(|error| format!("cannot create the link {}: {error}", link.display()))?;
    println!("cargo::rustc-link-search=native={}", link.display());
    println!("cargo::rustc-link-lib=ass");
    Ok(())
}
