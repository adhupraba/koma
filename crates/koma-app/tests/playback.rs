//! The session with a real player, without a sound device and without a window: a film of the test media plays, pauses
//! and closes, and a second one follows the first. Only `koma-open` and `koma-store` are left out.
#![forbid(unsafe_code)]
// Test code outside `#[test]` functions too: a failed unwrap, expect or panic is a failed test.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use koma_app::film::{FilmSources, OpenedFilm, PlayTarget};
use koma_app::playback::{Playback, PlaybackAction};
use koma_app::player_events::PlayerEvents;
use koma_app::source_root::{LocalRoot, SourceRoot};
use koma_app::store_thread::Change;
use koma_audio::device::{DeviceInfo, Ended, StreamPlan};
use koma_audio::{Backend, OutputError, Renderer, Stream};
use koma_core::{
    FileId, Interrupt, ItemId, ItemKey, MediaTime, PlayerEvent, PlayerState, SourceId, VPath,
};
use koma_ffmpeg::Demuxer;
use koma_player::{Player, playable};
use koma_ui::strings::Strings;

/// How long the test waits for what has to happen.
const LIMIT: Duration = Duration::from_secs(10);
/// How long the screen takes to leave.
const SLIDE: Duration = Duration::from_millis(50);
const MEDIA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../koma-ffmpeg/tests/media");
/// H.264 and AAC, 2 s, so it counts as watched from 1.8 s on.
const FILE: &str = "h264-aac.mp4";

/// A computer without a sound device: the player goes by the system's clock.
struct NoSound;

impl Backend for NoSound {
    fn device(&mut self) -> Result<DeviceInfo, OutputError> {
        Err(OutputError::NoDevice)
    }

    fn open(
        &mut self,
        _: &StreamPlan,
        _: Renderer,
        _: Instant,
        _: Ended,
    ) -> Result<Box<dyn Stream>, OutputError> {
        Err(OutputError::NoDevice)
    }
}

/// A session and its player, joined as the window will join them.
struct Window {
    playback: Playback,
    sources: Arc<FilmSources>,
    player: Player,
    events: Arc<PlayerEvents>,
    woken: Receiver<()>,
    start: Instant,
    /// What the player said last.
    state: Option<PlayerState>,
    /// In milliseconds, since the player stopped last.
    position: Option<i64>,
    /// How many `Stop`s the player has answered.
    stopped: u32,
    saved: Vec<(String, i64)>,
    finished: u32,
}

impl Window {
    fn new() -> Self {
        let sources = Arc::new(FilmSources::default());
        let (wake, woken) = mpsc::channel();
        let events = PlayerEvents::new(move || {
            // At the end nobody listens any longer.
            let _ = wake.send(());
        });
        let put = Arc::clone(&events);
        let player = Player::new(sources.opener(), Box::new(NoSound), move |event| {
            put.put(event);
        });
        Window {
            playback: Playback::new(SLIDE),
            sources,
            player: player.unwrap(),
            events,
            woken,
            start: Instant::now(),
            state: None,
            position: None,
            stopped: 0,
            saved: Vec::new(),
            finished: 0,
        }
    }

    fn now(&self) -> Duration {
        self.start.elapsed()
    }

    fn perform(&mut self, actions: Vec<PlaybackAction>) {
        for action in actions {
            match action {
                PlaybackAction::Sources(sources) => self.sources.set(sources),
                PlaybackAction::Player(command) => self.player.command(command),
                PlaybackAction::Change(Change::SavePosition { key, position }) => {
                    let key = key.as_str().to_owned();
                    self.saved.push((key, position.as_millis()));
                }
                PlaybackAction::Change(Change::Finish(_)) => self.finished += 1,
                PlaybackAction::ReplacePlayer => panic!("the player failed"),
                PlaybackAction::Toast(key) => panic!("{key}: {:?}", self.state),
                _ => {}
            }
        }
    }

    /// Plays the test file as the film `number`, from `position` milliseconds on.
    fn play(&mut self, number: u64, position: i64) {
        let target = PlayTarget::Video {
            item: ItemId(1),
            path: VPath::new(SourceId(1), FILE).unwrap(),
        };
        let strings = Strings::english();
        let actions = self.playback.play(target, &strings, self.now());
        self.perform(actions);
        let answer = Ok(Box::new(film(number, position)));
        let actions = self.playback.opened(answer, &strings, self.now());
        self.perform(actions);
    }

    fn toggle(&mut self) {
        let actions = self.playback.toggle(self.now());
        self.perform(actions);
    }

    fn close(&mut self) {
        let actions = self.playback.close(self.now());
        self.perform(actions);
    }

    /// Goes on as the window does until `done`.
    fn wait(&mut self, what: &str, done: impl Fn(&Window) -> bool) {
        let end = Instant::now() + LIMIT;
        while !done(self) {
            assert!(
                Instant::now() < end,
                "never {what}: {:?} at {:?}",
                self.state,
                self.position
            );
            // Takes the pictures, which makes room for the next ones.
            self.player.frame_at(Instant::now());
            if self.woken.recv_timeout(Duration::from_millis(5)).is_ok() {
                for event in self.events.take() {
                    self.report(event);
                }
            }
            let actions = self.playback.tick(false, self.now());
            self.perform(actions);
        }
    }

    fn report(&mut self, event: PlayerEvent) {
        match event {
            PlayerEvent::State(state) => {
                self.state = Some(state);
                if state == PlayerState::Idle {
                    self.stopped += 1;
                    self.position = None;
                }
            }
            PlayerEvent::Position(position) => self.position = Some(position.as_millis()),
            _ => {}
        }
        let actions = self.playback.on_player(event, self.now());
        self.perform(actions);
    }
}

/// What `koma-open` would answer to the wish `number`.
fn film(number: u64, position: i64) -> OpenedFilm {
    let location = VPath::new(SourceId(1), FILE).unwrap();
    let root = Arc::new(LocalRoot::at(Path::new(MEDIA)));
    let stream = root.media().open(&location, Interrupt::new()).unwrap();
    let info = Demuxer::open(stream, Interrupt::new())
        .unwrap()
        .info()
        .clone();
    OpenedFilm {
        number,
        playable: playable(&[(location, info)], &[]).unwrap(),
        sources: vec![(SourceId(1), root)],
        card: None,
        file_name: FILE.to_owned(),
        source_name: "Films".to_owned(),
        item: None,
        key: Some(ItemKey::movie(number)),
        last_file: Some(FileId(1)),
        position: MediaTime::from_millis(position).unwrap(),
        length: MediaTime::from_millis(2000),
        film_size: (0, 0),
        sample_aspect: (0, 1),
    }
}

fn key(number: u64) -> String {
    ItemKey::movie(number).as_str().to_owned()
}

#[test]
fn a_film_plays_pauses_and_stops_through_the_session() {
    let mut window = Window::new();
    window.play(1, 0);
    window.wait("playing on", |window| {
        window.state == Some(PlayerState::Playing) && window.position > Some(0)
    });
    // A pause saves the position reported last.
    let heard = window.position.unwrap();
    window.toggle();
    assert_eq!(window.saved, [(key(1), heard)]);
    window.wait("paused", |window| window.state == Some(PlayerState::Paused));
    window.toggle();
    window.wait("playing again", |window| {
        window.state == Some(PlayerState::Playing)
    });
    window.close();
    window.wait("stopped", |window| window.stopped == 1);
    assert!(window.playback.view(window.now()).is_none());
    assert!(window.saved.iter().all(|(_, at)| *at < 1800));
    assert_eq!(window.finished, 0);
}

#[test]
fn two_films_in_a_row_keep_their_positions() {
    let mut window = Window::new();
    window.play(1, 0);
    window.wait("playing on", |window| window.position > Some(0));
    let first = window.position.unwrap();
    window.play(2, 1000);
    assert_eq!(window.saved, [(key(1), first)]);
    window.wait("the second film playing on", |window| {
        window.stopped == 1
            && window.state == Some(PlayerState::Playing)
            && window.position > Some(1000)
    });
    let second = window.position.unwrap();
    window.toggle();
    assert_eq!(window.saved, [(key(1), first), (key(2), second)]);
    window.close();
    window.wait("stopped", |window| window.stopped == 2);
    let (of_first, of_second) = window.saved.split_at(1);
    assert!(of_first.iter().all(|(_, at)| *at < 1000));
    let its_own = |(name, at): &(String, i64)| *name == key(2) && (1000..1800).contains(at);
    assert!(of_second.iter().all(its_own), "{of_second:?}");
    assert_eq!(window.finished, 0);
}
