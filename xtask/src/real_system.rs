//! The real [`System`]: processes and files under the workspace root.
//!
//! Excluded from coverage ([coverage exclusions](../../docs/testing/coverage-exclusions.md)): it only passes
//! parameters to the standard library; every decision lives in [`crate::system`] and the checks.

use crate::system::{Captured, RunOutcome, System, absolute_path, normalize, relay};
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

/// Runs processes and reads files relative to `root`.
pub struct RealSystem {
    root: PathBuf,
    child_env: Vec<(String, String)>,
}

impl RealSystem {
    /// A system rooted at the workspace directory (`.` and `..` components removed).
    #[must_use]
    pub fn new(root: &Path) -> Self {
        Self {
            root: PathBuf::from(normalize(&root.to_string_lossy())),
            child_env: Vec::new(),
        }
    }
}

impl System for RealSystem {
    fn run(&mut self, program: &str, args: &[String]) -> io::Result<RunOutcome> {
        let started = Instant::now();
        let status = Command::new(program)
            .args(args)
            .envs(self.child_env.iter().map(|(key, value)| (key, value)))
            .current_dir(&self.root)
            .status()?;
        Ok(RunOutcome {
            success: status.success(),
            elapsed: started.elapsed(),
        })
    }

    fn run_here(
        &mut self,
        program: &str,
        args: &[String],
        stop: fn(&[u8]) -> bool,
    ) -> io::Result<RunOutcome> {
        let started = Instant::now();
        let mut child = Command::new(program)
            .args(args)
            .envs(self.child_env.iter().map(|(key, value)| (key, value)))
            .stdout(Stdio::piped())
            .spawn()?;
        let stopped = child
            .stdout
            .take()
            .is_some_and(|from| relay(&mut BufReader::new(from), &mut io::stdout().lock(), stop));
        if stopped {
            // It may already have ended; `wait` reports what matters.
            let _ = child.kill();
        }
        let status = child.wait()?;
        Ok(RunOutcome {
            success: status.success() && !stopped,
            elapsed: started.elapsed(),
        })
    }

    fn current_exe(&self) -> io::Result<String> {
        Ok(std::env::current_exe()?.to_string_lossy().into_owned())
    }

    fn capture(&mut self, program: &str, args: &[String]) -> io::Result<Captured> {
        let output = Command::new(program)
            .args(args)
            .envs(self.child_env.iter().map(|(key, value)| (key, value)))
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

    fn remove_dir_all(&mut self, path: &str) -> io::Result<()> {
        std::fs::remove_dir_all(self.root.join(path))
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

    fn absolute(&self, path: &str) -> String {
        absolute_path(&self.root.to_string_lossy(), path)
    }

    fn set_child_env(&mut self, key: &str, value: &str) {
        self.child_env.push((key.to_owned(), value.to_owned()));
    }

    fn parallelism(&self) -> usize {
        std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
    }
}
