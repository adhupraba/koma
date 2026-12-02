//! A scripted [`System`] for tests.

use crate::system::{Captured, System};
use std::collections::BTreeMap;
use std::io;

/// Answers from scripts and records every command it is asked to run.
#[derive(Default)]
pub struct FakeSystem {
    /// Each command as `"program arg arg"`, in order.
    pub commands: Vec<String>,
    files: BTreeMap<String, String>,
    captures: BTreeMap<String, Captured>,
}

impl FakeSystem {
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
    fn capture(&mut self, program: &str, args: &[String]) -> io::Result<Captured> {
        let command = std::iter::once(program.to_owned())
            .chain(args.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ");
        self.commands.push(command.clone());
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
}
