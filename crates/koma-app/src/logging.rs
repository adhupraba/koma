//! The log thread: lines from any thread go to the disk on the thread `koma-log`, and nobody waits for the disk.

use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::{self, JoinHandle};

use tracing::{Level, Subscriber};
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::{self, MakeWriter};
use tracing_subscriber::layer::SubscriberExt;

/// How many lines may wait for the disk before new ones are dropped.
pub const WAITING_LINES: usize = 1024;

/// What the log thread is sent.
enum Message {
    Line(Vec<u8>),
    Stop,
}

/// Takes lines from any thread and never waits: a line that finds no room is counted and dropped.
#[derive(Clone)]
pub struct LogLines {
    sender: SyncSender<Message>,
    dropped: Arc<AtomicU64>,
}

impl Write for LogLines {
    /// One call is one line. It never fails.
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.sender.try_send(Message::Line(buf.to_vec())).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for LogLines {
    type Writer = LogLines;

    fn make_writer(&'a self) -> LogLines {
        self.clone()
    }
}

/// The thread `koma-log`, which writes them.
pub struct LogThread {
    lines: LogLines,
    thread: JoinHandle<()>,
}

impl LogThread {
    /// Starts the thread, which writes to `out`. At most `waiting` lines wait for it.
    ///
    /// # Errors
    /// When the thread cannot be started.
    pub fn start(out: Box<dyn Write + Send>, waiting: usize) -> io::Result<LogThread> {
        let (sender, receiver) = sync_channel(waiting);
        let dropped = Arc::new(AtomicU64::new(0));
        let lost = Arc::clone(&dropped);
        thread::Builder::new()
            .name("koma-log".to_owned())
            .spawn(move || write_lines(&receiver, out, &lost))
            .map(|thread| LogThread {
                lines: LogLines { sender, dropped },
                thread,
            })
    }

    /// Where to send lines.
    #[must_use]
    pub fn lines(&self) -> LogLines {
        self.lines.clone()
    }

    /// Writes what waits and ends the thread. Lines that come later are dropped.
    pub fn finish(self) {
        self.lines.sender.send(Message::Stop).ok();
        self.thread.join().ok();
    }
}

/// Writes each line and then, if any were lost, how many.
fn write_lines(receiver: &Receiver<Message>, mut out: Box<dyn Write + Send>, dropped: &AtomicU64) {
    while let Ok(Message::Line(line)) = receiver.recv() {
        if out.write_all(&line).is_err() {
            dropped.fetch_add(1, Ordering::Relaxed);
        }
        let lost = dropped.swap(0, Ordering::Relaxed);
        if lost > 0 {
            let told = format!("log lines dropped: {lost}\n");
            if out.write_all(told.as_bytes()).is_err() {
                dropped.fetch_add(lost, Ordering::Relaxed);
            }
        }
    }
}

/// Records events of Koma's crates up to `level`, without colour codes. Other crates are left out, because their
/// messages can hold addresses and paths.
#[must_use]
pub fn subscriber(lines: LogLines, level: Level) -> impl Subscriber + Send + Sync + 'static {
    tracing_subscriber::registry()
        // Compares the start of the target, so this takes `koma_app`, `koma_net` and the rest.
        .with(Targets::new().with_target("koma", level))
        .with(fmt::layer().with_writer(lines).with_ansi(false))
}

/// Makes it the subscriber of the program. A second call changes nothing.
pub fn subscribe(lines: LogLines, level: Level) {
    tracing::subscriber::set_global_default(subscriber(lines, level)).ok();
}

#[cfg(test)]
pub(crate) mod tests;
