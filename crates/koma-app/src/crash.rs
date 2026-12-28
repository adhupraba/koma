//! Crash reports: a text file for each panic, without the user's data as far as that can be told (ADR-0028). A report
//! leaves the computer only when the user sends it.

use std::backtrace::Backtrace;
use std::fs::{self, File};
use std::io::{self, Write};
use std::panic::{self, PanicHookInfo};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

/// Reports of each kind that are kept **[Call]**.
pub const REPORTS_KEPT: usize = 10;

/// How many names one kind of report tries for the same second before it gives up.
const NAMES_PER_SECOND: u32 = 1000;

/// Its presence says that Koma has crashed and nobody has been told.
const UNSEEN: &str = "unseen";

/// What a report holds.
#[derive(Clone, Copy)]
pub struct Crash<'a> {
    /// The version of Koma.
    pub version: &'a str,
    /// The name of the thread that panicked.
    pub thread: &'a str,
    /// Whether it ends Koma. A worker's panic does not.
    pub fatal: bool,
    /// The source file and line of the panic.
    pub place: Option<(&'a str, u32)>,
    /// The message of the panic.
    pub message: &'a str,
    /// The backtrace.
    pub backtrace: &'a str,
}

/// The text of a report, with the message, the place and the backtrace cut by [`safe_message`], [`safe_place`] and
/// [`safe_backtrace`].
#[must_use]
pub fn report(crash: &Crash<'_>) -> String {
    let ended = if crash.fatal { "yes" } else { "no" };
    let place = crash.place.map_or_else(
        || "unknown".to_owned(),
        |(path, line)| format!("{}:{line}", safe_place(path)),
    );
    format!(
        "Koma {}\nthread: {}\nended Koma: {ended}\nplace: {place}\nmessage: {}\n\n{}",
        crash.version,
        crash.thread,
        safe_message(crash.message),
        safe_backtrace(crash.backtrace),
    )
}

/// The message up to the first backtick, quotation mark, slash, backslash or line break. That covers paths and the ways
/// in which Rust's own messages and `{:?}` quote a value. A message that puts a name in without quoting it is not
/// covered.
#[must_use]
pub fn safe_message(message: &str) -> &str {
    message
        .find(['`', '"', '\'', '/', '\\', '\n', '\r'])
        .map_or(message, |end| &message[..end])
}

/// A source path without the folders of the computer that built it, which can hold a user name. Parts are joined with
/// `/`. It keeps what starts at `crates/koma-…`, what follows `registry/src/<index>/` or `rustc/<hash>/`, and else only
/// the file name.
#[must_use]
pub fn safe_place(path: &str) -> String {
    let path = path.replace('\\', "/");
    // With a slash in front, each folder begins after one.
    let rooted = format!("/{path}");
    if let Some(start) = rooted.rfind("/crates/koma-") {
        return rooted[start + 1..].to_owned();
    }
    let registry = rooted.rsplit_once("/registry/src/").map(|(_, after)| after);
    // Only at the start, where the compiler puts it: a folder of the user may have the same name.
    let toolchain = path.strip_prefix("/rustc/");
    if let Some((_, kept)) = registry
        .or(toolchain)
        .and_then(|after| after.split_once('/'))
    {
        return kept.to_owned();
    }
    path.rsplit('/').next().unwrap_or_default().to_owned()
}

/// The backtrace with [`safe_place`] applied to each line that begins with `at ` after its spaces. Every line ends with a
/// line break.
#[must_use]
pub fn safe_backtrace(backtrace: &str) -> String {
    backtrace
        .lines()
        .map(|line| match line.trim_start().strip_prefix("at ") {
            Some(path) => {
                let indent = &line[..line.len() - line.trim_start().len()];
                format!("{indent}at {}\n", safe_place(path))
            }
            None => format!("{line}\n"),
        })
        .collect()
}

/// The folder of the reports.
#[derive(Clone)]
pub struct CrashFolder {
    folder: PathBuf,
}

impl CrashFolder {
    /// The reports in `folder`. Nothing is created until there is one.
    #[must_use]
    pub fn new(folder: &Path) -> CrashFolder {
        CrashFolder {
            folder: folder.to_path_buf(),
        }
    }

    /// Writes `crash-<unix seconds>.txt` and the file `unseen` when fatal, else `error-<unix seconds>.txt`. A taken name
    /// gets `-2`, `-3` and so on. The oldest of that kind go.
    ///
    /// # Errors
    /// When the folder or a file cannot be written.
    pub fn save(&self, text: &str, fatal: bool, now: SystemTime) -> io::Result<PathBuf> {
        let kind = if fatal { "crash" } else { "error" };
        let seconds = now
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        fs::create_dir_all(&self.folder)
            .and_then(|()| self.create(&format!("{kind}-{seconds}")))
            .and_then(|(mut file, path)| file.write_all(text.as_bytes()).map(|()| path))
            .and_then(|path| {
                let told = if fatal {
                    fs::write(self.folder.join(UNSEEN), "")
                } else {
                    Ok(())
                };
                self.prune(kind);
                told.map(|()| path)
            })
    }

    /// Whether Koma crashed since the last call.
    #[must_use]
    pub fn take_unseen(&self) -> bool {
        fs::remove_file(self.folder.join(UNSEEN)).is_ok()
    }

    /// A new file `<stem>.txt`, or `<stem>-<n>.txt` when that is taken.
    fn create(&self, stem: &str) -> io::Result<(File, PathBuf)> {
        let open = |name: String| {
            let path = self.folder.join(name);
            File::options()
                .write(true)
                .create_new(true)
                .open(&path)
                .map(|file| (file, path))
        };
        (1..=NAMES_PER_SECOND)
            .map(|number| match number {
                1 => open(format!("{stem}.txt")),
                number => open(format!("{stem}-{number}.txt")),
            })
            .find(
                |made| !matches!(made, Err(error) if error.kind() == io::ErrorKind::AlreadyExists),
            )
            .unwrap_or(Err(io::ErrorKind::AlreadyExists.into()))
    }

    /// Deletes all reports of `kind` but the newest [`REPORTS_KEPT`]. What cannot be deleted is tried again next time.
    fn prune(&self, kind: &str) {
        let prefix = format!("{kind}-");
        let mut reports: Vec<((u64, u32), PathBuf)> = fs::read_dir(&self.folder)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let stem = name.strip_prefix(&prefix)?.strip_suffix(".txt")?;
                let (seconds, number) = stem.split_once('-').unwrap_or((stem, "1"));
                let age = (seconds.parse().ok()?, number.parse().ok()?);
                Some((age, entry.path()))
            })
            .collect();
        reports.sort_unstable();
        for (_, path) in reports.iter().rev().skip(REPORTS_KEPT) {
            fs::remove_file(path).ok();
        }
    }
}

/// Replaces the panic hook. A panic of the calling thread is fatal, one of another thread is not.
///
/// The hook does not call the one before it: Rust's own prints the whole message, which desktops keep in the system
/// log.
pub fn install_hook(folder: CrashFolder, version: &str) {
    let version = version.to_owned();
    let main = thread::current().id();
    panic::set_hook(Box::new(move |info: &PanicHookInfo<'_>| {
        let thread = thread::current();
        let backtrace = Backtrace::force_capture().to_string();
        let crash = Crash {
            version: &version,
            thread: thread.name().unwrap_or("unnamed"),
            fatal: thread.id() == main,
            place: info.location().map(|place| (place.file(), place.line())),
            message: info.payload_as_str().unwrap_or("unknown"),
            backtrace: &backtrace,
        };
        // Every error is ignored: a panic in a panic hook aborts the program.
        folder
            .save(&report(&crash), crash.fatal, SystemTime::now())
            .ok();
        let first_lines = report(&Crash {
            backtrace: "",
            ..crash
        });
        let _ = write!(io::stderr(), "{first_lines}");
    }));
}

#[cfg(test)]
mod tests;
