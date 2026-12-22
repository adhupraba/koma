//! What the playback threads share: their loop and mailbox, waking each other, and locks that a panic elsewhere does not spoil.

use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::thread::{self, Thread};
use std::time::Duration;

use koma_core::Interrupt;

/// What a worker does after a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The next step at once.
    Busy,
    /// Nothing until a wake-up, a command or this time has passed.
    Wait(Duration),
}

/// The work of one thread, in steps. The thread takes its commands between them.
pub(crate) trait Worker {
    /// What others can ask for.
    type Command: Send + 'static;

    /// Takes a command. The next step follows when there is no other one.
    fn command(&mut self, command: Self::Command);

    /// Does a little work, or says how long there is none.
    fn step(&mut self) -> Step;
}

/// Where workers run: each on a thread of its own, or in tests all on one.
pub(crate) trait Threads: Send + Sync {
    /// Starts a thread that calls `start` and then takes the turns of that job.
    ///
    /// # Errors
    /// When the system cannot start a thread.
    fn start(&self, name: &str, start: Start) -> io::Result<()>;
}

/// Makes the job, on the thread that runs it.
pub(crate) type Start = Box<dyn FnOnce() -> Box<dyn Job> + Send>;

/// A worker with its mailbox.
pub(crate) trait Job {
    /// Takes the commands and does a step. `None` when the thread should end.
    fn turn(&mut self) -> Option<Step>;
}

/// The system's threads.
pub(crate) struct OwnThreads;

impl Threads for OwnThreads {
    fn start(&self, name: &str, start: Start) -> io::Result<()> {
        let work = move || {
            let mut job = start();
            // A panic in a turn ends the turns here, so the job ends after the unwinding, and its end may call code that panics in turn
            // (ADR-0031). A panic while the worker is built is still told during the unwinding; the workers' constructors only store what they get.
            let _ = panic::catch_unwind(AssertUnwindSafe(|| {
                while let Some(step) = job.turn() {
                    if let Step::Wait(time) = step {
                        // A command that has come meanwhile has also woken the thread, so this returns at once.
                        thread::park_timeout(time);
                    }
                }
            }));
        };
        let thread = thread::Builder::new().name(name.to_owned());
        thread.spawn(work).map(drop)
    }
}

/// The way to a worker made by [`spawn`]. Dropping it ends the thread as soon as its step returns, and waits for nothing.
pub(crate) struct Handle<C>(Address<C>);

/// Sends commands to a worker. It can outlive the worker, and then they go nowhere.
pub(crate) struct Address<C> {
    mailbox: Arc<Mailbox<C>>,
    wake: Wake,
}

/// Commands for a thread, and the [`Interrupt`] that stops its reads. Both change under one lock: the thread takes all commands when it clears the
/// interrupt, so a trigger is never lost and never hits the work that follows.
struct Mailbox<C> {
    inbox: Mutex<Inbox<C>>,
    interrupt: Interrupt,
}

struct Inbox<C> {
    commands: Vec<C>,
    closed: bool,
}

/// Starts a thread for the worker that `build` makes there, with the worker's own [`Address`]. `interrupt` is the one its reads look at. `gone` is
/// called at the thread's end, after the worker is dropped, and gets whether it panicked. A thread that never starts counts as one that did.
///
/// # Errors
/// When the system cannot start a thread.
pub(crate) fn spawn<W: Worker + 'static>(
    threads: &dyn Threads,
    name: &str,
    interrupt: Interrupt,
    build: impl FnOnce(Address<W::Command>) -> W + Send + 'static,
    gone: impl FnMut(bool) + Send + 'static,
) -> io::Result<Handle<W::Command>> {
    let address = Address {
        mailbox: Arc::new(Mailbox::new(interrupt)),
        wake: Wake::default(),
    };
    let handle = Handle(address.clone());
    let gone = Gone {
        tell: gone,
        crashed: true,
    };
    let start = move || -> Box<dyn Job> {
        address.wake.register();
        Box::new(Turns {
            mailbox: address.mailbox.clone(),
            worker: build(address),
            commands: Vec::new(),
            gone,
        })
    };
    threads.start(name, Box::new(start)).map(|()| handle)
}

struct Turns<W: Worker, G: FnMut(bool)> {
    worker: W,
    mailbox: Arc<Mailbox<W::Command>>,
    commands: Vec<W::Command>,
    /// The last field, because the worker has to go first.
    gone: Gone<G>,
}

impl<W: Worker, G: FnMut(bool)> Job for Turns<W, G> {
    fn turn(&mut self) -> Option<Step> {
        if !self.mailbox.take(&mut self.commands) {
            self.gone.crashed = false;
            return None;
        }
        for command in self.commands.drain(..) {
            self.worker.command(command);
        }
        Some(self.worker.step())
    }
}

/// Tells how a worker ended when it is dropped, also by a panic.
struct Gone<G: FnMut(bool)> {
    tell: G,
    crashed: bool,
}

impl<G: FnMut(bool)> Drop for Gone<G> {
    fn drop(&mut self) {
        (self.tell)(self.crashed);
    }
}

impl<C> Handle<C> {
    /// Asks for `command`, and stops a read that is under way.
    pub(crate) fn send(&self, command: C) {
        self.0.send(command);
    }

    /// Wakes the thread.
    pub(crate) fn wake(&self) -> Wake {
        self.0.wake.clone()
    }
}

impl<C> Drop for Handle<C> {
    fn drop(&mut self) {
        self.0.mailbox.close();
        self.0.wake.notify();
    }
}

impl<C> Address<C> {
    /// Asks for `command`, and stops a read that is under way.
    pub(crate) fn send(&self, command: C) {
        self.mailbox.send(command);
        self.wake.notify();
    }
}

// Not derived, because that would ask for commands that can be cloned.
impl<C> Clone for Address<C> {
    fn clone(&self) -> Self {
        Self {
            mailbox: self.mailbox.clone(),
            wake: self.wake.clone(),
        }
    }
}

impl<C> Mailbox<C> {
    fn new(interrupt: Interrupt) -> Self {
        let inbox = Inbox {
            commands: Vec::new(),
            closed: false,
        };
        Self {
            inbox: Mutex::new(inbox),
            interrupt,
        }
    }

    fn send(&self, command: C) {
        let mut inbox = lock(&self.inbox);
        inbox.commands.push(command);
        self.interrupt.trigger();
    }

    fn close(&self) {
        let mut inbox = lock(&self.inbox);
        inbox.closed = true;
        self.interrupt.trigger();
    }

    /// Adds all commands to `commands`, and lets reads run again. `false` when the thread should end.
    fn take(&self, commands: &mut Vec<C>) -> bool {
        let mut inbox = lock(&self.inbox);
        if inbox.closed {
            return false;
        }
        commands.append(&mut inbox.commands);
        self.interrupt.clear();
        true
    }
}

/// Wakes a worker thread that has nothing to do. The thread registers itself before it looks for work, so a wake-up that comes
/// earlier loses nothing.
#[derive(Clone, Default)]
pub(crate) struct Wake {
    thread: Arc<OnceLock<Thread>>,
    /// Set by a wake-up. Tests look at this, because a park can also end with no wake-up.
    #[cfg(test)]
    notified: Arc<std::sync::atomic::AtomicBool>,
}

impl Wake {
    /// Makes the calling thread the one to wake.
    pub(crate) fn register(&self) {
        // A worker registers once, at its start.
        let _ = self.thread.set(thread::current());
    }

    /// Wakes the thread, or lets its next park return at once.
    pub(crate) fn notify(&self) {
        if let Some(thread) = self.thread.get() {
            #[cfg(test)]
            self.notified
                .store(true, std::sync::atomic::Ordering::Release);
            thread.unpark();
        }
    }
}

/// Locks `mutex`. Koma's locks guard plain moves, so what they hold is whole also after a panic.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Like [`lock`], but `None` at once while another thread holds the lock.
pub(crate) fn try_lock<T>(mutex: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match mutex.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(error)) => Some(error.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::iter;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::Ordering;
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
    use std::time::Instant;

    use super::*;

    /// Whether `wake` or a clone of it has woken its thread since the last call. It does not wait, so the wake-up has to come before the
    /// call. The time a park takes would not tell, because a park can end early with no wake-up.
    pub(crate) fn was_woken(wake: &Wake) -> bool {
        wake.notified.swap(false, Ordering::Acquire)
    }

    /// A [`Wake`] for the calling thread.
    pub(crate) fn wakes_me() -> Wake {
        let wake = Wake::default();
        wake.register();
        wake
    }

    #[test]
    fn a_wake_reaches_the_registered_thread() {
        // Nobody to wake yet.
        let nobody = Wake::default();
        nobody.notify();
        assert!(!was_woken(&nobody));
        let wake = wakes_me();
        assert!(!was_woken(&wake));
        wake.clone().notify();
        assert!(was_woken(&wake));
        assert!(!was_woken(&wake));
        // The thread itself is woken too: its next park returns.
        let start = Instant::now();
        thread::park_timeout(LONG);
        assert!(start.elapsed() < LONG / 2);
    }

    #[test]
    fn a_lock_survives_a_panic() {
        let mutex = Mutex::new(7);
        assert_eq!(try_lock(&mutex).map(|held| *held), Some(7));
        let panicked = catch_unwind(AssertUnwindSafe(|| {
            let _held = mutex.lock().unwrap();
            panic!("a panic with the lock held");
        }));
        assert!(panicked.is_err() && mutex.is_poisoned());
        assert_eq!(*lock(&mutex), 7);
        assert_eq!(try_lock(&mutex).map(|held| *held), Some(7));
        let _held = lock(&mutex);
        assert!(try_lock(&mutex).is_none());
    }

    const LONG: Duration = Duration::from_secs(5);

    /// How long a thread without work sleeps here. Only a wake-up ends it in time for a test.
    const REST: Duration = Duration::from_hours(1);

    /// What a [`Probe`] reports.
    #[derive(Debug, PartialEq)]
    enum Report {
        Command(u32),
        Step,
    }

    /// Reports what it is asked for. 7 makes it panic in its next step.
    struct Probe {
        reports: Sender<Report>,
        panics: bool,
    }

    impl Worker for Probe {
        type Command = u32;

        fn command(&mut self, command: u32) {
            let _ = self.reports.send(Report::Command(command));
            self.panics = command == 7;
        }

        fn step(&mut self) -> Step {
            assert!(!self.panics, "asked to");
            let _ = self.reports.send(Report::Step);
            Step::Wait(REST)
        }
    }

    fn probe() -> (Handle<u32>, Receiver<Report>, Receiver<bool>) {
        let (handle, received, end) = probe_on(&OwnThreads);
        (handle.unwrap(), received, end)
    }

    fn probe_on(
        threads: &dyn Threads,
    ) -> (io::Result<Handle<u32>>, Receiver<Report>, Receiver<bool>) {
        let (reports, received) = mpsc::channel();
        let (ended, end) = mpsc::channel();
        let build = move |_| Probe {
            reports,
            panics: false,
        };
        let gone = move |crashed| ended.send(crashed).unwrap();
        let handle = spawn(threads, "probe", Interrupt::new(), build, gone);
        (handle, received, end)
    }

    /// A system that has no thread left.
    struct NoThreads;

    impl Threads for NoThreads {
        fn start(&self, _: &str, _: Start) -> io::Result<()> {
            Err(io::ErrorKind::WouldBlock.into())
        }
    }

    #[test]
    fn commands_come_before_steps_and_in_order() {
        let (handle, received, _end) = probe();
        let next = || received.recv_timeout(LONG).unwrap();
        assert_eq!(next(), Report::Step);
        // A park can end with no wake-up, so there may be steps in between, but few: the thread rests.
        let mut early = 0;
        for command in 1..4 {
            handle.send(command);
            let first = iter::repeat_with(next).find(|report| {
                early += usize::from(*report == Report::Step);
                *report != Report::Step
            });
            assert_eq!(first, Some(Report::Command(command)));
            assert_eq!(next(), Report::Step);
        }
        thread::sleep(Duration::from_millis(10));
        early += received.try_iter().count();
        assert!(early < 100, "{early}");
        handle.wake().notify();
        assert_eq!(next(), Report::Step);
    }

    #[test]
    fn commands_sent_together_are_taken_together() {
        let mailbox = Mailbox::new(Interrupt::new());
        let mut taken = Vec::new();
        assert!(mailbox.take(&mut taken) && taken.is_empty());
        for command in 1..4 {
            mailbox.send(command);
        }
        assert!(mailbox.take(&mut taken));
        assert_eq!(taken, [1, 2, 3]);
        assert!(mailbox.take(&mut taken));
        assert_eq!(taken, [1, 2, 3]);
        mailbox.send(4);
        mailbox.close();
        assert!(!mailbox.take(&mut taken));
    }

    #[test]
    fn a_worker_that_is_busy_goes_on_at_once() {
        struct Counter {
            count: u32,
            goal: u32,
            steps: Sender<u32>,
        }
        impl Worker for Counter {
            type Command = u32;
            fn command(&mut self, goal: u32) {
                self.goal = goal;
            }
            fn step(&mut self) -> Step {
                if self.count == self.goal {
                    return Step::Wait(REST);
                }
                self.count += 1;
                let _ = self.steps.send(self.count);
                Step::Busy
            }
        }
        let (steps, received) = mpsc::channel();
        let build = move |_| Counter {
            count: 0,
            goal: 0,
            steps,
        };
        let handle = spawn(&OwnThreads, "counter", Interrupt::new(), build, |_| {}).unwrap();
        handle.send(100);
        for step in 1..=100 {
            assert_eq!(received.recv_timeout(LONG), Ok(step));
        }
    }

    #[test]
    fn the_thread_says_how_it_ended() {
        let (handle, _received, end) = probe();
        drop(handle);
        assert_eq!(end.recv_timeout(LONG), Ok(false));
        let (handle, _received, end) = probe();
        handle.send(7);
        assert_eq!(end.recv_timeout(LONG), Ok(true));
        // One that never starts has crashed too.
        let (handle, _received, end) = probe_on(&NoThreads);
        assert!(handle.is_err());
        assert_eq!(end.try_recv(), Ok(true));
    }

    #[test]
    fn a_panic_is_told_after_the_unwinding() {
        let (told, end) = mpsc::channel();
        let build = |_| Probe {
            reports: mpsc::channel().0,
            panics: false,
        };
        let gone = move |crashed| told.send((crashed, thread::panicking())).unwrap();
        let handle = spawn(&OwnThreads, "probe", Interrupt::new(), build, gone).unwrap();
        handle.send(7);
        // So the end may call code that panics in turn, without ending the process.
        assert_eq!(end.recv_timeout(LONG), Ok((true, false)));
    }

    #[test]
    fn an_address_reaches_the_worker_until_it_ends() {
        let (given, address) = mpsc::channel();
        let (reports, received) = mpsc::channel();
        let build = move |address: Address<u32>| {
            given.send(address).unwrap();
            Probe {
                reports,
                panics: false,
            }
        };
        let handle = spawn(&OwnThreads, "probe", Interrupt::new(), build, |_| {}).unwrap();
        let address = address.recv_timeout(LONG).unwrap();
        address.clone().send(3);
        let next = || received.recv_timeout(LONG);
        let first = iter::from_fn(|| next().ok()).find(|report| *report != Report::Step);
        assert_eq!(first, Some(Report::Command(3)));
        drop(handle);
        // The worker goes, and with it the sender of the reports.
        let ended = (0..100).find_map(|_| next().err());
        assert_eq!(ended, Some(RecvTimeoutError::Disconnected));
        address.send(4);
    }

    #[test]
    fn an_interrupt_belongs_to_a_command_that_waits() {
        let interrupt = Interrupt::new();
        let mailbox = Mailbox::new(interrupt.clone());
        let count = 100_000_u32;
        let (go, wait_for_go) = mpsc::channel();
        let (sent, wait_for_sent) = mpsc::channel();
        thread::scope(|scope| {
            let mailbox = &mailbox;
            scope.spawn(move || {
                wait_for_go.recv_timeout(LONG).unwrap();
                mailbox.send(0);
                sent.send(()).unwrap();
                for command in 1..count {
                    mailbox.send(command);
                }
                mailbox.close();
            });
            let mut taken = Vec::new();
            let mut seen = 0;
            let mut open = true;
            let start = Instant::now();
            let mut first = true;
            while open {
                assert!(start.elapsed() < LONG);
                open = mailbox.take(&mut taken);
                for command in taken.drain(..) {
                    assert_eq!(command, seen);
                    seen += 1;
                }
                if first {
                    go.send(()).unwrap();
                    wait_for_sent.recv_timeout(LONG).unwrap();
                    first = false;
                }
                // Set again only with a command or the end, which the next take brings.
                if interrupt.is_triggered() {
                    open = mailbox.take(&mut taken);
                    assert!(!open || !taken.is_empty());
                }
            }
            // The last commands can wait in a closed mailbox, where nobody needs them.
            assert!(seen <= count);
        });
        assert!(interrupt.is_triggered());
    }
}
