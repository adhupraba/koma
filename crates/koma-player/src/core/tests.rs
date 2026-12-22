use std::mem;

use koma_core::{
    Segment, SourceId, SubtitleColour, TextStyle, Track, TrackKind, TrackSource, VPath,
};
use proptest::collection::vec;
use proptest::prelude::*;

use super::*;
use PlayerState::{Buffering, Ended, Idle, Opening, Paused, Playing, Seeking};

const MS: i64 = 1_000_000;

fn ms(millis: i64) -> MediaTime {
    MediaTime::from_millis(millis).unwrap()
}

/// A film of 100 s with tracks of these kinds; the second value says whether the file marks the track as default.
fn film(tracks: &[(TrackKind, bool)]) -> Playable {
    let tracks = (0..).zip(tracks).map(|(id, (kind, default))| Track {
        default: *default,
        ..track(id, *kind)
    });
    playable(tracks.collect())
}

/// A track without a language or a mark.
fn track(id: u32, kind: TrackKind) -> Track {
    Track {
        id: TrackId(id),
        kind,
        language: None,
        title: None,
        default: false,
        forced: false,
        hearing_impaired: false,
        source: TrackSource::Embedded(vec![Some(id)]),
    }
}

/// A film of 100 s with these tracks.
fn playable(tracks: Vec<Track>) -> Playable {
    let segment = Segment {
        location: VPath::new(SourceId(1), "a.mkv").unwrap(),
        start: ms(0),
        end: ms(100_000),
    };
    Playable::new(vec![segment], vec![], tracks).unwrap()
}

/// The language of a sound track, and whether it is the default.
type Sound = (Option<&'static str>, bool);

/// The language of a subtitle track, and whether it is forced and the default.
type Subtitle = (Option<&'static str>, bool, bool);

/// A film with a picture (track 0), then these sound tracks, then these subtitle tracks.
fn subtitled(sounds: &[Sound], subtitles: &[Subtitle]) -> Playable {
    let mut tracks = vec![track(0, TrackKind::Video)];
    for &(language, default) in sounds {
        let id = u32::try_from(tracks.len()).unwrap();
        tracks.push(Track {
            language: language.map(str::to_owned),
            default,
            ..track(id, TrackKind::Audio)
        });
    }
    for &(language, forced, default) in subtitles {
        let id = u32::try_from(tracks.len()).unwrap();
        tracks.push(Track {
            language: language.map(str::to_owned),
            forced,
            default,
            ..track(id, TrackKind::Subtitle)
        });
    }
    playable(tracks)
}

fn open(playable: Playable) -> Command {
    Command::Open {
        playable,
        at: ms(0),
        paused: false,
    }
}

/// The subtitle track that a new film starts with, as the viewer and the thread are told.
fn chosen(sounds: &[Sound], subtitles: &[Subtitle]) -> Option<u32> {
    let out = Rig::new().command(open(subtitled(sounds, subtitles)));
    let Action::Tell(PlayerEvent::Tracks { subtitle, .. }) = out[0] else {
        panic!("{out:?}");
    };
    assert!(out.contains(&Action::Subtitle(subtitle)), "{out:?}");
    subtitle.map(|id| id.0)
}

const VIDEO: (TrackKind, bool) = (TrackKind::Video, false);
const AUDIO: (TrackKind, bool) = (TrackKind::Audio, false);

/// The core with a time that the test moves.
struct Rig {
    core: Core,
    at: i64,
    heard: Option<Position>,
    finished: bool,
}

impl Rig {
    fn new() -> Self {
        Self {
            core: Core::new(),
            at: 7 * SECOND,
            heard: None,
            finished: false,
        }
    }

    /// A film with these tracks, opened at 10 s.
    fn open(tracks: &[(TrackKind, bool)]) -> Self {
        let mut rig = Self::new();
        rig.command(Command::Open {
            playable: film(tracks),
            at: ms(10_000),
            paused: false,
        });
        rig
    }

    /// A film with sound and picture that plays at 10 s.
    fn playing() -> Self {
        let mut rig = Self::open(&[VIDEO, AUDIO]);
        rig.answer(Ok(()));
        rig.fill();
        rig.hear(10_000);
        assert_eq!(rig.state(), Playing);
        rig
    }

    /// Both lanes become ready.
    fn fill(&mut self) {
        self.level(Lane::Video, Level::Arrived);
        self.level(Lane::Video, Level::Ready);
        self.level(Lane::Audio, Level::Ready);
    }

    fn send(&mut self, input: Input) -> Vec<Action> {
        let now = Now {
            at: self.at,
            heard: self.heard,
            finished: self.finished,
        };
        let mut out = Vec::new();
        self.core.handle(&now, input, &mut out);
        out
    }

    fn command(&mut self, command: Command) -> Vec<Action> {
        self.send(Input::Command(command))
    }

    /// The answer to the last request for the device.
    fn answer(&mut self, result: Result<(), OutputError>) -> Vec<Action> {
        let device = self.core.device;
        self.send(Input::Output { device, result })
    }

    /// The device asked for last is gone.
    fn lose(&mut self) -> Vec<Action> {
        let device = self.core.device;
        self.send(Input::OutputLost { device })
    }

    fn level(&mut self, lane: Lane, level: Level) -> Vec<Action> {
        let epoch = self.core.epoch;
        self.send(Input::Level { epoch, lane, level })
    }

    /// The sound clock of this epoch stands at `millis`.
    fn hear(&mut self, millis: i64) {
        let epoch = self.core.epoch;
        let media = ms(millis);
        self.heard = Some(Position { epoch, media });
    }

    /// A tick `millis` later.
    fn later(&mut self, millis: i64) -> Vec<Action> {
        self.at += millis * MS;
        self.send(Input::Tick)
    }

    fn state(&self) -> PlayerState {
        self.core.told
    }
}

fn state(state: PlayerState) -> Action {
    Action::Tell(PlayerEvent::State(state))
}

fn position(millis: i64) -> Action {
    Action::Tell(PlayerEvent::Position(ms(millis)))
}

fn clock(epoch: u32, millis: i64) -> SystemClock {
    SystemClock::new(epoch, ms(millis), Speed::NORMAL)
}

#[test]
fn opening_starts_the_threads_and_the_device() {
    let mut rig = Rig::new();
    let playable = film(&[VIDEO, AUDIO]);
    let out = rig.command(Command::Open {
        playable: playable.clone(),
        at: ms(10_000),
        paused: false,
    });
    let (video, audio) = (Some(TrackId(0)), Some(TrackId(1)));
    assert_eq!(
        out,
        [
            Action::Tell(PlayerEvent::Tracks {
                video,
                audio,
                subtitle: None
            }),
            Action::Replace(Arc::new(playable)),
            Action::SubtitleDelay(MediaTime::ZERO),
            Action::SubtitleStyle(TextStyle::default()),
            Action::Subtitle(None),
            Action::Speed(Speed::NORMAL),
            Action::OpenOutput(1),
            Action::Go(Go {
                epoch: 1,
                to: ms(10_000),
                exact: true,
                video,
                audio,
            }),
            Action::Clock(Some(clock(1, 10_000))),
            position(10_000),
            state(Opening),
        ]
    );
}

#[test]
fn the_start_lies_inside_the_film() {
    for (at, to) in [(-5, 0), (100_001, 100_000)] {
        let mut rig = Rig::new();
        let out = rig.command(Command::Open {
            playable: film(&[VIDEO]),
            at: ms(at),
            paused: false,
        });
        assert!(out.contains(&position(to)), "{out:?}");
    }
}

#[test]
fn the_default_track_of_each_kind_plays() {
    let subtitle = (TrackKind::Subtitle, true);
    let marked = [AUDIO, VIDEO, subtitle, (TrackKind::Audio, true), AUDIO];
    let rig = Rig::open(&marked);
    let film = rig.core.film.as_ref().unwrap();
    assert_eq!(
        (film.video, film.audio),
        (Some(TrackId(1)), Some(TrackId(3)))
    );
    let rig = Rig::open(&[AUDIO, VIDEO, AUDIO, VIDEO]);
    let film = rig.core.film.as_ref().unwrap();
    assert_eq!(
        (film.video, film.audio),
        (Some(TrackId(1)), Some(TrackId(0)))
    );
}

#[test]
fn playback_starts_when_both_lanes_are_ready() {
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.answer(Ok(()));
    let out = rig.level(Lane::Video, Level::Arrived);
    assert_eq!(out, [Action::Tell(PlayerEvent::Picture), state(Buffering)]);
    assert_eq!(rig.level(Lane::Video, Level::Ready), []);
    let out = rig.level(Lane::Audio, Level::Ready);
    assert_eq!(out, [Action::Run(true), state(Playing)]);

    // The sound first.
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.answer(Ok(()));
    assert_eq!(rig.level(Lane::Audio, Level::Ready), []);
    rig.level(Lane::Video, Level::Arrived);
    assert_eq!(rig.state(), Buffering);
    rig.level(Lane::Video, Level::Ready);
    assert_eq!(rig.state(), Playing);

    // The device last.
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.fill();
    assert_eq!(rig.state(), Buffering);
    rig.answer(Ok(()));
    assert_eq!(rig.state(), Playing);
}

#[test]
fn a_lane_that_ended_counts_as_ready() {
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.answer(Ok(()));
    rig.level(Lane::Audio, Level::Ended);
    assert_eq!(rig.state(), Opening);
    // No picture comes any more.
    rig.level(Lane::Video, Level::Ended);
    assert_eq!(rig.state(), Playing);
}

#[test]
fn sound_alone_and_picture_alone_play() {
    let mut rig = Rig::open(&[AUDIO]);
    rig.answer(Ok(()));
    assert_eq!(rig.state(), Opening);
    rig.level(Lane::Audio, Level::Ready);
    assert_eq!(rig.state(), Playing);

    let mut rig = Rig::open(&[VIDEO]);
    assert_eq!(rig.core.output, Output::Closed);
    // There is no sound lane to fill.
    rig.level(Lane::Audio, Level::Starved);
    rig.level(Lane::Video, Level::Arrived);
    assert_eq!(rig.state(), Buffering);
    rig.level(Lane::Video, Level::Ready);
    assert_eq!(rig.state(), Playing);
}

#[test]
fn a_film_without_tracks_is_an_error() {
    let mut rig = Rig::new();
    let out = rig.command(Command::Open {
        playable: film(&[(TrackKind::Subtitle, false)]),
        at: ms(0),
        paused: false,
    });
    let (video, audio) = (None, None);
    let nothing = PlayerState::Error(PlaybackError::NothingToPlay);
    assert_eq!(
        out,
        [
            Action::Tell(PlayerEvent::Tracks {
                video,
                audio,
                subtitle: None
            }),
            // A film before it ends too.
            Action::Halt,
            state(nothing)
        ]
    );
}

#[test]
fn a_starved_lane_stops_both() {
    for lane in [Lane::Video, Lane::Audio] {
        let mut rig = Rig::playing();
        rig.hear(12_000);
        let out = rig.level(lane, Level::Starved);
        assert_eq!(
            out,
            [Action::Run(false), position(12_000), state(Buffering)]
        );
        let out = rig.level(lane, Level::Ready);
        assert_eq!(out, [Action::Run(true), state(Playing)]);
    }
}

#[test]
fn pausing_holds_and_playing_goes_on() {
    let mut rig = Rig::playing();
    rig.hear(12_000);
    let out = rig.command(Command::Pause);
    assert_eq!(out, [Action::Run(false), position(12_000), state(Paused)]);
    assert_eq!(rig.command(Command::Pause), []);
    let out = rig.command(Command::Play);
    assert_eq!(out, [Action::Run(true), state(Playing)]);
    assert_eq!(rig.command(Command::Play), []);
}

#[test]
fn a_film_paused_while_opening_shows_its_picture() {
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    assert_eq!(rig.command(Command::Pause), []);
    assert_eq!(rig.state(), Opening);
    let out = rig.level(Lane::Video, Level::Arrived);
    assert_eq!(out, [Action::Tell(PlayerEvent::Picture), state(Paused)]);

    let mut rig = Rig::new();
    rig.command(Command::Open {
        playable: film(&[VIDEO]),
        at: ms(0),
        paused: true,
    });
    rig.level(Lane::Video, Level::Arrived);
    rig.level(Lane::Video, Level::Ready);
    assert_eq!(rig.state(), Paused);
}

#[test]
fn reports_of_an_older_epoch_change_nothing() {
    let mut rig = Rig::open(&[VIDEO]);
    rig.command(Command::Open {
        playable: film(&[VIDEO]),
        at: ms(0),
        paused: false,
    });
    for level in [Level::Arrived, Level::Ready] {
        let lane = Lane::Video;
        assert_eq!(
            rig.send(Input::Level {
                epoch: 1,
                lane,
                level
            }),
            []
        );
    }
    assert_eq!(rig.state(), Opening);
    rig.level(Lane::Video, Level::Arrived);
    assert_eq!(rig.state(), Buffering);
}

#[test]
fn a_second_film_takes_the_place_of_the_first() {
    let mut rig = Rig::playing();
    let second = film(&[AUDIO]);
    let out = rig.command(Command::Open {
        playable: second.clone(),
        at: ms(0),
        paused: false,
    });
    assert_eq!(
        out[1..7],
        [
            Action::Replace(Arc::new(second)),
            Action::SubtitleDelay(MediaTime::ZERO),
            Action::SubtitleStyle(TextStyle::default()),
            Action::Subtitle(None),
            Action::Speed(Speed::NORMAL),
            Action::Run(false),
        ]
    );
    // The device is open, so its clock counts at once.
    assert!(!out.iter().any(opens));
    assert!(out.contains(&Action::Clock(None)));
    assert_eq!(rig.state(), Opening);
}

#[test]
fn stopping_ends_everything_from_every_state() {
    let paused = || {
        let mut rig = Rig::playing();
        rig.command(Command::Pause);
        rig
    };
    let buffering = || {
        let mut rig = Rig::playing();
        rig.level(Lane::Audio, Level::Starved);
        rig
    };
    for (rig, before) in [
        (Rig::open(&[VIDEO, AUDIO]), Opening),
        (
            Rig::open(&[]),
            PlayerState::Error(PlaybackError::NothingToPlay),
        ),
        (Rig::playing(), Playing),
        (paused(), Paused),
        (buffering(), Buffering),
    ] {
        let mut rig = rig;
        assert_eq!(rig.state(), before);
        let out = rig.command(Command::Stop);
        assert!(
            out.contains(&Action::Halt) && out.contains(&state(Idle)),
            "{out:?}"
        );
        assert_eq!(out.contains(&Action::Run(false)), before == Playing);
        // The threads may still report.
        rig.fill();
        assert_eq!(rig.answer(Ok(())), []);
        assert_eq!(rig.later(10_000), []);
        assert_eq!(rig.core.deadline(), None);
        assert_eq!(rig.state(), Idle);
        rig.command(Command::Open {
            playable: film(&[AUDIO]),
            at: ms(0),
            paused: false,
        });
        assert_eq!(rig.state(), Opening);
        assert!(matches!(rig.core.output, Output::Opening { .. }));
    }
}

#[test]
fn nothing_but_opening_and_settings_counts_while_idle() {
    let mut rig = Rig::new();
    for command in [
        Command::Play,
        Command::Pause,
        Command::Stop,
        Command::Seek(ms(1)),
        Command::Scrub(ms(1)),
        Command::SelectTrack {
            kind: TrackKind::Audio,
            id: None,
        },
    ] {
        assert_eq!(rig.command(command), []);
    }
    assert_eq!(rig.core.deadline(), None);
}

#[test]
fn settings_reach_the_threads_and_outlive_the_film() {
    let mut rig = Rig::new();
    let speed = Speed::new(1_500).unwrap();
    assert_eq!(
        rig.command(Command::SetSpeed(speed)),
        [Action::Speed(speed)]
    );
    assert_eq!(rig.command(Command::SetVolume(50)), [Action::Gain(0.5)]);
    assert_eq!(rig.command(Command::SetBoost(200)), [Action::Gain(1.5)]);
    assert_eq!(
        rig.command(Command::SetAudioDelay(ms(-40))),
        [Action::Delay(ms(-40))]
    );
    for _ in 0..2 {
        let out = rig.command(Command::Open {
            playable: film(&[AUDIO]),
            at: ms(0),
            paused: false,
        });
        assert!(out.contains(&Action::Speed(speed)));
        // A device that has just opened knows nothing yet.
        let out = rig.answer(Ok(()));
        assert_eq!(
            out,
            [
                Action::Gain(1.5),
                Action::Delay(ms(-40)),
                Action::Clock(None)
            ]
        );
        rig.command(Command::Stop);
    }
}

#[test]
fn the_system_clock_counts_without_sound() {
    let mut rig = Rig::open(&[VIDEO]);
    rig.level(Lane::Video, Level::Arrived);
    let out = rig.level(Lane::Video, Level::Ready);
    let mut clock = clock(1, 10_000);
    clock.run(rig.at, true);
    assert_eq!(
        out,
        [
            Action::Run(true),
            Action::Clock(Some(clock)),
            state(Playing)
        ]
    );
    rig.at += SECOND;
    let double = Speed::new(2_000).unwrap();
    let out = rig.command(Command::SetSpeed(double));
    clock.set_speed(rig.at, double);
    let position = |millis| position(millis);
    assert_eq!(
        out,
        [
            Action::Speed(double),
            Action::Clock(Some(clock)),
            position(11_000)
        ]
    );
    rig.at += SECOND;
    let out = rig.command(Command::Pause);
    clock.run(rig.at, false);
    assert_eq!(
        out,
        [
            Action::Run(false),
            Action::Clock(Some(clock)),
            position(13_000),
            state(Paused)
        ]
    );
}

#[test]
fn the_sound_is_the_clock_once_the_device_has_answered() {
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    assert_eq!(rig.core.clock, Some(clock(1, 10_000)));
    rig.answer(Ok(()));
    assert_eq!(rig.core.clock, None);
    // With the sound in use, a change of speed is the sound thread's alone.
    let out = rig.command(Command::SetSpeed(Speed::NORMAL));
    assert_eq!(out, [Action::Speed(Speed::NORMAL)]);

    // A device that answers while the film has no sound is only there.
    let mut rig = Rig::open(&[AUDIO]);
    rig.command(Command::Open {
        playable: film(&[VIDEO]),
        at: ms(0),
        paused: false,
    });
    rig.answer(Ok(()));
    assert_eq!(rig.core.clock, Some(clock(2, 0)));
}

#[test]
fn the_position_is_told_four_times_a_second() {
    let mut rig = Rig::playing();
    assert_eq!(rig.core.deadline(), Some(rig.at + 250 * MS));
    rig.hear(10_249);
    assert_eq!(rig.later(249), []);
    rig.hear(10_250);
    assert_eq!(rig.later(1), [position(10_250)]);
    assert_eq!(rig.core.deadline(), Some(rig.at + 250 * MS));
    rig.hear(10_500);
    assert_eq!(rig.later(250), [position(10_500)]);
    rig.command(Command::Pause);
    rig.later(1_000);
    let out = rig.command(Command::Play);
    assert_eq!(out, [Action::Run(true), state(Playing)]);
    assert_eq!(rig.core.deadline(), Some(rig.at + 250 * MS));
}

#[test]
fn the_position_stays_inside_the_film_and_the_epoch() {
    let mut rig = Rig::playing();
    for (heard, told) in [(100_001, 100_000), (-1, 0)] {
        rig.hear(heard);
        assert_eq!(rig.later(250), [position(told)]);
    }
    // The clock has not reached the new epoch.
    let media = ms(50_000);
    rig.heard = Some(Position { epoch: 0, media });
    assert_eq!(rig.later(250), [position(10_000)]);
    rig.heard = None;
    assert_eq!(rig.later(250), [position(10_000)]);
}

#[test]
fn a_paused_device_is_suspended_after_five_seconds() {
    let mut rig = Rig::playing();
    rig.later(9_000);
    rig.command(Command::Pause);
    assert_eq!(rig.core.deadline(), Some(rig.at + 5 * SECOND));
    assert_eq!(rig.later(4_999), []);
    assert_eq!(rig.later(1), [Action::Suspend]);
    assert_eq!(rig.core.deadline(), None);
    assert_eq!(rig.later(60_000), []);
    let out = rig.command(Command::Play);
    assert_eq!(out, [Action::Resume, state(Buffering)]);
    assert_eq!(rig.command(Command::Play), []);
    let out = rig.answer(Ok(()));
    assert_eq!(out.last(), Some(&state(Playing)));

    // The five seconds count anew for each pause.
    rig.command(Command::Pause);
    assert_eq!(rig.later(4_999), []);
    rig.command(Command::Play);
    rig.command(Command::Pause);
    assert_eq!(rig.later(4_999), []);
    assert_eq!(rig.later(1), [Action::Suspend]);
}

#[test]
fn a_device_stays_awake_while_playback_waits_for_data() {
    let mut rig = Rig::playing();
    rig.level(Lane::Video, Level::Starved);
    assert_eq!(rig.core.deadline(), None);
    assert_eq!(rig.later(60_000), []);
    rig.level(Lane::Video, Level::Ready);
    assert_eq!(rig.state(), Playing);
}

#[test]
fn playing_a_film_without_sound_wakes_no_device() {
    let mut rig = Rig::open(&[VIDEO]);
    rig.level(Lane::Video, Level::Arrived);
    rig.command(Command::Pause);
    assert_eq!(rig.later(60_000), []);
    assert_eq!(rig.command(Command::Play), [state(Buffering)]);
    assert_eq!(rig.core.output, Output::Closed);
}

#[test]
fn a_broken_lane_leaves_the_other() {
    let broken = Level::Broken(PlaybackError::UnsupportedCodec);
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.answer(Ok(()));
    rig.level(Lane::Video, broken);
    assert_eq!(rig.state(), Opening);
    rig.level(Lane::Audio, Level::Ready);
    assert_eq!(rig.state(), Playing);
    // It stays off.
    rig.level(Lane::Video, Level::Starved);
    assert_eq!(rig.state(), Playing);
}

/// The place and the exactness of each `Go`.
fn goes(out: &[Action]) -> Vec<(MediaTime, bool)> {
    let go = |action: &Action| match action {
        Action::Go(go) => Some((go.to, go.exact)),
        _ => None,
    };
    out.iter().filter_map(go).collect()
}

fn opens(action: &Action) -> bool {
    matches!(action, Action::OpenOutput(_))
}

fn failed(error: PlaybackError) -> PlayerState {
    PlayerState::Error(error)
}

fn sound(available: bool) -> Action {
    Action::Tell(PlayerEvent::SoundOutput { available })
}

const DAMAGED: PlaybackError = PlaybackError::InvalidData;
const NO_DEVICE: Result<(), OutputError> = Err(OutputError::NoDevice);

impl Rig {
    /// The demux thread has read everything.
    fn read(&mut self, until: i64, then: Then) -> Vec<Action> {
        let (epoch, until) = (self.core.epoch, ms(until));
        self.send(Input::Read { epoch, until, then })
    }

    /// Everything is read and decoded.
    fn end(&mut self, until: i64, then: Then) {
        self.read(until, then);
        self.level(Lane::Video, Level::Ended);
        self.level(Lane::Audio, Level::Ended);
    }

    fn taken(&mut self) {
        let epoch = self.core.epoch;
        assert_eq!(self.send(Input::Taken { epoch }), []);
    }

    /// A film with a picture only, playing at 10 s.
    fn silent() -> Self {
        let mut rig = Self::open(&[VIDEO]);
        rig.level(Lane::Video, Level::Arrived);
        rig.level(Lane::Video, Level::Ready);
        assert_eq!(rig.state(), Playing);
        rig
    }
}

#[test]
fn a_seek_begins_a_new_epoch_at_once() {
    let mut rig = Rig::playing();
    rig.hear(12_000);
    let out = rig.command(Command::Seek(ms(50_000)));
    assert_eq!(
        out,
        [
            Action::Run(false),
            Action::Go(Go {
                epoch: 2,
                to: ms(50_000),
                exact: true,
                video: Some(TrackId(0)),
                audio: Some(TrackId(1)),
            }),
            Action::Clock(None),
            position(50_000),
            state(Seeking),
        ]
    );
    rig.taken();
    rig.level(Lane::Video, Level::Arrived);
    assert_eq!(rig.state(), Buffering);
    rig.fill();
    assert_eq!(rig.state(), Playing);
    // Before the sound of the new epoch is heard, the position is where it began.
    assert_eq!(rig.later(250), [position(50_000)]);
}

#[test]
fn seeks_stay_inside_the_film() {
    let mut rig = Rig::playing();
    for (to, at) in [(100_001, 100_000), (-1, 0)] {
        let out = rig.command(Command::Seek(ms(to)));
        assert_eq!(goes(&out), [(ms(at), true)]);
        assert!(out.contains(&position(at)));
    }
}

#[test]
fn a_seek_while_paused_wakes_the_device_and_stays_paused() {
    let mut rig = Rig::playing();
    rig.command(Command::Pause);
    assert_eq!(rig.later(5_000), [Action::Suspend]);
    let out = rig.command(Command::Seek(ms(50_000)));
    assert_eq!(out[0], Action::Resume);
    assert_eq!(goes(&out), [(ms(50_000), true)]);
    rig.answer(Ok(()));
    rig.taken();
    rig.fill();
    assert_eq!(rig.state(), Paused);
    assert_eq!(rig.later(4_999), []);
    assert_eq!(rig.later(1), [Action::Suspend]);
}

#[test]
fn scrubbing_shows_pictures_and_keeps_the_newest_place() {
    let mut rig = Rig::playing();
    let out = rig.command(Command::Scrub(ms(20_000)));
    assert_eq!(
        out,
        [
            Action::Run(false),
            Action::Go(Go {
                epoch: 2,
                to: ms(20_000),
                exact: false,
                video: Some(TrackId(0)),
                audio: None,
            }),
            Action::Clock(Some(clock(2, 20_000))),
            position(20_000),
            state(Seeking),
        ]
    );
    for to in 21..=120 {
        assert_eq!(rig.command(Command::Scrub(ms(to * 1_000))), []);
    }
    let out = rig.level(Lane::Video, Level::Arrived);
    assert_eq!(out[0], Action::Tell(PlayerEvent::Picture));
    assert_eq!(goes(&out), [(ms(100_000), false)]);
    // Nothing waits any more.
    assert_eq!(
        rig.level(Lane::Video, Level::Arrived),
        [Action::Tell(PlayerEvent::Picture)]
    );
    assert_eq!(rig.level(Lane::Video, Level::Ready), []);
    assert_eq!(rig.state(), Seeking);
    assert_eq!(
        goes(&rig.command(Command::Scrub(ms(30_000)))),
        [(ms(30_000), false)]
    );
}

#[test]
fn a_seek_ends_the_scrub_and_forgets_the_waiting_place() {
    let mut rig = Rig::playing();
    rig.command(Command::Scrub(ms(20_000)));
    rig.command(Command::Scrub(ms(30_000)));
    let out = rig.command(Command::Seek(ms(40_000)));
    assert_eq!(goes(&out), [(ms(40_000), true)]);
    assert_eq!(
        rig.level(Lane::Video, Level::Arrived),
        [Action::Tell(PlayerEvent::Picture), state(Buffering)]
    );
    rig.fill();
    assert_eq!(rig.state(), Playing);
}

#[test]
fn scrubbing_without_a_picture_moves_the_position() {
    let mut rig = Rig::open(&[AUDIO]);
    rig.answer(Ok(()));
    rig.level(Lane::Audio, Level::Ready);
    rig.hear(10_000);
    let out = rig.command(Command::Scrub(ms(20_000)));
    assert_eq!(
        out,
        [
            Action::Run(false),
            Action::Clock(None),
            position(20_000),
            state(Seeking)
        ]
    );
    let out = rig.command(Command::Seek(ms(30_000)));
    assert_eq!(goes(&out), [(ms(30_000), true)]);

    // Nothing has arrived yet, and nothing is fetched for the new place either.
    let mut rig = Rig::open(&[AUDIO]);
    rig.command(Command::Scrub(ms(20_000)));
    rig.answer(Ok(()));
    assert_eq!(rig.level(Lane::Audio, Level::Ready), [state(Seeking)]);

    // While dragging, the sound clock still stands at the old place.
    let mut rig = Rig::open(&[AUDIO]);
    rig.answer(Ok(()));
    rig.level(Lane::Audio, Level::Ready);
    rig.hear(10_000);
    rig.command(Command::Scrub(ms(20_000)));
    rig.send(Input::Crashed);
    // An error ends the drag.
    assert_eq!(goes(&rig.command(Command::Play)), [(ms(20_000), true)]);
}

#[test]
fn scrubbing_leaves_the_end() {
    for tracks in [&[VIDEO][..], &[AUDIO]] {
        let mut rig = Rig::open(tracks);
        rig.answer(NO_DEVICE);
        rig.fill();
        rig.end(10_000, Then::Finish);
        rig.later(10);
        assert_eq!(rig.state(), Ended);
        rig.command(Command::Scrub(ms(20_000)));
        assert_eq!(rig.state(), Seeking);
    }
}

#[test]
fn another_track_goes_on_at_the_same_position() {
    let mut rig = Rig::open(&[VIDEO, AUDIO, AUDIO, (TrackKind::Subtitle, false)]);
    rig.answer(Ok(()));
    rig.fill();
    rig.hear(12_000);
    let select = |kind, id: Option<u32>| Command::SelectTrack {
        kind,
        id: id.map(TrackId),
    };
    for nothing in [
        select(TrackKind::Audio, Some(1)),
        // Not a sound track, and no track at all.
        select(TrackKind::Audio, Some(0)),
        select(TrackKind::Audio, Some(9)),
        select(TrackKind::Subtitle, None),
    ] {
        assert_eq!(rig.command(nothing), []);
    }
    let out = rig.command(select(TrackKind::Audio, Some(2)));
    let (video, audio) = (Some(TrackId(0)), Some(TrackId(2)));
    assert_eq!(
        out[0],
        Action::Tell(PlayerEvent::Tracks {
            video,
            audio,
            subtitle: None
        })
    );
    assert_eq!(goes(&out), [(ms(12_000), true)]);

    // Without sound the system clock takes over, at the same place.
    rig.fill();
    rig.hear(13_000);
    let out = rig.command(select(TrackKind::Audio, None));
    assert!(
        out.contains(&Action::Clock(Some(clock(3, 13_000)))),
        "{out:?}"
    );
    let out = rig.command(select(TrackKind::Video, None));
    assert_eq!(
        out.last(),
        Some(&state(failed(PlaybackError::NothingToPlay)))
    );
    let out = rig.command(select(TrackKind::Audio, Some(1)));
    assert!(matches!(out[1], Action::Replace(_)), "{out:?}");
    assert_eq!(goes(&out), [(ms(13_000), true)]);
    assert_eq!(rig.state(), Seeking);
}

#[test]
fn a_track_chosen_while_dragging_waits_for_the_seek() {
    let mut rig = Rig::open(&[VIDEO, AUDIO, AUDIO]);
    rig.command(Command::Scrub(ms(20_000)));
    let id = Some(TrackId(2));
    let kind = TrackKind::Audio;
    let out = rig.command(Command::SelectTrack { kind, id });
    let (video, audio) = (Some(TrackId(0)), id);
    assert_eq!(
        out,
        [Action::Tell(PlayerEvent::Tracks {
            video,
            audio,
            subtitle: None
        })]
    );
    let out = rig.command(Command::Seek(ms(20_000)));
    let is_new = |action: &Action| matches!(action, Action::Go(go) if go.audio == id);
    assert!(out.iter().any(is_new), "{out:?}");
}

#[test]
fn a_new_thread_may_take_its_time() {
    // Opening a file on a disk that sleeps takes seconds, and another thread would wait just as long.
    let mut rig = Rig::open(&[VIDEO]);
    rig.command(Command::Seek(ms(20_000)));
    assert_eq!(rig.core.deadline(), None);
    rig.command(Command::Open {
        playable: film(&[VIDEO]),
        at: ms(0),
        paused: false,
    });
    // The first film's thread answers late.
    rig.send(Input::Taken { epoch: 2 });
    rig.command(Command::Seek(ms(30_000)));
    assert_eq!(rig.core.deadline(), None);
    rig.send(Input::Taken { epoch: 3 });
    rig.command(Command::Seek(ms(40_000)));
    assert_eq!(rig.core.deadline(), Some(rig.at + 100 * MS));
}

#[test]
fn a_thread_that_does_not_answer_is_replaced() {
    let mut rig = Rig::silent();
    rig.taken();
    rig.command(Command::Seek(ms(20_000)));
    assert_eq!(rig.core.deadline(), Some(rig.at + 100 * MS));
    assert_eq!(rig.later(60), []);
    // Another seek does not give it more time.
    rig.command(Command::Seek(ms(30_000)));
    assert_eq!(rig.later(39), []);
    let out = rig.later(1);
    assert!(matches!(out[0], Action::Replace(_)), "{out:?}");
    assert_eq!(goes(&out), [(ms(30_000), true)]);
    assert_eq!(rig.core.epoch, 4);
    assert_eq!(rig.core.deadline(), None);
    rig.taken();

    // One that answers is kept.
    rig.command(Command::Seek(ms(40_000)));
    rig.taken();
    assert_eq!(rig.core.deadline(), None);
}

#[test]
fn a_thread_that_drags_is_replaced_at_the_same_place() {
    let mut rig = Rig::silent();
    rig.taken();
    rig.command(Command::Scrub(ms(20_000)));
    rig.command(Command::Scrub(ms(30_000)));
    let out = rig.later(100);
    assert!(matches!(out[0], Action::Replace(_)), "{out:?}");
    assert_eq!(goes(&out), [(ms(20_000), false)]);
    let out = rig.level(Lane::Video, Level::Arrived);
    assert_eq!(goes(&out), [(ms(30_000), false)]);
}

#[test]
fn a_busy_thread_gets_the_time_again() {
    let mut rig = Rig::silent();
    rig.taken();
    rig.command(Command::Seek(ms(20_000)));
    rig.later(60);
    let epoch = rig.core.epoch;
    rig.command(Command::Seek(ms(30_000)));
    // It had taken the first one when the second came.
    rig.send(Input::Taken { epoch });
    assert_eq!(rig.later(99), []);
    rig.taken();
    assert_eq!(rig.later(60_000), []);
    // An answer out of turn starts no waiting.
    rig.send(Input::Taken { epoch });
    assert_eq!(rig.core.taken_by, None);
}

#[test]
fn the_film_ends_when_everything_is_heard() {
    let mut rig = Rig::playing();
    rig.end(99_000, Then::Finish);
    assert_eq!(rig.state(), Playing);
    rig.hear(98_000);
    assert_eq!(rig.later(250), [position(98_000)]);
    rig.hear(99_000);
    rig.finished = true;
    let out = rig.later(250);
    assert_eq!(out, [Action::Run(false), position(99_000), state(Ended)]);
    assert_eq!(rig.command(Command::Pause), []);
    // It starts again at the beginning.
    let out = rig.command(Command::Play);
    assert_eq!(goes(&out), [(ms(0), true)]);
    assert_eq!(rig.state(), Seeking);
    rig.fill();
    assert_eq!(rig.state(), Playing);
}

#[test]
fn the_film_does_not_end_early() {
    let mut rig = Rig::playing();
    rig.finished = true;
    rig.read(99_000, Then::Finish);
    rig.level(Lane::Audio, Level::Ended);
    // Pictures are missing.
    assert_eq!(rig.state(), Playing);
    rig.command(Command::Pause);
    rig.level(Lane::Video, Level::Ended);
    assert_eq!(rig.state(), Paused);
    rig.finished = false;
    rig.command(Command::Play);
    rig.later(10);
    assert_eq!(rig.state(), Playing);
    // That was the sound before the last seek.
    let heard = rig.heard.take();
    rig.finished = true;
    rig.later(10);
    assert_eq!(rig.state(), Playing);
    rig.heard = heard;
    rig.later(10);
    assert_eq!(rig.state(), Ended);

    // What an older epoch read says nothing.
    let mut rig = Rig::playing();
    let epoch = rig.core.epoch - 1;
    let (until, then) = (ms(0), Then::Fail(DAMAGED));
    assert_eq!(rig.send(Input::Read { epoch, until, then }), []);
    assert_eq!(rig.core.film.unwrap().read, None);
}

#[test]
fn without_sound_the_film_ends_at_the_end_of_the_data() {
    let mut rig = Rig::silent();
    rig.command(Command::SetSpeed(Speed::new(2_000).unwrap()));
    rig.end(10_400, Then::Finish);
    // 400 ms of film take 200 ms, less than the next report.
    assert_eq!(rig.core.deadline(), Some(rig.at + 200 * MS));
    assert_eq!(rig.later(199), []);
    assert_eq!(rig.core.deadline(), Some(rig.at + 10 * MS));
    rig.later(1);
    assert_eq!(rig.state(), Ended);
    assert_eq!(rig.later(4_999), []);
    assert_eq!(rig.core.deadline(), None);
}

#[test]
fn an_ended_film_lets_the_device_rest() {
    let mut rig = Rig::playing();
    rig.end(10_000, Then::Finish);
    rig.finished = true;
    rig.later(10);
    assert_eq!(rig.state(), Ended);
    assert_eq!(rig.later(5_000), [Action::Suspend]);
    let out = rig.command(Command::Play);
    assert_eq!(out[0], Action::Resume);
}

#[test]
fn a_part_that_ends_early_goes_on_with_the_next() {
    let mut rig = Rig::silent();
    rig.end(10_100, Then::Continue(ms(50_000)));
    assert_eq!(rig.state(), Playing);
    let out = rig.later(100);
    assert_eq!(goes(&out), [(ms(50_000), true)]);
    assert_eq!(rig.state(), Seeking);
}

#[test]
fn a_source_that_fails_is_an_error_once_the_rest_has_played() {
    let mut rig = Rig::silent();
    rig.end(10_500, Then::Fail(DAMAGED));
    assert_eq!(rig.state(), Playing);
    rig.later(500);
    assert_eq!(rig.state(), failed(DAMAGED));
    // Trying again goes on there, with fresh threads.
    let out = rig.command(Command::Play);
    assert!(matches!(out[0], Action::Replace(_)), "{out:?}");
    assert_eq!(goes(&out), [(ms(10_500), true)]);
    assert_eq!(rig.state(), Seeking);

    // Nothing had arrived yet.
    let out = rig.read(10_500, Then::Fail(DAMAGED));
    assert_eq!(out, [state(failed(DAMAGED))]);
    let out = rig.command(Command::Seek(ms(60_000)));
    assert!(matches!(out[0], Action::Replace(_)), "{out:?}");
    assert_eq!(goes(&out), [(ms(60_000), true)]);
}

#[test]
fn an_error_stays_until_the_viewer_tries_again() {
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.read(10_000, Then::Fail(DAMAGED));
    let error = failed(DAMAGED);
    assert_eq!(rig.state(), error);
    assert_eq!(rig.command(Command::Scrub(ms(5))), []);
    rig.fill();
    rig.command(Command::Pause);
    // The device never answers.
    let out = rig.later(2_000);
    assert_eq!(out, [sound(false)]);
    rig.answer(Ok(()));
    assert_eq!(rig.state(), error);
    assert_eq!(rig.core.epoch, 1);
    rig.later(5_000);
    assert_eq!(rig.core.deadline(), None);
}

#[test]
fn a_track_that_cannot_play_is_told_once() {
    let mut rig = Rig::playing();
    rig.hear(12_000);
    let broken = Level::Broken(DAMAGED);
    let told = |id| {
        let id = TrackId(id);
        Action::Tell(PlayerEvent::TrackFailed { id, error: DAMAGED })
    };
    let out = rig.level(Lane::Audio, broken);
    // The picture goes on by the system clock.
    let mut system = clock(1, 12_000);
    system.run(rig.at, true);
    assert_eq!(out, [told(1), Action::Clock(Some(system))]);
    rig.command(Command::Seek(ms(20_000)));
    assert_eq!(
        rig.level(Lane::Audio, broken),
        [Action::Clock(Some(clock(2, 20_000)))]
    );
    // It works at another place, and then fails again.
    rig.command(Command::Seek(ms(30_000)));
    rig.level(Lane::Audio, Level::Ready);
    assert_eq!(rig.level(Lane::Audio, broken)[0], told(1));
    // The last lane is an error.
    let out = rig.level(Lane::Video, broken);
    assert_eq!(out, [told(0), state(failed(DAMAGED))]);
}

#[test]
fn choosing_a_broken_track_tells_its_failure_again() {
    let mut rig = Rig::open(&[VIDEO, AUDIO, AUDIO]);
    let choose = |id| Command::SelectTrack {
        kind: TrackKind::Audio,
        id: Some(TrackId(id)),
    };
    for _ in 0..2 {
        rig.command(choose(2));
        let out = rig.level(Lane::Audio, Level::Broken(DAMAGED));
        let (id, error) = (TrackId(2), DAMAGED);
        assert_eq!(out, [Action::Tell(PlayerEvent::TrackFailed { id, error })]);
        rig.command(choose(1));
    }
    // That of another track is not.
    rig.level(Lane::Video, Level::Broken(DAMAGED));
    rig.command(choose(2));
    assert_eq!(rig.level(Lane::Video, Level::Broken(DAMAGED)), []);
}

#[test]
fn a_forced_track_in_the_sound_language_is_selected() {
    let subtitles = [
        (Some("fr"), true, false),
        (Some("en"), false, true),
        (Some("en"), true, false),
        (Some("en"), true, false),
    ];
    assert_eq!(chosen(&[(Some("en"), false)], &subtitles), Some(4));
    // The sound that plays counts, not the first one.
    let sounds = [(Some("en"), false), (Some("fr"), true)];
    assert_eq!(chosen(&sounds, &subtitles), Some(3));
    // The case of a tag does not count.
    let subtitle = [(Some("zh-hant"), true, false)];
    assert_eq!(chosen(&[(Some("zh-Hant"), false)], &subtitle), Some(2));
}

#[test]
fn else_the_default_subtitle_is_selected() {
    let english = [(Some("en"), false)];
    let subtitles = [
        (Some("fr"), true, false),
        (Some("de"), false, true),
        (Some("es"), false, true),
    ];
    assert_eq!(chosen(&english, &subtitles), Some(3));
    // Two unknown languages are not equal.
    let subtitles = [(None, true, false), (None, false, true)];
    assert_eq!(chosen(&[(None, false)], &subtitles), Some(3));
    assert_eq!(chosen(&english, &subtitles), Some(3));
    // Without sound.
    let subtitles = [(Some("en"), true, false), (Some("en"), false, true)];
    assert_eq!(chosen(&[], &subtitles), Some(2));
}

#[test]
fn else_no_subtitle_is_selected() {
    let english = [(Some("en"), false)];
    let subtitles = [(Some("fr"), true, false), (Some("en"), false, false)];
    assert_eq!(chosen(&english, &subtitles), None);
    assert_eq!(chosen(&[(None, false)], &[(None, true, false)]), None);
    assert_eq!(chosen(&english, &[]), None);
}

#[test]
fn choosing_subtitles_does_not_seek() {
    let two = [(None, false, false), (None, false, false)];
    let mut rig = Rig::new();
    rig.command(open(subtitled(&[(None, false)], &two)));
    rig.answer(Ok(()));
    rig.fill();
    assert_eq!(rig.state(), Playing);
    let select = |id: Option<u32>| Command::SelectTrack {
        kind: TrackKind::Subtitle,
        id: id.map(TrackId),
    };
    let told = |subtitle: Option<u32>| {
        let subtitle = subtitle.map(TrackId);
        [
            Action::Tell(PlayerEvent::Tracks {
                video: Some(TrackId(0)),
                audio: Some(TrackId(1)),
                subtitle,
            }),
            Action::Subtitle(subtitle),
        ]
    };
    assert_eq!(rig.command(select(Some(3))), told(Some(3)));
    // The same again, a sound track and no track at all.
    for nothing in [Some(3), Some(1), Some(9)] {
        assert_eq!(rig.command(select(nothing)), []);
    }
    assert_eq!(rig.command(select(None)), told(None));
    assert_eq!(rig.state(), Playing);
}

#[test]
fn choosing_subtitles_is_the_same_while_dragging_and_after_an_error() {
    let two = [(None, false, false), (None, false, false)];
    let mut rig = Rig::new();
    rig.command(open(subtitled(&[(None, false)], &two)));
    rig.answer(Ok(()));
    rig.fill();
    let kind = TrackKind::Subtitle;
    let choose = |rig: &mut Rig, subtitle: u32| {
        let subtitle = Some(TrackId(subtitle));
        let out = rig.command(Command::SelectTrack { kind, id: subtitle });
        let tracks = PlayerEvent::Tracks {
            video: Some(TrackId(0)),
            audio: Some(TrackId(1)),
            subtitle,
        };
        assert_eq!(out, [Action::Tell(tracks), Action::Subtitle(subtitle)]);
    };
    rig.command(Command::Scrub(ms(20_000)));
    choose(&mut rig, 2);
    rig.send(Input::Crashed);
    assert_eq!(rig.state(), failed(PlaybackError::Failed));
    choose(&mut rig, 3);
}

#[test]
fn a_failure_of_a_track_that_is_not_shown_is_ignored() {
    let two = [(None, false, true), (None, false, false)];
    let mut rig = Rig::new();
    rig.command(open(subtitled(&[], &two)));
    let (id, error) = (TrackId(1), DAMAGED);
    let kind = TrackKind::Subtitle;
    // The report of the track before can come after another was chosen, or none.
    for shown in [Some(TrackId(2)), None] {
        rig.command(Command::SelectTrack { kind, id: shown });
        assert_eq!(rig.send(Input::SubtitleFailed { id, error }), []);
    }
    rig.command(Command::SelectTrack { kind, id: Some(id) });
    assert_eq!(
        rig.send(Input::SubtitleFailed { id, error }),
        [Action::Tell(PlayerEvent::TrackFailed { id, error })]
    );
}

#[test]
fn subtitle_settings_reach_each_new_film() {
    let delay = ms(-500);
    let style = TextStyle {
        colour: SubtitleColour::Yellow,
        ..TextStyle::default()
    };
    let mut rig = Rig::new();
    assert_eq!(
        rig.command(Command::SetSubtitleDelay(delay)),
        [Action::SubtitleDelay(delay)]
    );
    assert_eq!(
        rig.command(Command::SetSubtitleStyle(style)),
        [Action::SubtitleStyle(style)]
    );
    for _ in 0..2 {
        let playable = subtitled(&[], &[(None, false, true)]);
        let out = rig.command(open(playable.clone()));
        assert_eq!(
            out[1..5],
            [
                Action::Replace(Arc::new(playable)),
                Action::SubtitleDelay(delay),
                Action::SubtitleStyle(style),
                Action::Subtitle(Some(TrackId(1))),
            ]
        );
        rig.command(Command::Stop);
    }
    // To an open film too, and nothing else happens.
    rig.command(open(film(&[VIDEO])));
    let delay = ms(40);
    assert_eq!(
        rig.command(Command::SetSubtitleDelay(delay)),
        [Action::SubtitleDelay(delay)]
    );
    let style = TextStyle::default();
    assert_eq!(
        rig.command(Command::SetSubtitleStyle(style)),
        [Action::SubtitleStyle(style)]
    );
}

#[test]
fn a_hung_demux_thread_is_replaced_with_the_subtitle_settings() {
    let delay = ms(250);
    let style = TextStyle {
        colour: SubtitleColour::Yellow,
        ..TextStyle::default()
    };
    let mut rig = Rig::new();
    let playable = subtitled(&[], &[(None, false, true), (None, false, false)]);
    rig.command(open(playable.clone()));
    rig.command(Command::SetSubtitleDelay(delay));
    rig.command(Command::SetSubtitleStyle(style));
    let id = Some(TrackId(2));
    let kind = TrackKind::Subtitle;
    rig.command(Command::SelectTrack { kind, id });
    rig.send(Input::Taken { epoch: 1 });
    rig.command(Command::Seek(ms(20_000)));
    let out = rig.later(100);
    assert_eq!(
        out[..4],
        [
            Action::Replace(Arc::new(playable)),
            Action::SubtitleDelay(delay),
            Action::SubtitleStyle(style),
            Action::Subtitle(id),
        ]
    );
}

#[test]
fn a_failed_subtitle_track_is_told_once() {
    let two = [(None, false, true), (None, false, false)];
    let mut rig = Rig::new();
    rig.command(open(subtitled(&[], &two)));
    let fail = |rig: &mut Rig| {
        let (id, error) = (TrackId(1), DAMAGED);
        rig.send(Input::SubtitleFailed { id, error })
    };
    let select = |id| Command::SelectTrack {
        kind: TrackKind::Subtitle,
        id: Some(TrackId(id)),
    };
    let (id, error) = (TrackId(1), DAMAGED);
    let told = Action::Tell(PlayerEvent::TrackFailed { id, error });
    assert_eq!(fail(&mut rig), std::slice::from_ref(&told));
    assert_eq!(fail(&mut rig), []);
    // It stays selected, also after a seek.
    assert_eq!(rig.command(select(1)), []);
    rig.command(Command::Seek(ms(20_000)));
    assert_eq!(fail(&mut rig), []);
    // Chosen again, its failure is news again.
    rig.command(select(2));
    rig.command(select(1));
    assert_eq!(fail(&mut rig), [told]);
    rig.command(Command::Stop);
    assert_eq!(fail(&mut rig), []);
}

#[test]
fn a_broken_picture_while_dragging_is_no_error() {
    let mut rig = Rig::playing();
    rig.command(Command::Scrub(ms(20_000)));
    rig.command(Command::Scrub(ms(30_000)));
    let out = rig.level(Lane::Video, Level::Broken(DAMAGED));
    // Nothing will come, so the next place has its turn.
    assert_eq!(goes(&out), [(ms(30_000), false)]);
    assert_eq!(rig.state(), Seeking);
    rig.command(Command::Seek(ms(30_000)));
    rig.level(Lane::Video, Level::Broken(DAMAGED));
    rig.level(Lane::Audio, Level::Ready);
    assert_eq!(rig.state(), Playing);
}

#[test]
fn without_a_device_the_film_goes_on_silently() {
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.level(Lane::Video, Level::Arrived);
    rig.level(Lane::Video, Level::Ready);
    assert_eq!(rig.state(), Buffering);
    let out = rig.answer(NO_DEVICE);
    assert_eq!(out[0], sound(false));
    assert_eq!(rig.state(), Playing);
    // The sound thread drops its packets; its reports do not matter.
    rig.level(Lane::Audio, Level::Starved);
    assert_eq!(rig.state(), Playing);

    // Each seek, play and track change tries again, and the picture does not wait for it.
    for command in [Command::Seek(ms(20_000)), Command::Play] {
        let out = rig.command(command);
        assert!(out.iter().any(opens));
        assert_eq!(rig.command(Command::Play), []);
        assert_eq!(rig.answer(NO_DEVICE), []);
    }
    let out = rig.command(Command::Seek(ms(30_000)));
    let silent = |action: &Action| matches!(action, Action::Go(go) if go.audio.is_none());
    assert!(out.iter().any(silent), "{out:?}");
    rig.level(Lane::Video, Level::Arrived);
    rig.level(Lane::Video, Level::Ready);
    assert_eq!(rig.state(), Playing);

    // The device is back: the sound joins at the same position.
    rig.at += SECOND;
    let out = rig.answer(Ok(()));
    assert!(out.contains(&sound(true)));
    assert_eq!(goes(&out), [(ms(31_000), true)]);
    assert!(out.contains(&Action::Clock(None)));
}

#[test]
fn sound_alone_goes_on_without_a_device() {
    let mut rig = Rig::open(&[AUDIO]);
    rig.answer(NO_DEVICE);
    assert_eq!(rig.state(), Playing);
    let out = rig.command(Command::Seek(ms(99_000)));
    let heard = |action: &Action| matches!(action, Action::Go(go) if go.audio.is_some());
    assert!(out.iter().any(heard), "{out:?}");
    rig.taken();
    rig.read(100_000, Then::Finish);
    rig.later(999);
    assert_eq!(rig.state(), Playing);
    rig.later(1);
    assert_eq!(rig.state(), Ended);

    // The next part starts without waiting for anything.
    rig.command(Command::Seek(ms(10_000)));
    rig.taken();
    rig.read(10_500, Then::Continue(ms(50_000)));
    assert_eq!(goes(&rig.later(500)), [(ms(50_000), true)]);
    assert_eq!(rig.state(), Playing);
}

#[test]
fn a_device_that_does_not_answer_is_left_out() {
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.taken();
    assert_eq!(rig.core.deadline(), Some(rig.at + 2 * SECOND));
    rig.level(Lane::Video, Level::Arrived);
    assert_eq!(rig.later(1_999), []);
    let out = rig.later(1);
    assert_eq!(out[0], sound(false));
    // The sound thread hangs, so nothing may wait for it.
    let silent = |action: &Action| matches!(action, Action::Go(go) if go.audio.is_none());
    assert!(out.iter().any(silent), "{out:?}");
    // It has been asked already.
    assert!(!rig.command(Command::Seek(ms(5))).iter().any(opens));
    // A late answer brings the sound back.
    let out = rig.answer(Ok(()));
    assert!(out.contains(&sound(true)));
    assert_eq!(goes(&out), [(ms(5), true)]);

    // Waking up has the same limit.
    rig.taken();
    rig.fill();
    rig.command(Command::Pause);
    rig.later(5_000);
    rig.command(Command::Play);
    assert_eq!(rig.later(2_000)[0], sound(false));
}

#[test]
fn a_device_that_does_not_answer_while_dragging_changes_no_place() {
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.command(Command::Scrub(ms(20_000)));
    rig.level(Lane::Video, Level::Arrived);
    rig.taken();
    assert_eq!(rig.later(2_000), [sound(false)]);
    assert_eq!(rig.state(), Seeking);
}

#[test]
fn a_lost_device_is_opened_again_at_the_same_position() {
    let mut rig = Rig::playing();
    rig.later(1_000);
    rig.hear(12_000);
    let out = rig.lose();
    assert_eq!(out[..2], [Action::Run(false), Action::OpenOutput(2)]);
    assert_eq!(goes(&out), [(ms(12_000), true)]);
    rig.taken();
    // Lost twice over, the second message says nothing new.
    let device = rig.core.device - 1;
    assert_eq!(rig.send(Input::OutputLost { device }), []);
    rig.fill();
    assert_eq!(rig.state(), Buffering);
    rig.answer(Ok(()));
    assert_eq!(rig.state(), Playing);

    // While paused it stays paused.
    rig.command(Command::Pause);
    rig.later(1_000);
    rig.lose();
    rig.answer(Ok(()));
    rig.fill();
    assert_eq!(rig.state(), Paused);
}

#[test]
fn a_device_that_is_not_needed_is_only_closed() {
    // The film has no sound.
    let mut rig = Rig::playing();
    rig.command(Command::SelectTrack {
        kind: TrackKind::Audio,
        id: None,
    });
    rig.later(1_000);
    let epoch = rig.core.epoch;
    rig.lose();
    assert_eq!((rig.core.output, rig.core.epoch), (Output::Closed, epoch));

    // The film is over.
    let mut rig = Rig::playing();
    rig.end(10_000, Then::Finish);
    rig.finished = true;
    rig.later(1_000);
    assert_eq!(rig.state(), Ended);
    rig.lose();
    assert_eq!((rig.core.output, rig.state()), (Output::Closed, Ended));
    assert!(rig.command(Command::Play).iter().any(opens));
}

#[test]
fn a_device_that_keeps_failing_is_given_up() {
    let mut rig = Rig::playing();
    for _ in 0..2 {
        rig.later(999);
        assert!(rig.lose().iter().any(opens));
        rig.answer(Ok(()));
        rig.fill();
        assert_eq!(rig.state(), Playing);
    }
    // One that has worked for a second starts the count again.
    rig.later(1_000);
    rig.lose();
    for _ in 0..2 {
        rig.answer(Ok(()));
        assert!(rig.lose().iter().any(opens));
    }
    rig.answer(Ok(()));
    let out = rig.lose();
    assert_eq!(out[0], sound(false));
    assert!(!out.iter().any(opens));
    // The others go on without it, so that nobody waits for its packets.
    let go = out.iter().find_map(|action| match action {
        Action::Go(go) => Some(go.audio),
        _ => None,
    });
    assert_eq!(go, Some(None));
    // The viewer can try again, as often as before.
    rig.command(Command::Play);
    rig.answer(Ok(()));
    assert!(rig.lose().iter().any(opens));
}

#[test]
fn a_device_given_up_after_the_end_begins_nothing() {
    let mut rig = Rig::playing();
    for _ in 0..2 {
        rig.later(999);
        rig.lose();
        rig.answer(Ok(()));
        rig.fill();
    }
    rig.end(10_000, Then::Finish);
    rig.hear(10_000);
    rig.finished = true;
    rig.later(10);
    assert_eq!(rig.state(), Ended);
    let out = rig.lose();
    assert_eq!(out[0], sound(false));
    assert!(!out.iter().any(|action| matches!(action, Action::Go(_))));
}

#[test]
fn a_new_film_waits_for_the_sound_again() {
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.answer(NO_DEVICE);
    let open = || Command::Open {
        playable: film(&[VIDEO, AUDIO]),
        at: ms(0),
        paused: false,
    };
    assert!(rig.command(open()).iter().any(opens));
    assert!(matches!(rig.core.output, Output::Opening { .. }));
    // The viewer learns that the sound is back, and what fails again is no news.
    assert_eq!(rig.answer(NO_DEVICE), []);
    rig.command(open());
    assert!(rig.answer(Ok(())).contains(&sound(true)));
    rig.command(Command::Stop);
    rig.command(open());
    // But not for a device that still has not answered.
    rig.later(2_000);
    let out = rig.command(open());
    assert!(!out.iter().any(opens));
    rig.level(Lane::Video, Level::Arrived);
    rig.level(Lane::Video, Level::Ready);
    assert_eq!(rig.state(), Playing);
}

#[test]
fn a_crash_ends_everything_and_playing_tries_again() {
    let mut rig = Rig::playing();
    rig.hear(12_000);
    let out = rig.send(Input::Crashed);
    let error = failed(PlaybackError::Failed);
    assert_eq!(
        out,
        [
            Action::Halt,
            Action::Run(false),
            position(12_000),
            state(error)
        ]
    );
    assert_eq!(rig.core.deadline(), None);
    let out = rig.command(Command::Play);
    assert!(matches!(out[0], Action::Replace(_)), "{out:?}");
    assert!(out.iter().any(opens));
    assert_eq!(goes(&out), [(ms(12_000), true)]);

    let mut rig = Rig::new();
    assert_eq!(rig.send(Input::Crashed), []);
    assert_eq!(rig.state(), Idle);
}

/// Anything that can happen, with the epoch of reports counted back from the current one.
#[derive(Clone, Debug)]
enum Event {
    Command(Command),
    Report(u32, Report),
    Output(bool),
    OutputLost,
    Crashed,
    /// The sound clock reaches this place, and says whether everything is heard.
    Heard(MediaTime, bool),
    /// Time passes.
    Later(i64),
}

#[derive(Clone, Copy, Debug)]
enum Report {
    Taken,
    Read(MediaTime, Then),
    Level(Lane, Level),
}

fn media() -> impl Strategy<Value = MediaTime> {
    (-1_000..101_000_i64).prop_map(ms)
}

fn commands() -> impl Strategy<Value = Command> {
    let kinds = [TrackKind::Video, TrackKind::Audio, TrackKind::Subtitle];
    let tracks = vec((prop::sample::select(kinds.to_vec()), any::<bool>()), 0..5);
    let kind = prop::sample::select(kinds.to_vec());
    prop_oneof![
        2 => (tracks, media(), any::<bool>()).prop_map(|(tracks, at, paused)| Command::Open {
            playable: film(&tracks),
            at,
            paused,
        }),
        4 => Just(Command::Play),
        2 => Just(Command::Pause),
        1 => Just(Command::Stop),
        3 => media().prop_map(Command::Seek),
        3 => media().prop_map(Command::Scrub),
        2 => (kind, prop::option::of((0..5_u32).prop_map(TrackId)))
            .prop_map(|(kind, id)| Command::SelectTrack { kind, id }),
        1 => (250..=2_000_u16).prop_map(|speed| Command::SetSpeed(Speed::new(speed).unwrap())),
    ]
}

fn reports() -> impl Strategy<Value = Report> {
    let then = prop_oneof![
        Just(Then::Finish),
        media().prop_map(Then::Continue),
        Just(Then::Fail(DAMAGED)),
    ];
    let levels = vec![
        Level::Arrived,
        Level::Ready,
        Level::Ready,
        Level::Absent,
        Level::Starved,
        Level::Ended,
        Level::Broken(DAMAGED),
    ];
    let lanes = prop::sample::select(vec![Lane::Video, Lane::Audio]);
    prop_oneof![
        1 => Just(Report::Taken),
        1 => (media(), then).prop_map(|(until, then)| Report::Read(until, then)),
        5 => (lanes, prop::sample::select(levels))
            .prop_map(|(lane, level)| Report::Level(lane, level)),
    ]
}

fn events() -> impl Strategy<Value = Event> {
    prop_oneof![
        3 => commands().prop_map(Event::Command),
        8 => (prop_oneof![6 => Just(0_u32), 1 => 1..4_u32], reports())
            .prop_map(|(age, report)| Event::Report(age, report)),
        3 => prop::bool::weighted(0.8).prop_map(Event::Output),
        1 => Just(Event::OutputLost),
        1 => Just(Event::Crashed),
        2 => (media(), any::<bool>()).prop_map(|(at, finished)| Event::Heard(at, finished)),
        4 => prop_oneof![0..300_i64, 0..6_000_i64].prop_map(Event::Later),
    ]
}

impl Rig {
    fn report(&mut self, epoch: u32, report: Report) -> Vec<Action> {
        self.send(match report {
            Report::Taken => Input::Taken { epoch },
            Report::Read(until, then) => Input::Read { epoch, until, then },
            Report::Level(lane, level) => Input::Level { epoch, lane, level },
        })
    }

    /// Time passes as in the engine: with a tick at each deadline.
    fn pass(&mut self, millis: i64) -> Vec<Action> {
        let end = self.at + millis * MS;
        let mut out = Vec::new();
        while let Some(at) = self.core.deadline().filter(|at| *at <= end) {
            self.at = at.max(self.at);
            out.extend(self.send(Input::Tick));
            let next = self.core.deadline();
            assert!(next.is_none_or(|next| next > self.at), "{next:?}");
        }
        self.at = end;
        out
    }
}

impl Rig {
    /// From here on every thread does its work, and the viewer lets the film play.
    fn play_to_the_end(&mut self) {
        let mut out = self.answer(Ok(()));
        out.extend(self.command(Command::Seek(ms(50_000))));
        out.extend(self.command(Command::Play));
        for _ in 0..20 {
            for action in mem::take(&mut out) {
                match action {
                    Action::OpenOutput(_) | Action::Resume => out.extend(self.answer(Ok(()))),
                    Action::Go(go) if go.epoch == self.core.epoch => {
                        let media = go.to;
                        self.heard = Some(Position {
                            epoch: go.epoch,
                            media,
                        });
                        self.finished = true;
                        out.extend(self.report(go.epoch, Report::Taken));
                        let lanes = [(go.video, Lane::Video), (go.audio, Lane::Audio)];
                        for (_, lane) in lanes.iter().filter(|(track, _)| track.is_some()) {
                            for level in [Level::Arrived, Level::Ready, Level::Ended] {
                                out.extend(self.report(go.epoch, Report::Level(*lane, level)));
                            }
                        }
                        out.extend(self.report(go.epoch, Report::Read(media, Then::Finish)));
                    }
                    _ => {}
                }
            }
            out.extend(self.pass(250));
        }
    }
}

/// What the actions so far add up to.
#[derive(Default)]
struct Seen {
    running: bool,
    epoch: u32,
    silent: bool,
    state: Option<PlayerState>,
}

impl Seen {
    fn take(&mut self, out: &[Action]) {
        for action in out {
            match action {
                Action::Run(running) => {
                    assert_ne!(*running, self.running);
                    self.running = *running;
                }
                Action::Go(go) => {
                    assert!(go.epoch > self.epoch && !self.running, "{go:?}");
                    self.epoch = go.epoch;
                }
                Action::Tell(PlayerEvent::SoundOutput { available }) => {
                    assert_eq!(*available, self.silent);
                    self.silent = !available;
                }
                Action::Tell(PlayerEvent::State(state)) => {
                    assert_ne!(Some(*state), self.state);
                    self.state = Some(*state);
                }
                _ => {}
            }
        }
        assert_eq!(self.running, self.state == Some(Playing));
    }
}

/// Few by default, because each mutant runs them again.
fn cases() -> ProptestConfig {
    if std::env::var_os("PROPTEST_CASES").is_some() {
        ProptestConfig::default()
    } else {
        ProptestConfig::with_cases(64)
    }
}

proptest! {
    #![proptest_config(cases())]

    #[test]
    fn no_order_of_events_breaks_the_rules(events in vec(events(), 1..60)) {
        let mut rig = Rig::new();
        let mut seen = Seen::default();
        for event in events {
            let idle = rig.state() == Idle;
            let opens = matches!(event, Event::Command(Command::Open { .. } | Command::SetSpeed(_)));
            let out = match event {
                Event::Command(command) => rig.command(command),
                Event::Report(age, report) => {
                    // What is due anyway is not the report's doing.
                    seen.take(&rig.send(Input::Tick));
                    let epoch = rig.core.epoch.saturating_sub(age);
                    let old = epoch < rig.core.epoch;
                    let out = rig.report(epoch, report);
                    prop_assert!(!old || out.is_empty(), "{out:?}");
                    out
                }
                Event::Output(works) => {
                    rig.answer(works.then_some(()).ok_or(OutputError::NoDevice))
                }
                Event::OutputLost => rig.lose(),
                Event::Crashed => rig.send(Input::Crashed),
                Event::Heard(media, finished) => {
                    rig.heard = Some(Position { epoch: rig.core.epoch, media });
                    rig.finished = finished;
                    Vec::new()
                }
                Event::Later(millis) => rig.pass(millis),
            };
            prop_assert!(!idle || opens || out.is_empty(), "{out:?}");
            seen.take(&out);
        }
        rig.play_to_the_end();
        let state = rig.state();
        prop_assert!(matches!(state, Idle | Ended | PlayerState::Error(_)), "{state:?}");
    }
}

#[test]
fn a_late_answer_of_an_older_device_counts_for_nothing() {
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    let older = rig.core.device;
    rig.command(Command::Stop);
    rig.command(Command::Open {
        playable: film(&[VIDEO]),
        at: ms(0),
        paused: false,
    });
    for device in [older, older + 1] {
        let result = Ok(());
        assert_eq!(rig.send(Input::Output { device, result }), []);
        assert_eq!(rig.send(Input::OutputLost { device }), []);
    }
    let out = rig.command(Command::Open {
        playable: film(&[AUDIO]),
        at: ms(0),
        paused: false,
    });
    assert!(out.iter().any(opens), "{out:?}");
    let (device, result) = (older, NO_DEVICE);
    assert_eq!(rig.send(Input::Output { device, result }), []);
    rig.answer(Ok(()));
    rig.level(Lane::Audio, Level::Ready);
    assert_eq!(rig.state(), Playing);
    // Nobody has asked again.
    assert_eq!(rig.answer(Ok(())), []);
}

#[test]
fn a_device_that_goes_before_it_has_answered_is_lost_too() {
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    let first = rig.core.device;
    let out = rig.lose();
    assert!(out.contains(&Action::OpenOutput(first + 1)), "{out:?}");
    assert_eq!(goes(&out), [(ms(10_000), true)]);
    // The answer was on its way.
    let (device, result) = (first, Ok(()));
    assert_eq!(rig.send(Input::Output { device, result }), []);
    rig.lose();
    assert_eq!(rig.lose()[0], sound(false));
    // One that answered too late, and is gone before its answer comes.
    rig.command(Command::Play);
    assert_eq!(rig.lose(), []);
    assert!(rig.command(Command::Play).iter().any(opens));
}

#[test]
fn playback_goes_on_past_the_length_the_file_claims() {
    // The claim is 100 s, and the sound has come to 140 s.
    let late = || {
        let mut rig = Rig::playing();
        rig.later(1_000);
        rig.hear(140_000);
        rig
    };
    let mut rig = late();
    let out = rig.level(Lane::Audio, Level::Broken(DAMAGED));
    let mut system = clock(1, 140_000);
    system.run(rig.at, true);
    assert_eq!(out[1], Action::Clock(Some(system)));
    // The viewer sees the claim.
    assert_eq!(rig.later(250), [position(100_000)]);

    let mut rig = late();
    let out = rig.lose();
    assert_eq!(goes(&out), [(ms(140_000), true)]);
    assert!(out.contains(&position(100_000)));

    let mut rig = late();
    rig.send(Input::Crashed);
    assert_eq!(goes(&rig.command(Command::Play)), [(ms(140_000), true)]);
}

#[test]
fn a_place_that_waits_behind_a_first_answer_has_its_own_time() {
    let mut rig = Rig::open(&[VIDEO]);
    rig.command(Command::Seek(ms(20_000)));
    rig.send(Input::Taken { epoch: 1 });
    // The thread has opened the file and can hang now.
    assert_eq!(rig.core.deadline(), Some(rig.at + 100 * MS));
    assert!(matches!(rig.later(100)[0], Action::Replace(_)));
}

#[test]
fn a_broken_picture_without_a_device_goes_on_silently() {
    let broken = Level::Broken(DAMAGED);
    let reads_sound = |out: &[Action]| {
        let sound = |action: &Action| matches!(action, Action::Go(go) if go.audio.is_some());
        out.iter().any(sound)
    };
    // The sound was read when the device failed.
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.answer(NO_DEVICE);
    assert_eq!(goes(&rig.level(Lane::Video, broken)), []);
    assert_eq!(rig.state(), Playing);
    // It is still read after a seek, although nobody hears it.
    assert!(reads_sound(&rig.command(Command::Seek(ms(20_000)))));
    rig.level(Lane::Video, broken);
    assert_eq!(rig.state(), Playing);

    // It was not read, because the picture was enough.
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.answer(NO_DEVICE);
    rig.command(Command::Seek(ms(20_000)));
    let out = rig.level(Lane::Video, broken);
    assert_eq!(goes(&out), [(ms(20_000), true)]);
    assert!(reads_sound(&out));
    assert_eq!(goes(&rig.level(Lane::Video, broken)), []);
    assert_eq!(rig.state(), Playing);

    // Sound that cannot be played either is no help.
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.level(Lane::Audio, broken);
    rig.answer(NO_DEVICE);
    rig.level(Lane::Video, broken);
    assert_eq!(rig.state(), failed(DAMAGED));
}

#[test]
fn a_device_that_comes_back_for_nothing_changes_nothing() {
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.later(2_000);
    rig.command(Command::SelectTrack {
        kind: TrackKind::Audio,
        id: None,
    });
    let out = rig.answer(Ok(()));
    assert_eq!(goes(&out), []);
    assert!(out.contains(&sound(true)));
}

#[test]
fn sound_that_nobody_reads_ends_at_the_claimed_length() {
    let mut rig = Rig::open(&[AUDIO]);
    rig.taken();
    // The sound thread hangs, so its queue fills up and the demux thread never gets to the end.
    rig.later(2_000);
    rig.taken();
    assert_eq!(rig.state(), Playing);
    rig.later(89_999);
    assert_eq!(rig.state(), Playing);
    assert_eq!(rig.core.deadline(), Some(rig.at + 10 * MS));
    rig.later(10);
    assert_eq!(rig.state(), Ended);
}

#[test]
fn playback_begins_without_a_picture_when_none_comes() {
    // The demux thread has read far ahead and found none.
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.answer(Ok(()));
    rig.level(Lane::Audio, Level::Ready);
    assert_eq!(rig.state(), Opening);
    rig.level(Lane::Video, Level::Absent);
    assert_eq!(rig.state(), Playing);
}

#[test]
fn playback_goes_on_when_the_last_picture_is_over_and_none_comes() {
    let mut rig = Rig::open(&[VIDEO, AUDIO]);
    rig.answer(Ok(()));
    rig.level(Lane::Video, Level::Arrived);
    rig.level(Lane::Video, Level::Ready);
    rig.level(Lane::Audio, Level::Ready);
    assert_eq!(rig.state(), Playing);
    // The demux thread has read far ahead before the last picture is over.
    rig.level(Lane::Video, Level::Absent);
    rig.level(Lane::Video, Level::Starved);
    assert_eq!(rig.state(), Playing);
    // Once there are pictures again, playback waits for them.
    rig.level(Lane::Video, Level::Ready);
    rig.level(Lane::Video, Level::Starved);
    assert_eq!(rig.state(), Buffering);
    // In the other order too.
    rig.level(Lane::Video, Level::Absent);
    assert_eq!(rig.state(), Playing);
}
