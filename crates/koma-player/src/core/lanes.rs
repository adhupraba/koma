//! Whether sound and picture are ready.

use koma_core::PlaybackError;

/// One of the two ways from the demux thread to the viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lane {
    Video,
    Audio,
}

/// What a decoder thread reports about its lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Level {
    /// The first picture is there.
    Arrived,
    /// There is enough to play.
    Ready,
    /// The file has no pictures for long, so playback does not wait for one.
    Absent,
    /// Nothing is left, and more should come.
    Starved,
    /// Everything is decoded.
    Ended,
    /// The track cannot be played.
    Broken(PlaybackError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Not in use.
    Off,
    Waiting,
    Ready,
    /// The file has nothing for this lane for long, and playback goes on without it.
    Absent,
    Ended,
}

/// The lanes of one epoch.
#[derive(Clone, Copy, Debug)]
pub(super) struct Lanes {
    video: State,
    audio: State,
    /// The first picture is there, or none comes for long.
    picture: bool,
}

impl Lanes {
    /// The lanes in use, with nothing in them.
    pub(super) fn new(video: bool, audio: bool) -> Self {
        let lane = |used| if used { State::Waiting } else { State::Off };
        Self {
            video: lane(video),
            audio: lane(audio),
            picture: false,
        }
    }

    /// Takes in what a decoder thread reports. `false` when the lane is off, and stays so.
    pub(super) fn set(&mut self, lane: Lane, level: Level) -> bool {
        let state = match lane {
            Lane::Video => &mut self.video,
            Lane::Audio => &mut self.audio,
        };
        if *state == State::Off {
            return false;
        }
        match level {
            Level::Arrived => self.picture = true,
            Level::Ready => *state = State::Ready,
            Level::Absent => {
                *state = State::Absent;
                self.picture = true;
            }
            // That was to be expected.
            Level::Starved if *state == State::Absent => {}
            Level::Starved => *state = State::Waiting,
            Level::Ended => *state = State::Ended,
            Level::Broken(_) => *state = State::Off,
        }
        true
    }

    /// Whether the sound is in use.
    pub(super) fn has_sound(self) -> bool {
        self.audio != State::Off
    }

    /// Goes on without the sound.
    pub(super) fn drop_sound(&mut self) {
        self.audio = State::Off;
    }

    /// Whether no lane is in use.
    pub(super) fn are_off(self) -> bool {
        self.video == State::Off && self.audio == State::Off
    }

    /// Whether everything is decoded.
    pub(super) fn have_ended(self) -> bool {
        let done = |lane| matches!(lane, State::Off | State::Ended);
        done(self.video) && done(self.audio)
    }

    /// Whether there is something to show for this epoch: the first picture, or, when none comes, the sound.
    pub(super) fn has_arrived(self) -> bool {
        self.picture
            || matches!(self.video, State::Off | State::Ended) && self.audio != State::Waiting
    }

    /// Whether playback can run. Sound needs a device that is awake.
    pub(super) fn are_ready(self, awake: bool) -> bool {
        self.video != State::Waiting
            && (self.audio == State::Off || self.audio != State::Waiting && awake)
    }
}
