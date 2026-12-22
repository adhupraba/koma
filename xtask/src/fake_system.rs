//! A scripted [`System`] for tests.

use crate::system::{Captured, ChildProcess, Ended, Exit, RunOutcome, System, supervise};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::time::{Duration, SystemTime};

/// Answers from scripts and records every command it is asked to run.
#[derive(Default)]
pub struct FakeSystem {
    /// Each command as `"program arg arg"`, in order.
    pub commands: Vec<String>,
    files: BTreeMap<String, String>,
    /// What `read_bytes` gives instead of a file's text; the bytes need not be UTF-8.
    raw_files: BTreeMap<String, Vec<u8>>,
    captures: BTreeMap<String, Captured>,
    /// `None` means the program cannot be started; unscripted commands succeed instantly.
    runs: BTreeMap<String, Option<RunOutcome>>,
    unwritable: BTreeSet<String>,
    env: BTreeMap<String, String>,
    unreadable: BTreeSet<String>,
    /// Files a command creates when it runs, by command.
    run_writes: BTreeMap<String, (String, String)>,
    windows_root: bool,
    root: Option<String>,
    uncreatable: BTreeSet<String>,
    no_current_exe: bool,
    /// The standard output of a command run by `run_here`.
    outputs: BTreeMap<String, Vec<u8>>,
    /// When files were written, in seconds after the epoch.
    modified: BTreeMap<String, u64>,
}

/// A child's exit.
pub fn exit(success: bool, status: &str) -> Exit {
    Exit {
        success,
        status: status.to_owned(),
    }
}

/// A child process that prints `output` and ends as `exit` says.
pub struct FakeChild {
    output: Vec<u8>,
    /// `None` means it cannot be waited for.
    exit: Option<Exit>,
    /// Whether it was killed.
    pub killed: bool,
}

impl FakeChild {
    pub fn new(output: &[u8], exit: Option<Exit>) -> Self {
        Self {
            output: output.to_vec(),
            exit,
            killed: false,
        }
    }
}

impl ChildProcess for FakeChild {
    fn relay(&mut self, to: &mut dyn Write, stop: fn(&[u8]) -> bool) -> bool {
        crate::system::relay(&mut self.output.as_slice(), to, stop)
    }

    fn kill(&mut self) -> io::Result<()> {
        self.killed = true;
        Ok(())
    }

    fn wait(&mut self) -> io::Result<Exit> {
        self.exit
            .clone()
            .ok_or_else(|| io::Error::from(io::ErrorKind::Unsupported))
    }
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

    /// Makes the command create `path` with `contents` when it runs, like a download.
    pub fn with_run_writing(mut self, command: &str, path: &str, contents: &str) -> Self {
        self.run_writes
            .insert(command.to_owned(), (path.to_owned(), contents.to_owned()));
        self
    }

    /// Makes `run_here` of the command print `output`.
    pub fn with_output(mut self, command: &str, output: &[u8]) -> Self {
        self.outputs.insert(command.to_owned(), output.to_vec());
        self
    }

    /// Says the file was written `seconds` after the epoch.
    pub fn with_modified(mut self, path: &str, seconds: u64) -> Self {
        self.modified.insert(path.to_owned(), seconds);
        self
    }

    /// Makes `current_exe` fail.
    pub fn without_current_exe(mut self) -> Self {
        self.no_current_exe = true;
        self
    }

    /// Puts the workspace at `C:\ws` instead of `/ws`.
    pub fn with_windows_root(mut self) -> Self {
        self.windows_root = true;
        self
    }

    /// Puts the workspace at `root` instead of `/ws`.
    pub fn with_root(mut self, root: &str) -> Self {
        self.root = Some(root.to_owned());
        self
    }

    /// Makes only `create_dir_all` fail for `path`.
    pub fn with_uncreatable(mut self, path: &str) -> Self {
        self.uncreatable.insert(path.to_owned());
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

    pub fn with_unreadable(mut self, path: &str) -> Self {
        self.unreadable.insert(path.to_owned());
        self
    }

    /// A system whose FFmpeg build is current: the pin file and a matching stamp exist.
    pub fn with_ffmpeg_build(self) -> Self {
        self.with_file(crate::ffmpeg::PINS_PATH, "pins")
            .with_file(crate::ffmpeg::recipe::STAMP, &crate::ffmpeg::stamp("pins"))
    }

    pub fn with_env(mut self, key: &str, value: &str) -> Self {
        self.env.insert(key.to_owned(), value.to_owned());
        self
    }

    /// Fails for paths marked unwritable.
    fn writable(&self, path: &str) -> io::Result<()> {
        if self.unwritable.contains(path) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                path.to_owned(),
            ));
        }
        Ok(())
    }

    /// Records a file-system change as a pseudo-command, so tests see it in order with the processes.
    fn note(&mut self, change: String) {
        self.commands.push(change);
    }

    pub fn with_file(mut self, path: &str, contents: &str) -> Self {
        self.files.insert(path.to_owned(), contents.to_owned());
        self
    }

    pub fn with_raw_file(mut self, path: &str, contents: &[u8]) -> Self {
        self.raw_files.insert(path.to_owned(), contents.to_vec());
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
        if let Some((path, contents)) = self.run_writes.get(&command) {
            self.files.insert(path.clone(), contents.clone());
        }
        match self.runs.get(&command) {
            None => Ok(RunOutcome {
                success: true,
                elapsed: Duration::ZERO,
            }),
            Some(Some(outcome)) => Ok(*outcome),
            Some(None) => Err(io::Error::new(io::ErrorKind::NotFound, command)),
        }
    }

    /// Records the command with `[here]` in front; scripted like `run`, and supervises a child with its scripted
    /// output.
    fn run_here(
        &mut self,
        program: &str,
        args: &[String],
        stop: fn(&[u8]) -> bool,
    ) -> io::Result<Ended> {
        let outcome = self.run(program, args)?;
        // `run` has just recorded the command.
        let last = self.commands.len() - 1;
        let command = &self.commands[last];
        let output = self.outputs.get(command).map_or(&[][..], Vec::as_slice);
        let status = if outcome.success {
            "exit status: 0"
        } else {
            "exit status: 101"
        };
        let mut child = FakeChild::new(output, Some(exit(outcome.success, status)));
        self.commands[last] = format!("[here] {command}");
        supervise(&mut child, &mut Vec::new(), stop)
    }

    fn current_exe(&self) -> io::Result<String> {
        if self.no_current_exe {
            return Err(io::Error::from(io::ErrorKind::Unsupported));
        }
        Ok("/ws/target/debug/xtask".to_owned())
    }

    fn capture(&mut self, program: &str, args: &[String]) -> io::Result<Captured> {
        let command = self.record(program, args);
        self.captures
            .get(&command)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, command))
    }

    fn read_to_string(&self, path: &str) -> io::Result<String> {
        if self.unreadable.contains(path) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                path.to_owned(),
            ));
        }
        self.files
            .get(path)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, path.to_owned()))
    }

    fn write(&mut self, path: &str, contents: &str) -> io::Result<()> {
        self.writable(path)?;
        self.files.insert(path.to_owned(), contents.to_owned());
        Ok(())
    }

    fn read_bytes(&self, path: &str) -> io::Result<Vec<u8>> {
        match self.raw_files.get(path) {
            Some(bytes) => Ok(bytes.clone()),
            None => self.read_to_string(path).map(String::into_bytes),
        }
    }

    fn create_dir_all(&mut self, path: &str) -> io::Result<()> {
        self.note(format!("[mkdir] {path}"));
        if self.uncreatable.contains(path) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                path.to_owned(),
            ));
        }
        self.writable(path)
    }

    fn remove_dir_all(&mut self, path: &str) -> io::Result<()> {
        self.note(format!("[remove] {path}"));
        self.writable(path)?;
        let inside = format!("{path}/");
        // Files stay: tests script what the commands after the removal produce.
        if self.files.keys().any(|file| file.starts_with(&inside)) {
            Ok(())
        } else {
            Err(io::Error::new(io::ErrorKind::NotFound, path.to_owned()))
        }
    }

    fn copy(&mut self, from: &str, to: &str) -> io::Result<()> {
        self.note(format!("[copy] {from} {to}"));
        let contents = self.read_to_string(from);
        contents.and_then(|contents| self.write(to, &contents))
    }

    fn env_var(&self, key: &str) -> Option<String> {
        self.env.get(key).cloned()
    }

    fn list_dir(&self, path: &str) -> io::Result<Vec<String>> {
        if self.unreadable.contains(path) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                path.to_owned(),
            ));
        }
        let inside = format!("{path}/");
        let names: BTreeSet<String> = self
            .files
            .keys()
            .filter_map(|file| file.strip_prefix(&inside))
            .filter_map(|rest| rest.split('/').next())
            .map(str::to_owned)
            .collect();
        Ok(names.into_iter().collect())
    }

    /// Only files with a time from `with_modified` have one.
    fn modified(&self, path: &str) -> io::Result<SystemTime> {
        self.modified
            .get(path)
            .map(|&seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, path.to_owned()))
    }

    fn exists(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    fn absolute(&self, path: &str) -> String {
        let root = match (&self.root, self.windows_root) {
            (Some(root), _) => root.as_str(),
            (None, true) => r"C:\ws",
            (None, false) => "/ws",
        };
        crate::system::absolute_path(root, path)
    }

    fn set_child_env(&mut self, key: &str, value: &str) {
        self.note(format!("[env] {key}={value}"));
    }

    fn parallelism(&self) -> usize {
        4
    }
}
