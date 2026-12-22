//! What the player is told and what it reports (design doc §7.1). The interface sends [`Command`]s and follows [`PlayerEvent`]s.

use crate::{MediaTime, Playable, SourceError, TextStyle, TrackId, TrackKind};

/// A playback speed in thousandths of the normal speed, from a quarter to twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Speed(u16);

impl Speed {
    /// The normal speed.
    pub const NORMAL: Self = Self(1_000);

    /// A speed of `thousandths`, from 250 to 2,000; `None` outside.
    #[must_use]
    pub const fn new(thousandths: u16) -> Option<Self> {
        match thousandths {
            250..=2_000 => Some(Self(thousandths)),
            _ => None,
        }
    }

    /// The speed in thousandths of the normal speed.
    #[must_use]
    pub const fn thousandths(self) -> u16 {
        self.0
    }
}

/// What the player is asked to do. Times are Playable time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Opens a Playable in place of the current one.
    Open {
        /// What to play.
        playable: Playable,
        /// Where to start.
        at: MediaTime,
        /// Whether to show the first picture and wait.
        paused: bool,
    },
    /// Plays. After the end it starts again at the beginning, and after an error it tries again.
    Play,
    /// Pauses.
    Pause,
    /// Ends playback and closes everything.
    Stop,
    /// Goes to exactly this time, and ends scrubbing.
    Seek(MediaTime),
    /// Shows a picture near this time without sound, while the viewer drags or holds a seek key down. A [`Command::Seek`] has to follow when they let
    /// go. One seek after the other would show no picture until the last, because each ends the one before.
    Scrub(MediaTime),
    /// Changes the speed; the pitch stays.
    SetSpeed(Speed),
    /// Sets the volume in percent. More than 100 counts as 100.
    SetVolume(u8),
    /// Makes the sound louder by this many percent. More than 300 counts as 300.
    SetBoost(u16),
    /// Moves the sound later against the picture, or earlier when negative.
    SetAudioDelay(MediaTime),
    /// Shows the subtitles later against the picture, or earlier when negative.
    SetSubtitleDelay(MediaTime),
    /// Draws the subtitles that carry no style of their own like this.
    SetSubtitleStyle(TextStyle),
    /// Plays another track of this kind, or none.
    SelectTrack {
        /// The kind of track.
        kind: TrackKind,
        /// The track, or `None` to switch the kind off.
        id: Option<TrackId>,
    },
}

/// What the player is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerState {
    /// Nothing is open.
    Idle,
    /// A Playable is being opened.
    Opening,
    /// Playback waits for data.
    Buffering,
    /// Sound and picture run.
    Playing,
    /// Paused by the viewer.
    Paused,
    /// On the way to another time.
    Seeking,
    /// Everything was played.
    Ended,
    /// Playback failed. [`Command::Play`] and [`Command::Seek`] try again.
    Error(PlaybackError),
}

/// What the player reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerEvent {
    /// The player does something else now.
    State(PlayerState),
    /// The Playable time that is heard and seen.
    Position(MediaTime),
    /// The tracks that play.
    Tracks {
        /// The video track.
        video: Option<TrackId>,
        /// The audio track.
        audio: Option<TrackId>,
        /// The subtitle track.
        subtitle: Option<TrackId>,
    },
    /// The first picture after an open or a seek is ready. Draw once, also while paused.
    Picture,
    /// The subtitle to show has changed: draw once, also while paused.
    Subtitles,
    /// A track cannot be played. The others go on.
    TrackFailed {
        /// The track.
        id: TrackId,
        /// Why.
        error: PlaybackError,
    },
    /// Sound reaches a device again, or no longer does.
    SoundOutput {
        /// Whether there is a device.
        available: bool,
    },
}

/// Why something cannot be played. Messages carry no user data (ADR-0028).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PlaybackError {
    /// The source could not deliver the file.
    #[error("the source failed: {0}")]
    Source(SourceError),
    /// The file is damaged or not media.
    #[error("the file is damaged or not a media file")]
    InvalidData,
    /// Koma has no decoder for it.
    #[error("the format is not supported")]
    UnsupportedCodec,
    /// The file has more streams or chapters than Koma accepts (ADR-0026).
    #[error("the file has too many streams or chapters")]
    LimitExceeded,
    /// There is neither a video nor an audio track.
    #[error("there is nothing to play")]
    NothingToPlay,
    /// Anything else.
    #[error("playback failed")]
    Failed,
}

/// The factor for the samples at `volume` percent with `boost` percent on top: 1.0 is the sound as it is, and 4.0 the most.
#[must_use]
pub fn gain(volume: u8, boost: u16) -> f32 {
    f32::from(volume.min(100)) / 100.0 * (1.0 + f32::from(boost.min(300)) / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds_run_from_a_quarter_to_twice() {
        assert_eq!(Speed::new(249), None);
        assert_eq!(Speed::new(250).map(Speed::thousandths), Some(250));
        assert_eq!(Speed::new(2_000).map(Speed::thousandths), Some(2_000));
        assert_eq!(Speed::new(2_001), None);
        assert_eq!(Speed::new(1_000), Some(Speed::NORMAL));
    }

    #[test]
    fn volume_and_boost_give_one_factor_with_limits() {
        for (volume, boost, factor) in [
            (100, 0, 1.0_f32),
            (50, 0, 0.5),
            (50, 100, 1.0),
            (100, 300, 4.0),
            (0, 300, 0.0),
            (255, 999, 4.0),
        ] {
            assert_eq!(
                gain(volume, boost).to_bits(),
                factor.to_bits(),
                "{volume} % and {boost} %"
            );
        }
    }

    #[test]
    fn every_error_has_a_message_of_its_own() {
        let all = [
            PlaybackError::Source(SourceError::NotFound),
            PlaybackError::InvalidData,
            PlaybackError::UnsupportedCodec,
            PlaybackError::LimitExceeded,
            PlaybackError::NothingToPlay,
            PlaybackError::Failed,
        ];
        let messages: std::collections::HashSet<_> = all.iter().map(ToString::to_string).collect();
        assert_eq!(messages.len(), all.len());
        assert_eq!(all[0].to_string(), "the source failed: not found");
    }
}
