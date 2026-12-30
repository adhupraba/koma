use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::*;

/// Keeps what a log thread writes.
#[derive(Clone, Default)]
pub(crate) struct Text(Arc<Mutex<Vec<u8>>>);

impl Text {
    pub(crate) fn get(&self) -> String {
        let written = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8(written.clone()).unwrap()
    }
}

impl Write for Text {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut written = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        written.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// What `run` logs on this thread, down to `info`.
pub(crate) fn logged<T>(run: impl FnOnce() -> T) -> (T, String) {
    let text = Text::default();
    let log = LogThread::start(Box::new(text.clone()), 64).unwrap();
    let into_it = subscriber(log.lines(), Level::INFO);
    let result = tracing::subscriber::with_default(into_it, run);
    log.finish();
    (result, text.get())
}

/// Tells when it is called, and writes when `go` gives something or is closed.
struct Gate {
    called: Sender<()>,
    go: Receiver<()>,
    text: Text,
}

impl Write for Gate {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.called.send(()).ok();
        self.go.recv().ok();
        self.text.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A disk that refuses the first writes.
struct Fails(u32, Text);

impl Write for Fails {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.0 > 0 {
            self.0 -= 1;
            return Err(io::ErrorKind::StorageFull.into());
        }
        self.1.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn lines_without_room_are_counted_and_never_waited_for() {
    let (called, was_called) = channel();
    let (go, wait) = channel();
    let text = Text::default();
    let gate = Gate {
        called,
        go: wait,
        text: text.clone(),
    };
    let log = LogThread::start(Box::new(gate), 1).unwrap();
    let mut lines = log.lines();
    lines.write_all(b"one\n").unwrap();
    // The thread holds "one" then, so the queue is empty. The limit only ends a test that would otherwise hang.
    was_called.recv_timeout(Duration::from_secs(10)).unwrap();
    for line in ["two\n", "three\n", "four\n"] {
        lines.write_all(line.as_bytes()).unwrap();
    }
    drop(go);
    log.finish();
    assert_eq!(text.get(), "one\nlog lines dropped: 2\ntwo\n");
}

#[test]
fn a_line_that_the_disk_refuses_does_not_end_the_log() {
    let text = Text::default();
    let log = LogThread::start(Box::new(Fails(1, text.clone())), 8).unwrap();
    log.lines().write_all(b"one\n").unwrap();
    log.lines().write_all(b"two\n").unwrap();
    log.finish();
    assert_eq!(text.get(), "log lines dropped: 1\ntwo\n");
}

#[test]
fn a_count_that_the_disk_refuses_is_told_later() {
    let text = Text::default();
    let log = LogThread::start(Box::new(Fails(2, text.clone())), 8).unwrap();
    log.lines().write_all(b"one\n").unwrap();
    log.lines().write_all(b"two\n").unwrap();
    log.finish();
    assert_eq!(text.get(), "two\nlog lines dropped: 1\n");
}

#[test]
fn only_koma_reaches_the_log() {
    let text = Text::default();
    let log = LogThread::start(Box::new(text.clone()), 8).unwrap();
    tracing::subscriber::with_default(subscriber(log.lines(), Level::INFO), || {
        tracing::info!(target: "koma_net::client", "kept");
        tracing::debug!(target: "koma_net::client", "too fine");
        tracing::error!(target: "ureq", "https://example.org/secret");
    });
    log.finish();
    let text = text.get();
    assert!(text.contains("kept") && text.ends_with('\n'), "{text}");
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(!text.contains('\u{1b}'), "{text}");
}

#[test]
fn a_finer_level_records_finer_events() {
    let text = Text::default();
    let log = LogThread::start(Box::new(text.clone()), 8).unwrap();
    tracing::subscriber::with_default(subscriber(log.lines(), Level::TRACE), || {
        tracing::trace!(target: "koma_app", "finest");
    });
    log.finish();
    assert!(text.get().contains("finest"), "{}", text.get());
}

#[test]
fn a_line_after_the_end_is_dropped_without_an_error() {
    let text = Text::default();
    let log = LogThread::start(Box::new(text.clone()), 8).unwrap();
    let mut lines = log.lines();
    log.finish();
    lines.write_all(b"late\n").unwrap();
    lines.flush().unwrap();
    assert_eq!(text.get(), "");
}
