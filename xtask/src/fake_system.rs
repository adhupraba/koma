//! A scripted [`System`] for tests.

use crate::system::{Captured, RunOutcome, System};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::time::Duration;

/// Answers from scripts and records every command it is asked to run.
#[derive(Default)]
pub struct FakeSystem {
    /// Each command as `"program arg arg"`, in order.
    pub commands: Vec<String>,
    files: BTreeMap<String, String>,
    captures: BTreeMap<String, Captured>,
    /// `None` means the program cannot be started; unscripted commands succeed instantly.
    runs: BTreeMap<String, Option<RunOutcome>>,
    unwritable: BTreeSet<String>,
}

impl FakeSystem {
    pub fn with_run(mut self, command: &str, success: bool, seconds: u64) -> Self {
        let outcome = RunOutcome {
            success,
            elapsed: Duration::from_secs(seconds),
        };
        self.runs.insert(command.to_owned(), Some(outcome));
        self
    }

    pub fn with_unstartable(mut self, command: &str) -> Self {
        self.runs.insert(command.to_owned(), None);
        self
    }

    pub fn with_unwritable(mut self, path: &str) -> Self {
        self.unwritable.insert(path.to_owned());
        self
    }

    fn record(&mut self, program: &str, args: &[String]) -> String {
        let command = std::iter::once(program.to_owned())
            .chain(args.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ");
        self.commands.push(command.clone());
        command
    }

    pub fn with_file(mut self, path: &str, contents: &str) -> Self {
        self.files.insert(path.to_owned(), contents.to_owned());
        self
    }

    pub fn with_capture(mut self, command: &str, stdout: &str) -> Self {
        let captured = Captured {
            success: true,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        };
        self.captures.insert(command.to_owned(), captured);
        self
    }

    pub fn with_failed_capture(mut self, command: &str, stderr: &str) -> Self {
        let captured = Captured {
            success: false,
            stdout: String::new(),
            stderr: stderr.to_owned(),
        };
        self.captures.insert(command.to_owned(), captured);
        self
    }
}

impl System for FakeSystem {
    fn run(&mut self, program: &str, args: &[String]) -> io::Result<RunOutcome> {
        let command = self.record(program, args);
        match self.runs.get(&command) {
            None => Ok(RunOutcome {
                success: true,
                elapsed: Duration::ZERO,
            }),
            Some(Some(outcome)) => Ok(*outcome),
            Some(None) => Err(io::Error::new(io::ErrorKind::NotFound, command)),
        }
    }

    fn capture(&mut self, program: &str, args: &[String]) -> io::Result<Captured> {
        let command = self.record(program, args);
        self.captures
            .get(&command)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, command))
    }

    fn read_to_string(&self, path: &str) -> io::Result<String> {
        self.files
            .get(path)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, path.to_owned()))
    }

    fn write(&mut self, path: &str, contents: &str) -> io::Result<()> {
        if self.unwritable.contains(path) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                path.to_owned(),
            ));
        }
        self.files.insert(path.to_owned(), contents.to_owned());
        Ok(())
    }
}
