//! The sound device, as the engine sees it. Opening and waking it happen on the sound thread, which answers.

use super::{Action, SECOND};

/// How long the device may take to answer.
const PATIENCE: i64 = 2 * SECOND;

/// How long a device stays awake without need.
const IDLE: i64 = 5 * SECOND;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Output {
    Closed,
    /// Asked to open.
    Opening {
        until: i64,
    },
    Awake,
    Suspended,
    /// Asked to wake up.
    Resuming {
        until: i64,
    },
    /// Cannot be opened, or does not answer. Playback goes on without sound.
    Failed {
        /// An answer may still come.
        asked: bool,
    },
}

impl Output {
    /// Makes sure that the device is awake, or on its way there.
    pub(super) fn wake(&mut self, at: i64, out: &mut Vec<Action>) {
        let until = at.saturating_add(PATIENCE);
        let (next, action) = match self {
            Output::Closed => (Output::Opening { until }, Action::OpenOutput),
            Output::Suspended => (Output::Resuming { until }, Action::Resume),
            Output::Failed { asked: false } => (Output::Failed { asked: true }, Action::OpenOutput),
            Output::Opening { .. }
            | Output::Awake
            | Output::Resuming { .. }
            | Output::Failed { asked: true } => return,
        };
        *self = next;
        out.push(action);
    }

    /// Whether the device has a clock.
    pub(super) fn has_answered(self) -> bool {
        matches!(
            self,
            Output::Awake | Output::Suspended | Output::Resuming { .. }
        )
    }

    pub(super) fn has_failed(self) -> bool {
        matches!(self, Output::Failed { .. })
    }

    /// When the device should have answered.
    pub(super) fn answer_by(self) -> Option<i64> {
        match self {
            Output::Opening { until } | Output::Resuming { until } => Some(until),
            _ => None,
        }
    }

    /// When to suspend a device that nobody has needed since `idle`.
    pub(super) fn suspend_at(self, idle: Option<i64>) -> Option<i64> {
        idle.filter(|_| self == Output::Awake)
            .map(|idle| idle.saturating_add(IDLE))
    }
}
