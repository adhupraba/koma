//! What is open, and the state that follows from it.

use std::sync::Arc;

use koma_core::{MediaTime, Playable, PlaybackError, PlayerEvent, PlayerState, TrackId, TrackKind};

use super::lanes::{Lane, Lanes, Level};
use super::{Action, Then};

/// The subtitle track that shows without being asked for: the first forced one in the language of the sound, else the
/// first default one, else none.
fn default_subtitle(playable: &Playable, audio: Option<TrackId>) -> Option<TrackId> {
    let sound = playable
        .tracks()
        .iter()
        .find(|track| Some(track.id) == audio);
    let language = sound.and_then(|track| track.language.as_deref());
    let subtitles = || {
        let tracks = playable.tracks().iter();
        tracks.filter(|track| track.kind == TrackKind::Subtitle)
    };
    let forced = subtitles().find(|track| {
        let languages = language.zip(track.language.as_deref());
        // The case of a tag can differ from its source's.
        track.forced && languages.is_some_and(|(sound, own)| sound.eq_ignore_ascii_case(own))
    });
    let default = || subtitles().find(|track| track.default);
    forced.or_else(default).map(|track| track.id)
}

/// What is open.
pub(super) struct Film {
    pub(super) playable: Arc<Playable>,
    pub(super) video: Option<TrackId>,
    pub(super) audio: Option<TrackId>,
    pub(super) subtitle: Option<TrackId>,
    pub(super) paused: bool,
    pub(super) error: Option<PlaybackError>,
    pub(super) phase: Phase,
    /// Where this epoch began.
    pub(super) target: MediaTime,
    pub(super) lanes: Lanes,
    /// The viewer drags.
    pub(super) scrub: Option<Scrub>,
    /// What the demux thread has said about the end.
    pub(super) read: Option<(MediaTime, Then)>,
    /// The demux thread reads the sound, also when nobody hears it.
    pub(super) reads_sound: bool,
    /// Tracks whose failure the viewer knows.
    failed: Vec<TrackId>,
}

/// How far this epoch has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    /// Nothing has arrived since the film was opened.
    Opening,
    /// Nothing has arrived since the last seek.
    Seeking,
    /// There is something to show.
    Arrived,
    /// Everything has been heard and seen.
    Ended,
}

/// A drag along the timeline.
#[derive(Clone, Copy)]
pub(super) struct Scrub {
    /// The newest place, which waits until the last one has shown its picture. Otherwise fast dragging would never show one.
    pub(super) next: Option<MediaTime>,
}

impl Film {
    /// With the default picture and sound track, else the first, and the subtitle track that [`default_subtitle`] gives.
    pub(super) fn new(playable: Playable, paused: bool) -> Self {
        let track = |kind| {
            let mut tracks = playable.tracks().iter().filter(|track| track.kind == kind);
            let first = tracks.clone().next();
            let default = tracks.find(|track| track.default);
            default.or(first).map(|track| track.id)
        };
        let video = track(TrackKind::Video);
        let audio = track(TrackKind::Audio);
        Self {
            video,
            audio,
            subtitle: default_subtitle(&playable, audio),
            playable: Arc::new(playable),
            paused,
            error: None,
            phase: Phase::Opening,
            target: MediaTime::ZERO,
            lanes: Lanes::new(false, false),
            scrub: None,
            read: None,
            reads_sound: false,
            failed: Vec::new(),
        }
    }

    /// Tells which tracks play.
    pub(super) fn tracks(&self) -> Action {
        Action::Tell(PlayerEvent::Tracks {
            video: self.video,
            audio: self.audio,
            subtitle: self.subtitle,
        })
    }

    /// Chooses a track, or none of its kind. `false` when that changes nothing.
    pub(super) fn select(&mut self, kind: TrackKind, id: Option<TrackId>) -> bool {
        let mut tracks = self.playable.tracks().iter();
        let known = id.is_none_or(|id| tracks.any(|track| (track.id, track.kind) == (id, kind)));
        let selected = match kind {
            TrackKind::Video => &mut self.video,
            TrackKind::Audio => &mut self.audio,
            TrackKind::Subtitle => &mut self.subtitle,
        };
        if !known || *selected == id {
            return false;
        }
        *selected = id;
        // Its failure is news again.
        self.failed.retain(|failed| Some(*failed) != id);
        true
    }

    /// Whether there is a video track, not known to be broken.
    pub(super) fn has_picture(&self) -> bool {
        self.video.is_some_and(|id| !self.failed.contains(&id))
    }

    /// Whether there is a sound track, not known to be broken.
    pub(super) fn has_sound(&self) -> bool {
        self.audio.is_some_and(|id| !self.failed.contains(&id))
    }

    /// `time` inside the film, for the viewer.
    pub(super) fn limit(&self, time: MediaTime) -> MediaTime {
        time.clamp(MediaTime::ZERO, self.playable.duration())
    }

    /// Tells the viewer the position.
    pub(super) fn tell(&self, position: MediaTime) -> Action {
        Action::Tell(PlayerEvent::Position(self.limit(position)))
    }

    /// Where the data ends, and what follows. While nothing is heard or seen the claimed length counts too: the sound thread can hang, and then
    /// its full queue stops the demux thread before the end.
    pub(super) fn end(&self) -> Option<(MediaTime, Then)> {
        let claimed = || (self.playable.duration(), Then::Finish);
        self.read.or_else(|| self.lanes.are_off().then(claimed))
    }

    /// Takes in what a decoder thread reports.
    pub(super) fn level(&mut self, lane: Lane, level: Level, out: &mut Vec<Action>) {
        if !self.lanes.set(lane, level) {
            return;
        }
        let track = match lane {
            Lane::Video => self.video,
            Lane::Audio => self.audio,
        };
        match (level, track) {
            (Level::Arrived, _) => out.push(Action::Tell(PlayerEvent::Picture)),
            (Level::Ready, Some(track)) => self.failed.retain(|failed| *failed != track),
            (Level::Broken(error), Some(id)) => self.track_failed(id, error, out),
            _ => {}
        }
    }

    /// Tells the viewer that a track cannot be played, once until it is chosen again.
    pub(super) fn track_failed(
        &mut self,
        id: TrackId,
        error: PlaybackError,
        out: &mut Vec<Action>,
    ) {
        if !self.failed.contains(&id) {
            self.failed.push(id);
            out.push(Action::Tell(PlayerEvent::TrackFailed { id, error }));
        }
    }

    /// Begins a new epoch with these lanes.
    pub(super) fn restart(&mut self, lanes: Lanes) {
        self.lanes = lanes;
        self.read = None;
        if self.phase != Phase::Opening {
            self.phase = Phase::Seeking;
        }
        // Without lanes there is nothing to wait for.
        self.arrive();
    }

    /// Whether nothing of this epoch has arrived.
    pub(super) fn is_waiting(&self) -> bool {
        matches!(self.phase, Phase::Opening | Phase::Seeking)
    }

    /// Notes when the first of this epoch has arrived.
    pub(super) fn arrive(&mut self) {
        if self.is_waiting() && self.lanes.has_arrived() {
            self.phase = Phase::Arrived;
        }
    }

    /// Whether it plays or is about to: there is no error, it has not ended, and the viewer does not drag.
    pub(super) fn is_live(&self) -> bool {
        self.error.is_none() && self.phase != Phase::Ended && self.scrub.is_none()
    }

    /// Stops with an error, which also ends a drag. Trying again goes on at `position`.
    pub(super) fn fail(&mut self, position: MediaTime, error: PlaybackError) {
        self.target = position;
        self.error = Some(error);
        self.scrub = None;
    }

    /// The public state. `awake`: the sound device works.
    pub(super) fn state(&self, awake: bool) -> PlayerState {
        if let Some(error) = self.error {
            return PlayerState::Error(error);
        }
        match self.phase {
            Phase::Opening => PlayerState::Opening,
            Phase::Seeking => PlayerState::Seeking,
            Phase::Ended => PlayerState::Ended,
            Phase::Arrived if self.scrub.is_some() => PlayerState::Seeking,
            Phase::Arrived if self.paused => PlayerState::Paused,
            Phase::Arrived if self.lanes.are_ready(awake) => PlayerState::Playing,
            Phase::Arrived => PlayerState::Buffering,
        }
    }
}
