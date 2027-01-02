//! Carries the player's events from the thread of the engine to the interface: one wake-up at a time, and of what
//! comes many times a second only the newest.
#![forbid(unsafe_code)]

use std::mem;
use std::sync::{Arc, Mutex};

use koma_core::PlayerEvent;

use crate::workers::lock;

#[derive(Default)]
struct Waiting {
    events: Vec<PlayerEvent>,
    /// A wake-up is open: `wake` was called and `take` not yet.
    woken: bool,
    closed: bool,
}

/// What one player reports, until the interface takes it. A new position, picture or subtitle report takes the place of
/// the waiting one of its kind, unless a state came between them; states are never dropped. Each player gets its own,
/// which is closed when the player is replaced.
pub struct PlayerEvents {
    waiting: Mutex<Waiting>,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl PlayerEvents {
    /// Nothing waits yet. `wake` tells the interface to call [`take`](Self::take). It is called on the thread that puts
    /// an event, without the lock, and only when no wake-up is open. It must not panic.
    #[must_use]
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            waiting: Mutex::default(),
            wake: Box::new(wake),
        })
    }

    /// Adds an event, at the end of what waits.
    pub fn put(&self, event: PlayerEvent) {
        let wake = {
            let mut waiting = lock(&self.waiting);
            if waiting.closed {
                return;
            }
            replace(&mut waiting.events, event);
            !mem::replace(&mut waiting.woken, true)
        };
        // Without the lock: `wake` may call back.
        if wake {
            (self.wake)();
        }
    }

    /// Takes what waits, oldest first, so that the next event wakes again.
    #[must_use]
    pub fn take(&self) -> Vec<PlayerEvent> {
        let mut waiting = lock(&self.waiting);
        waiting.woken = false;
        mem::take(&mut waiting.events)
    }

    /// Drops what waits and what comes later.
    pub fn close(&self) {
        let mut waiting = lock(&self.waiting);
        waiting.closed = true;
        waiting.events.clear();
    }
}

/// Puts `event` last, in the place of an older one of its kind that came after the last state.
fn replace(events: &mut Vec<PlayerEvent>, event: PlayerEvent) {
    use PlayerEvent::{Picture, Position, State, Subtitles};
    if matches!(event, Position(_) | Picture | Subtitles) {
        let kind = mem::discriminant(&event);
        let older = events
            .iter()
            .rev()
            .take_while(|older| !matches!(older, State(_)))
            .position(|older| mem::discriminant(older) == kind);
        if let Some(back) = older {
            events.remove(events.len() - 1 - back);
        }
    }
    events.push(event);
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use koma_core::{MediaTime, PlayerState, TrackId};

    use super::*;

    fn position(seconds: i64) -> PlayerEvent {
        PlayerEvent::Position(MediaTime::from_millis(seconds * 1000).unwrap())
    }

    fn state(state: PlayerState) -> PlayerEvent {
        PlayerEvent::State(state)
    }

    /// The events, and how often they woke.
    fn events() -> (Arc<PlayerEvents>, Arc<AtomicUsize>) {
        let wakes = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&wakes);
        let events = PlayerEvents::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        (events, wakes)
    }

    #[test]
    fn one_wake_for_many_events() {
        let (events, wakes) = events();
        assert_eq!(events.take(), []);
        events.put(position(1));
        events.put(PlayerEvent::Picture);
        events.put(state(PlayerState::Playing));
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        assert_eq!(events.take().len(), 3);
        assert_eq!(events.take(), []);
        events.put(PlayerEvent::Picture);
        events.put(PlayerEvent::Picture);
        assert_eq!(wakes.load(Ordering::SeqCst), 2);
        assert_eq!(events.take(), [PlayerEvent::Picture]);
    }

    #[test]
    fn states_keep_their_order() {
        let (events, _) = events();
        let states = [
            PlayerState::Opening,
            PlayerState::Playing,
            PlayerState::Paused,
            PlayerState::Playing,
        ]
        .map(state);
        for event in states {
            events.put(event);
        }
        assert_eq!(events.take(), states);
    }

    #[test]
    fn a_newer_one_takes_the_place_of_its_kind() {
        let (events, _) = events();
        let failed = PlayerEvent::TrackFailed {
            id: TrackId(1),
            error: koma_core::PlaybackError::InvalidData,
        };
        for event in [
            position(1),
            PlayerEvent::Picture,
            PlayerEvent::Subtitles,
            failed,
            failed,
            position(2),
            PlayerEvent::Picture,
            PlayerEvent::Subtitles,
        ] {
            events.put(event);
        }
        // At the end of the list. Other kinds are all kept.
        let expected = [
            failed,
            failed,
            position(2),
            PlayerEvent::Picture,
            PlayerEvent::Subtitles,
        ];
        assert_eq!(events.take(), expected);
    }

    #[test]
    fn a_picture_does_not_replace_a_position() {
        let (events, _) = events();
        let both = [position(1), PlayerEvent::Picture];
        for event in both {
            events.put(event);
        }
        assert_eq!(events.take(), both);
    }

    #[test]
    fn a_position_does_not_cross_a_state() {
        let (events, _) = events();
        let paused = state(PlayerState::Paused);
        let playing = state(PlayerState::Playing);
        for event in [
            position(1),
            paused,
            position(2),
            position(3),
            playing,
            position(4),
        ] {
            events.put(event);
        }
        let expected = [position(1), paused, position(3), playing, position(4)];
        assert_eq!(events.take(), expected);
    }

    #[test]
    fn a_closed_one_takes_nothing() {
        let (events, wakes) = events();
        events.put(position(1));
        events.close();
        assert_eq!(events.take(), []);
        events.put(state(PlayerState::Playing));
        assert_eq!(events.take(), []);
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_wake_may_take_at_once() {
        let slot: Arc<Mutex<Option<Arc<PlayerEvents>>>> = Arc::default();
        let (taken, got) = std::sync::mpsc::channel();
        let inner = Arc::clone(&slot);
        let events = PlayerEvents::new(move || {
            let events = lock(&inner).clone().unwrap();
            taken.send(events.take()).unwrap();
        });
        *lock(&slot) = Some(Arc::clone(&events));
        let put = Arc::clone(&events);
        // On a thread of its own, so that a wake under the lock fails the test and does not hang it.
        std::thread::spawn(move || put.put(PlayerEvent::Picture));
        let taken = got.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(taken, [PlayerEvent::Picture]);
        lock(&slot).take();
    }
}
