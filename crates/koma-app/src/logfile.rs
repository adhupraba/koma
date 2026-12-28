//! Log files that rotate by size.

use std::fs::{self, File};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use koma_platform::create_private;

/// Five files of 10 MiB (ADR-0028).
pub const LOG_FILES: usize = 5;
/// The size at which a log file is left for a new one.
pub const LOG_FILE_BYTES: u64 = 10 * 1024 * 1024;

/// The file that is written.
const CURRENT: &str = "koma.log";
/// Where the oldest file lies while the others move.
const ASIDE: &str = "koma.old.log";

/// `koma.log` and the older `koma.1.log` to `koma.<files - 1>.log` in one folder.
pub struct LogFiles {
    folder: PathBuf,
    limit: u64,
    files: usize,
    current: File,
    written: u64,
}

impl LogFiles {
    /// Creates the folder if needed and goes on in `koma.log`. A file takes at most `limit` bytes, unless one line is
    /// longer than that, and `files` of them are kept.
    ///
    /// # Errors
    /// When the folder cannot be made or `koma.log` cannot be opened.
    pub fn open(folder: &Path, limit: u64, files: usize) -> io::Result<LogFiles> {
        create_private(folder)
            .and_then(|()| append(folder))
            .map(|(current, written)| LogFiles {
                folder: folder.to_path_buf(),
                limit,
                files,
                current,
                written,
            })
    }

    /// Moves the files up by one and starts a new `koma.log`.
    fn turn(&mut self) -> io::Result<()> {
        rotate(&self.folder, self.files, &|from, to| fs::rename(from, to))
            .and_then(|()| append(&self.folder))
            .map(|(current, written)| {
                self.current = current;
                self.written = written;
            })
    }
}

/// Opens `koma.log` to write at its end, and tells how long it is.
fn append(folder: &Path) -> io::Result<(File, u64)> {
    File::options()
        .create(true)
        .append(true)
        .open(folder.join(CURRENT))
        .and_then(|mut file| file.seek(SeekFrom::End(0)).map(|end| (file, end)))
}

/// Moves `koma.log` and the `files - 1` older ones up by one, or changes nothing. Without a `koma.log` there is nothing
/// to do.
fn rotate(
    folder: &Path,
    files: usize,
    rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    // The names in the order in which a file moves through them.
    let name = |number: usize| match number {
        0 => folder.join(CURRENT),
        number if number == files => folder.join(ASIDE),
        number => folder.join(format!("koma.{number}.log")),
    };
    folder.join(CURRENT).try_exists().and_then(|there| {
        if !there {
            return Ok(());
        }
        let aside = folder.join(ASIDE);
        match fs::remove_file(&aside) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let mut moved = Vec::new();
        (0..files)
            .rev()
            .try_for_each(|number| {
                let (from, to) = (name(number), name(number + 1));
                match rename(&from, &to) {
                    Ok(()) => {
                        moved.push((from, to));
                        Ok(())
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                    Err(error) => Err(error),
                }
            })
            .inspect(|()| {
                // What stays behind here goes at the next rotation.
                fs::remove_file(&aside).ok();
            })
            .inspect_err(|_| {
                for (from, to) in moved.iter().rev() {
                    rename(to, from).ok();
                }
            })
    })
}

impl Write for LogFiles {
    /// One call is one line and is never split over two files. A line that would take `koma.log` over the limit starts
    /// a new file first; when that fails, the line is not written.
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let length = buf.len() as u64;
        let full = self.written > 0 && self.written.saturating_add(length) > self.limit;
        let turned = if full { self.turn() } else { Ok(()) };
        turned.and_then(|()| {
            let written = self.current.write_all(buf);
            // The real length, also after a write that stopped half way.
            self.written = self.current.stream_position().unwrap_or(self.limit);
            written.map(|()| buf.len())
        })
    }

    /// Nothing to do: a `File` keeps nothing back.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
