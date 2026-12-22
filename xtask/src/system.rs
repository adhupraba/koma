//! The boundary between the checks and the machine.

use anyhow::{Context, bail};
use std::io::{self, BufRead, Write};
use std::time::Duration;

/// How a command whose output went to the terminal ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunOutcome {
    /// Whether the command exited successfully.
    pub success: bool,
    /// How long it ran.
    pub elapsed: Duration,
}

/// The result of a command whose output was captured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    /// Whether the command exited successfully.
    pub success: bool,
    /// Its standard output.
    pub stdout: String,
    /// Its standard error.
    pub stderr: String,
}

/// Processes and files, with paths relative to the workspace root.
///
/// Implementations hold no decisions: those live in the helpers below and in the checks.
pub trait System {
    /// Runs `program` with `args`, its output streamed to the terminal.
    ///
    /// # Errors
    /// Fails when the program cannot be started.
    fn run(&mut self, program: &str, args: &[String]) -> io::Result<RunOutcome>;

    /// Runs `program` with `args` like [`run`](Self::run), but in this process's current folder instead of the
    /// workspace root, passing its standard output on through [`relay`]. A program for whose output line `stop` is
    /// true is killed at that line and counts as unsuccessful.
    ///
    /// # Errors
    /// Fails when the program cannot be started or waited for.
    fn run_here(
        &mut self,
        program: &str,
        args: &[String],
        stop: fn(&[u8]) -> bool,
    ) -> io::Result<RunOutcome>;

    /// The path of the running program.
    ///
    /// # Errors
    /// Fails when the operating system cannot tell.
    fn current_exe(&self) -> io::Result<String>;

    /// Runs `program` with `args` and captures its output.
    ///
    /// # Errors
    /// Fails when the program cannot be started.
    fn capture(&mut self, program: &str, args: &[String]) -> io::Result<Captured>;

    /// Reads a UTF-8 file.
    ///
    /// # Errors
    /// Fails when the file cannot be read.
    fn read_to_string(&self, path: &str) -> io::Result<String>;

    /// Writes a file, creating its folder when needed.
    ///
    /// # Errors
    /// Fails when the folder or the file cannot be written.
    fn write(&mut self, path: &str, contents: &str) -> io::Result<()>;

    /// Reads a file as bytes.
    ///
    /// # Errors
    /// Fails when the file cannot be read.
    fn read_bytes(&self, path: &str) -> io::Result<Vec<u8>>;

    /// Creates a folder and its parents.
    ///
    /// # Errors
    /// Fails when a folder cannot be created.
    fn create_dir_all(&mut self, path: &str) -> io::Result<()>;

    /// Removes a folder with its contents.
    ///
    /// # Errors
    /// Fails with `NotFound` when the folder does not exist, and when something cannot be removed.
    fn remove_dir_all(&mut self, path: &str) -> io::Result<()>;

    /// Copies a file, creating the destination folder when needed.
    ///
    /// # Errors
    /// Fails when the source cannot be read or the destination written.
    fn copy(&mut self, from: &str, to: &str) -> io::Result<()>;

    /// The value of an environment variable, or `None` when it is unset or not Unicode.
    fn env_var(&self, key: &str) -> Option<String>;

    /// The names in a folder, sorted.
    ///
    /// # Errors
    /// Fails when the folder cannot be read.
    fn list_dir(&self, path: &str) -> io::Result<Vec<String>>;

    /// Whether a file or folder exists.
    fn exists(&self, path: &str) -> bool;

    /// The workspace root joined with `path` (empty for the root itself), with the platform's separators.
    fn absolute(&self, path: &str) -> String;

    /// Sets an environment variable for every command started later by `run` and `capture`.
    fn set_child_env(&mut self, key: &str, value: &str);

    /// How many jobs a build should run in parallel (at least 1).
    fn parallelism(&self) -> usize;
}

/// Copies lines from `from` to `to` until the input ends or cannot be read, or `stop` is true for a line, which is
/// still copied; says whether `stop` ended it. Write errors are ignored.
pub fn relay(from: &mut dyn BufRead, to: &mut dyn Write, stop: fn(&[u8]) -> bool) -> bool {
    let mut line = Vec::new();
    loop {
        line.clear();
        match from.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return false,
            Ok(_) => {}
        }
        let _ = to.write_all(&line).and_then(|()| to.flush());
        if stop(&line) {
            return true;
        }
    }
}

/// Removes `.` and `..` components from a path without touching the file system; keeps the path's separator
/// (a backslash when the path holds one) and accepts either separator in the input.
#[must_use]
pub fn normalize(path: &str) -> String {
    let separator = if path.contains('\\') { '\\' } else { '/' };
    let mut kept: Vec<&str> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                kept.pop();
            }
            other => kept.push(other),
        }
    }
    let joined = kept.join(&separator.to_string());
    if path.starts_with(['/', '\\']) {
        format!("{separator}{joined}")
    } else {
        joined
    }
}

/// `path` (written with either separator) below `root`, using the separator of `root`; the root itself when `path`
/// is empty.
#[must_use]
pub fn absolute_path(root: &str, path: &str) -> String {
    if path.is_empty() {
        return root.to_owned();
    }
    let separator = if root.contains('\\') { '\\' } else { '/' };
    let path = path.replace(['/', '\\'], &separator.to_string());
    format!("{root}{separator}{path}")
}

/// Removes a folder; one that does not exist counts as removed.
///
/// # Errors
/// Fails when the folder exists and cannot be removed.
pub fn remove_dir_if_present(sys: &mut dyn System, path: &str) -> io::Result<()> {
    match sys.remove_dir_all(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Runs a command and returns its standard output.
///
/// # Errors
/// Fails when the command cannot start or exits unsuccessfully; the message carries its standard error.
pub fn stdout_of(sys: &mut dyn System, program: &str, args: &[&str]) -> anyhow::Result<String> {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let captured = sys
        .capture(program, &args)
        .with_context(|| format!("cannot start {program}"))?;
    if !captured.success {
        bail!(
            "`{program} {}` failed: {}",
            args.join(" "),
            captured.stderr.trim()
        );
    }
    Ok(captured.stdout)
}

/// Runs a command with its output on the terminal and fails unless it succeeds.
///
/// # Errors
/// Fails when the command cannot start or exits unsuccessfully; the message names the command.
pub fn run_checked(sys: &mut dyn System, program: &str, args: &[&str]) -> anyhow::Result<()> {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let command = format!("{program} {}", args.join(" "));
    let outcome = sys
        .run(program, &args)
        .with_context(|| format!("cannot start `{command}`"))?;
    if !outcome.success {
        bail!("`{command}` failed");
    }
    Ok(())
}

/// Lists the files git tracks or would track (untracked files that are not ignored).
///
/// # Errors
/// Fails when git fails.
pub fn list_files(sys: &mut dyn System) -> anyhow::Result<Vec<String>> {
    let listing = stdout_of(
        sys,
        "git",
        &["ls-files", "--cached", "--others", "--exclude-standard"],
    )?;
    Ok(listing.lines().map(str::to_owned).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;

    #[test]
    fn remove_dir_if_present_treats_a_missing_folder_as_removed() {
        let mut sys = FakeSystem::default();
        assert_eq!(
            sys.remove_dir_all("target/x").unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        remove_dir_if_present(&mut sys, "target/x").unwrap();
        assert_eq!(sys.commands.last().unwrap(), "[remove] target/x");
    }

    #[test]
    fn remove_dir_if_present_removes_an_existing_folder() {
        let mut sys = FakeSystem::default();
        sys.write("target/x/a.txt", "a").unwrap();
        remove_dir_if_present(&mut sys, "target/x").unwrap();
        assert_eq!(sys.commands, ["[remove] target/x"]);
    }

    #[test]
    fn remove_dir_if_present_passes_other_errors_on() {
        let mut sys = FakeSystem::default().with_unwritable("target/x");
        let error = remove_dir_if_present(&mut sys, "target/x").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn relay_passes_every_line_through_until_the_end() {
        let mut out = Vec::new();
        let mut from: &[u8] = b"a\n\xff\nlast";
        assert!(!relay(&mut from, &mut out, |_| false));
        assert_eq!(out, b"a\n\xff\nlast");
    }

    #[test]
    fn relay_stops_after_the_first_line_the_predicate_accepts() {
        let mut out = Vec::new();
        let mut from: &[u8] = b"a\nstop\nafter\n";
        assert!(relay(&mut from, &mut out, |line| line == b"stop\n"));
        assert_eq!(out, b"a\nstop\n");
    }

    #[test]
    fn relay_ends_when_reading_fails() {
        struct Broken;
        impl io::Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::from(io::ErrorKind::BrokenPipe))
            }
        }
        let mut from = io::BufReader::new(Broken);
        assert!(!relay(&mut from, &mut Vec::new(), |_| true));
    }

    #[test]
    fn normalize_removes_dot_and_dot_dot() {
        assert_eq!(normalize("/a/xtask/.."), "/a");
        assert_eq!(normalize(r"C:\a\xtask\.."), r"C:\a");
        assert_eq!(normalize("/a/./b"), "/a/b");
        assert_eq!(normalize("/a/b/../../c"), "/c");
        assert_eq!(normalize("/a/.."), "/");
        assert_eq!(normalize("a/b"), "a/b");
        assert_eq!(normalize("a/../.."), "");
    }

    #[test]
    fn absolute_path_joins_with_the_separator_of_the_root() {
        assert_eq!(absolute_path("/ws", ".ffmpeg/src"), "/ws/.ffmpeg/src");
        assert_eq!(absolute_path(r"C:\ws", ".ffmpeg/src"), r"C:\ws\.ffmpeg\src");
        assert_eq!(absolute_path(r"C:\ws", r"a\b"), r"C:\ws\a\b");
        assert_eq!(absolute_path("/ws", r"a\b"), "/ws/a/b");
        assert_eq!(absolute_path("/ws", ""), "/ws");
    }

    #[test]
    fn stdout_of_returns_stdout_on_success() {
        let mut sys = FakeSystem::default().with_capture("git status", "clean\n");
        assert_eq!(stdout_of(&mut sys, "git", &["status"]).unwrap(), "clean\n");
        assert_eq!(sys.commands, vec!["git status".to_owned()]);
    }

    #[test]
    fn stdout_of_fails_with_stderr() {
        let mut sys = FakeSystem::default().with_failed_capture("git diff x", "bad revision 'x'\n");
        let error = stdout_of(&mut sys, "git", &["diff", "x"]).unwrap_err();
        assert_eq!(error.to_string(), "`git diff x` failed: bad revision 'x'");
    }

    #[test]
    fn stdout_of_fails_when_program_cannot_start() {
        let error = stdout_of(&mut FakeSystem::default(), "nope", &[]).unwrap_err();
        assert!(error.to_string().starts_with("cannot start nope"));
    }

    #[test]
    fn list_files_returns_one_path_per_line() {
        let mut sys = FakeSystem::default().with_capture(
            "git ls-files --cached --others --exclude-standard",
            "a.rs\ndocs/b.md\n",
        );
        assert_eq!(
            list_files(&mut sys).unwrap(),
            vec!["a.rs".to_owned(), "docs/b.md".to_owned()]
        );
    }

    #[test]
    fn run_checked_passes_on_success() {
        let mut sys = FakeSystem::default();
        run_checked(&mut sys, "tool", &["a", "b"]).unwrap();
        assert_eq!(sys.commands, ["tool a b"]);
    }

    #[test]
    fn run_checked_fails_naming_the_command() {
        let mut sys = FakeSystem::default().with_run("tool a", false, 0);
        let error = run_checked(&mut sys, "tool", &["a"])
            .unwrap_err()
            .to_string();
        assert_eq!(error, "`tool a` failed");
    }

    #[test]
    fn run_checked_fails_when_unstartable() {
        let mut sys = FakeSystem::default().with_unstartable("tool a");
        let error = run_checked(&mut sys, "tool", &["a"])
            .unwrap_err()
            .to_string();
        assert_eq!(error, "cannot start `tool a`");
    }
}
