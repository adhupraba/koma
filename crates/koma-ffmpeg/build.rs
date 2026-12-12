//! Makes the linker find Koma's own FFmpeg before the system's.
//!
//! A crate that asks pkg-config, such as `alsa-sys`, adds the system's library folder. Where that holds FFmpeg's development files, the
//! linker takes the version whose folder comes first. Cargo passes folders inside its target directory before all others (checked with Cargo
//! 1.95.0 on Linux, 2026-12-12), so this links Koma's folder there.

// Cargo reads a build script's instructions from its output.
#![allow(clippy::print_stdout)]

use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-env-changed=FFMPEG_DIR");
    println!("cargo::rerun-if-changed=build.rs");
    // Windows has no common library folder.
    #[cfg(unix)]
    first_for_the_linker()?;
    Ok(())
}

#[cfg(unix)]
fn first_for_the_linker() -> Result<(), Box<dyn Error>> {
    use std::path::PathBuf;
    use std::{env, fs, os};

    let ours = PathBuf::from(env::var("FFMPEG_DIR")?).join("lib");
    let link = PathBuf::from(env::var("OUT_DIR")?).join("ffmpeg");
    if link.is_symlink() {
        fs::remove_file(&link)?;
    }
    os::unix::fs::symlink(ours, &link)?;
    println!("cargo::rustc-link-search=native={}", link.display());
    Ok(())
}
