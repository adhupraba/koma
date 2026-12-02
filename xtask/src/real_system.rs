//! The real [`System`]: processes and files under the workspace root.
//!
//! Excluded from coverage ([coverage exclusions](../../docs/testing/coverage-exclusions.md)): it only passes
//! parameters to the standard library; every decision lives in [`crate::system`] and the checks.

use crate::system::{Captured, System};
use std::io;
use std::path::PathBuf;
use std::process::Command;

/// Runs processes and reads files relative to `root`.
pub struct RealSystem {
    root: PathBuf,
}

impl RealSystem {
    /// A system rooted at the workspace directory.
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }
}

impl System for RealSystem {
    fn capture(&mut self, program: &str, args: &[String]) -> io::Result<Captured> {
        let output = Command::new(program)
            .args(args)
            .current_dir(&self.root)
            .output()?;
        Ok(Captured {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    fn read_to_string(&self, path: &str) -> io::Result<String> {
        std::fs::read_to_string(self.root.join(path))
    }
}
