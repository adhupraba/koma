//! The real [`System`]: processes and files under the workspace root.
//!
//! Excluded from coverage ([coverage exclusions](../../docs/testing/coverage-exclusions.md)): it only passes
//! parameters to the standard library; every decision lives in [`crate::system`] and the checks.

use crate::system::{Captured, RunOutcome, System};
use std::io;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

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
    fn run(&mut self, program: &str, args: &[String]) -> io::Result<RunOutcome> {
        let started = Instant::now();
        let status = Command::new(program)
            .args(args)
            .current_dir(&self.root)
            .status()?;
        Ok(RunOutcome {
            success: status.success(),
            elapsed: started.elapsed(),
        })
    }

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

    fn write(&mut self, path: &str, contents: &str) -> io::Result<()> {
        let path = self.root.join(path);
        std::fs::create_dir_all(path.parent().unwrap_or(&self.root))?;
        std::fs::write(path, contents)
    }

    fn read_bytes(&self, path: &str) -> io::Result<Vec<u8>> {
        std::fs::read(self.root.join(path))
    }

    fn create_dir_all(&mut self, path: &str) -> io::Result<()> {
        std::fs::create_dir_all(self.root.join(path))
    }

    fn remove_path(&mut self, path: &str) -> io::Result<()> {
        let path = self.root.join(path);
        match std::fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
            Ok(metadata) if metadata.is_dir() => std::fs::remove_dir_all(path),
            Ok(_) => std::fs::remove_file(path),
        }
    }

    fn copy(&mut self, from: &str, to: &str) -> io::Result<()> {
        let to = self.root.join(to);
        std::fs::create_dir_all(to.parent().unwrap_or(&self.root))?;
        std::fs::copy(self.root.join(from), to).map(|_| ())
    }

    fn env_var(&self, key: &str) -> Option<String> {
        std::env::var(key).ok()
    }

    fn list_dir(&self, path: &str) -> io::Result<Vec<String>> {
        let mut names = std::fs::read_dir(self.root.join(path))?
            .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
            .collect::<io::Result<Vec<_>>>()?;
        names.sort();
        Ok(names)
    }

    fn exists(&self, path: &str) -> bool {
        self.root.join(path).exists()
    }
}
