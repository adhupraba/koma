//! Makes the linker find Koma's own FFmpeg before the system's.
//!
//! A crate that asks pkg-config, such as `alsa-sys`, adds the system's library folder. Where that holds FFmpeg's development files, the
//! linker takes the version whose folder comes first. Cargo passes folders inside its target directory before all others (checked with Cargo
//! 1.95.0 on Linux, 2026-12-12), so this links Koma's folder there. Windows has no common library folder and needs nothing. Wiring only
//! (excluded from coverage, see docs/testing/coverage-exclusions.md); it selects by `cfg`, never by `if`.

// Cargo reads a build script's instructions from its output.
#![allow(clippy::print_stdout)]

#[cfg(not(unix))]
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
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
    Ok(())
}
