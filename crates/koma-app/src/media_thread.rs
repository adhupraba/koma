//! The thread `koma-media`: it tells the system what plays, for the media keys and the system's media panel, and keeps
//! the computer awake while a film plays (ADR-0013, ADR-0031). Both can wait for D-Bus, so the interface only leaves the
//! newest state here, and a newer one replaces one that still waits.
#![forbid(unsafe_code)]

use std::io;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use koma_platform::{MediaControlsError, NowPlaying, PlaybackStatus, SleepError};

use crate::crash::catch_non_fatal;
use crate::threads::ThreadGroup;
use crate::workers::lock;

/// What the system is to know: one snapshot of the film on the screen.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct MediaState {
    /// The film that is open; `None` without one.
    pub now: Option<NowPlaying>,
    /// Whether it plays.
    pub status: PlaybackStatus,
    /// Where it is.
    pub position: Duration,
    /// The computer has to stay awake.
    pub awake: bool,
}

/// The services of the system; a fake in tests. Its calls can wait for D-Bus. The thread drops it at its end, which
/// has to let go of sleep and of the media keys.
pub trait MediaPort: Send {
    /// Claims the media keys, in the place of an earlier claim.
    ///
    /// # Errors
    /// When the system has no such service or does not give it.
    fn connect(&mut self) -> Result<(), MediaControlsError>;

    /// Shows what plays; without a film, an empty one.
    ///
    /// # Errors
    /// When the claim is lost.
    fn show(&mut self, now: &NowPlaying) -> Result<(), MediaControlsError>;

    /// Tells whether it plays.
    ///
    /// # Errors
    /// When the claim is lost.
    fn status(&mut self, status: PlaybackStatus) -> Result<(), MediaControlsError>;

    /// Tells where it is.
    ///
    /// # Errors
    /// When the claim is lost.
    fn position(&mut self, position: Duration) -> Result<(), MediaControlsError>;

    /// Keeps the computer awake, or lets it sleep again. `true` can come again while it is kept awake.
    ///
    /// # Errors
    /// When the system has no such service or does not do it.
    fn stay_awake(&mut self, awake: bool) -> Result<(), SleepError>;
}

/// Where the interface leaves what `koma-media` has to tell. The lock is only held to put or take it.
#[derive(Default)]
struct Inbox {
    slot: Mutex<Slot>,
    news: Condvar,
}

#[derive(Default)]
struct Slot {
    state: Option<MediaState>,
    stopped: bool,
}

impl Slot {
    /// Neither a state to tell nor the end.
    fn is_idle(&self) -> bool {
        !self.stopped && self.state.is_none()
    }
}

/// The handle of the thread `koma-media`.
pub struct MediaThread {
    inbox: Arc<Inbox>,
    /// Holds the thread until it was joined.
    group: Option<ThreadGroup>,
}

impl MediaThread {
    /// Starts the thread, which owns `port`. Nothing is asked of the system before the first film.
    ///
    /// # Errors
    /// When the system cannot start the thread.
    pub fn start(port: Box<dyn MediaPort>) -> io::Result<Self> {
        Self::start_in(ThreadGroup::system(), port)
    }

    fn start_in(mut group: ThreadGroup, port: Box<dyn MediaPort>) -> io::Result<Self> {
        let inbox = Arc::new(Inbox::default());
        let news = Arc::clone(&inbox);
        let run = move || run(&news, port);
        group.start("koma-media".to_owned(), Box::new(run))?;
        Ok(Self {
            inbox,
            group: Some(group),
        })
    }

    /// Leaves the newest state, without waiting for the system.
    pub fn set(&self, state: MediaState) {
        lock(&self.inbox.slot).state = Some(state);
        self.inbox.news.notify_one();
    }

    /// Ends the thread, which lets go of the port. A state that still waits is not told. Whether the thread ended
    /// within `limit`: a service that hangs does not hold the end of the program.
    pub fn join_within(&mut self, limit: Duration) -> bool {
        lock(&self.inbox.slot).stopped = true;
        self.inbox.news.notify_one();
        self.group
            .take()
            .is_none_or(|group| group.join_within(limit))
    }
}

impl Inbox {
    /// The next state, once there is one; `None` after the end.
    fn next(&self) -> Option<MediaState> {
        // `wait_while` and no loop of our own: whether the thread ever has to wait depends on how the threads are run.
        let mut slot = self
            .news
            .wait_while(lock(&self.slot), |slot| slot.is_idle())
            .unwrap_or_else(PoisonError::into_inner);
        if slot.stopped {
            None
        } else {
            slot.state.take()
        }
    }
}

/// Tells the system each state until the thread is ended.
fn run(inbox: &Inbox, port: Box<dyn MediaPort>) {
    let mut teller = Teller::new(port);
    while let Some(state) = inbox.next() {
        teller.tell(state);
    }
}

/// What the thread has told the system.
struct Teller {
    port: Box<dyn MediaPort>,
    /// The state given last.
    last: MediaState,
    /// The media keys are claimed.
    connected: bool,
}

impl Teller {
    fn new(port: Box<dyn MediaPort>) -> Self {
        Self {
            port,
            last: MediaState::default(),
            connected: false,
        }
    }

    /// Tells what changed since the state before. A panic in a call ends only this state (ADR-0066): it counts as
    /// told, so that the next positions do not try again, and the next film claims the media keys anew.
    fn tell(&mut self, state: MediaState) {
        if catch_non_fatal(|| self.changes(&state)).is_err() {
            self.connected = false;
            tracing::error!("telling the system panicked");
        }
        self.last = state;
    }

    /// The calls for `state`. The media keys are claimed for the first film, and again for the next one after a
    /// failure, so a service that fails is tried once for each film.
    fn changes(&mut self, state: &MediaState) {
        let another = state.now.is_some() && state.now != self.last.now;
        // Not with each state: positions come four times a second.
        if (state.awake != self.last.awake || (another && state.awake))
            && let Err(error) = self.port.stay_awake(state.awake)
        {
            log_sleep(error);
        }
        let connects = another && !self.connected;
        if connects {
            match self.port.connect() {
                Ok(()) => self.connected = true,
                Err(error) => log_controls(error),
            }
        }
        if self.connected
            && let Err(error) = self.report(state, connects)
        {
            self.connected = false;
            log_controls(error);
        }
    }

    /// The parts of `state` that differ from the last one, or `all` of them.
    fn report(&mut self, state: &MediaState, all: bool) -> Result<(), MediaControlsError> {
        if all || state.now != self.last.now {
            self.port.show(&state.now.clone().unwrap_or_default())?;
        }
        if all || state.status != self.last.status {
            self.port.status(state.status)?;
        }
        if all || state.position != self.last.position {
            self.port.position(state.position)?;
        }
        Ok(())
    }
}

/// A system without the service is as it should be; anything else is worth a warning.
fn log_controls(error: MediaControlsError) {
    if error == MediaControlsError::Unsupported {
        tracing::debug!(?error, "no media controls");
    } else {
        tracing::warn!(?error, "the media controls failed");
    }
}

fn log_sleep(error: SleepError) {
    if error == SleepError::Unsupported {
        tracing::debug!(?error, "no sleep inhibition");
    } else {
        tracing::warn!(?error, "sleep cannot be prevented");
    }
}

#[cfg(test)]
mod tests;
