//! `cargo xtask` entry point: wiring only (excluded from coverage, see docs/testing/coverage-exclusions.md).

#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    xtask::run(
        &args,
        &mut xtask::RealSystem::new(std::path::Path::new(root)),
        &mut std::io::stdout(),
    )
}
