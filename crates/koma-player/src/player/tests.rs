use std::mem;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender};

use koma_audio::OutputError;
use koma_core::fakes::MemoryRandomAccess;
use koma_core::{
    Interrupt, MediaTime, Playable, PlaybackError, PlayerState, RandomAccess, SourceError, Speed,
    SubtitleColour, TextStyle, TrackId, TrackKind, VPath,
};

use super::*;
use crate::resolve::{Sidecar, playable};
use crate::subtitles::CanvasQueue;
use crate::test_media::{
    AV1_FLAC_MKV, FakeDevice, H264_AAC_MP4, HDR10_META_MKV, HEVC10_FEATURES_MKV, SUBS_ASS_FONT_MKV,
    SUBS_BITMAP_MKV, SUBS_SRT, info, path, shared_gpu,
};
use crate::worker::{Job, Start, Step, lock};

const DEMUX: &str = "koma-demux";
const VIDEO: &str = "koma-video";
const AUDIO: &str = "koma-audio";
const SUBTITLES: &str = "koma-subtitles";

/// The files the tests can open.
const FILES: [(&str, &[u8]); 7] = [
    ("mp4", H264_AAC_MP4),
    ("flac", AV1_FLAC_MKV),
    ("features", HEVC10_FEATURES_MKV),
    ("ass", SUBS_ASS_FONT_MKV),
    ("bitmap", SUBS_BITMAP_MKV),
    ("subs.srt", SUBS_SRT),
    ("hdr10", HDR10_META_MKV),
];

fn ms(millis: i64) -> MediaTime {
    MediaTime::from_millis(millis).unwrap()
}

fn film(name: &str) -> Playable {
    // What it claims to be is enough for a file that cannot be opened.
    let clip = FILES.iter().find(|file| file.0 == name);
    let clip = clip.map_or(H264_AAC_MP4, |file| file.1);
    playable(&[(path(name), info(clip))], &[]).unwrap()
}

pub(crate) fn open(name: &str, at: i64, paused: bool) -> Command {
    Command::Open {
        playable: film(name),
        at: ms(at),
        paused,
    }
}

/// The MP4 clip with these sidecar files beside it, which get the ids 2 and up.
fn with_sidecars(names: &[&str], at: i64, paused: bool) -> Command {
    let sidecar = |name: &&str| Sidecar {
        path: path(name),
        language: None,
        title: None,
        forced: false,
        hearing_impaired: false,
    };
    let sidecars: Vec<_> = names.iter().map(sidecar).collect();
    let film = playable(&[(path("mp4"), info(H264_AAC_MP4))], &sidecars);
    Command::Open {
        playable: film.unwrap(),
        at: ms(at),
        paused,
    }
}

pub(crate) fn subtitle(id: Option<u32>) -> Command {
    Command::SelectTrack {
        kind: TrackKind::Subtitle,
        id: id.map(TrackId),
    }
}

/// The pixels of a canvas.
type Cue = Option<Vec<u8>>;

fn opener() -> Opener {
    Arc::new(|location: &VPath, interrupt| {
        assert!(*location != path("panics"), "asked to");
        let file = FILES.iter().find(|file| *location == path(file.0));
        let (_, clip) = file.ok_or(SourceError::NotFound)?;
        let file = MemoryRandomAccess::new(clip.to_vec(), interrupt);
        Ok(Box::new(file) as Box<dyn RandomAccess>)
    })
}

/// Takes the workers of a player, which then take turns on the test's thread. So nothing depends on how fast the machine is.
#[derive(Clone, Default)]
pub(crate) struct OneThread(Arc<Mutex<Waiting>>);

#[derive(Default)]
struct Waiting {
    starts: Vec<(String, Start)>,
    /// The system has no thread left.
    is_full: bool,
}

impl Threads for OneThread {
    fn start(&self, name: &str, start: Start) -> io::Result<()> {
        let mut waiting = lock(&self.0);
        if waiting.is_full {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        waiting.starts.push((name.to_owned(), start));
        Ok(())
    }
}

type Named = (String, Box<dyn Job>);

/// A player whose time and device the test runs. The threads go before the player, which would wait for them.
pub(crate) struct Bench {
    jobs: Vec<Named>,
    /// Those that hang in a call of the system.
    hung: Vec<Named>,
    threads: OneThread,
    pub(crate) player: Player,
    device: FakeDevice,
    origin: Instant,
    events: mpsc::Receiver<PlayerEvent>,
    /// The times of the pictures that came on the screen.
    seen: Vec<i64>,
}

impl Bench {
    /// Marks the shown picture as one of a hardware decoder.
    pub(crate) fn fake_surface(&mut self) {
        let frame = self.player.shown.frame.as_mut().unwrap();
        frame.set_fake_hw_surface();
    }

    /// This instant on the player's clock.
    pub(crate) fn at(&self) -> Instant {
        self.origin + Duration::from_nanos(u64::try_from(self.now()).unwrap())
    }

    /// Whether the player holds a picture, and with a hardware one its surface. Unlike a look at the picture, this takes none.
    pub(crate) fn shows_a_picture(&self) -> bool {
        self.player.shown.frame.is_some()
    }

    /// How many pictures the GPU may still read.
    pub(crate) fn held(&self) -> usize {
        self.player.frames.in_flight_len()
    }

    /// The queue of the pictures, to keep it in use.
    pub(crate) fn frames(&self) -> Arc<FrameQueue> {
        self.player.frames.clone()
    }

    /// The queue of the subtitles, to keep it in use.
    pub(crate) fn canvases(&self) -> Arc<CanvasQueue> {
        self.player.canvases.clone()
    }
}

impl Bench {
    pub(crate) fn new() -> Self {
        Self::on(OneThread::default(), VideoConfig::default()).unwrap()
    }

    pub(crate) fn on(threads: OneThread, video: VideoConfig) -> io::Result<Self> {
        let device = FakeDevice::new(48_000, 2);
        let origin = Instant::now();
        let (tell, events) = mpsc::channel();
        let now: TimeSource = {
            let device = device.clone();
            Arc::new(move || device.lock().at)
        };
        let shared: Arc<dyn Threads> = Arc::new(threads.clone());
        let player = Player::start(
            &shared,
            opener(),
            Box::new(device.clone()),
            video,
            Box::new(move |event| tell.send(event).unwrap()),
            origin,
            now,
        )?;
        Ok(Self {
            jobs: Vec::new(),
            hung: Vec::new(),
            threads,
            player,
            device,
            origin,
            events,
            seen: Vec::new(),
        })
    }

    /// One that has opened the MP4 clip and played so much of it.
    fn playing(millis: i64) -> Self {
        let mut bench = Self::new();
        bench.command(open("mp4", 0, false));
        bench.play(millis);
        assert_eq!(bench.states().last(), Some(&PlayerState::Playing));
        bench.seen.clear();
        bench
    }

    /// Gives a command and lets the threads do what follows, in no time.
    pub(crate) fn command(&mut self, command: Command) {
        self.player.command(command);
        self.settle();
    }

    /// Each worker does its next step.
    fn turn(&mut self) -> bool {
        let starts = mem::take(&mut lock(&self.threads.0).starts);
        let mut is_busy = !starts.is_empty();
        let new = starts.into_iter().map(|(name, start)| (name, start()));
        self.jobs.extend(new);
        self.jobs.retain_mut(|(_, job)| {
            let step = catch_unwind(AssertUnwindSafe(|| job.turn()));
            // A panic ends the thread.
            let step = step.unwrap_or(None);
            is_busy |= !matches!(step, Some(Step::Wait(_)));
            step.is_some()
        });
        is_busy
    }

    /// Lets the workers do all there is to do at this instant.
    pub(crate) fn settle(&mut self) {
        let mut quiet = 0;
        for _ in 0..100_000 {
            quiet = if self.turn() { 0 } else { quiet + 1 };
            // One worker's message can be the next one's work, but the ways between them are short.
            if quiet == 10 {
                return;
            }
        }
        panic!("the workers never rest");
    }

    fn now(&self) -> i64 {
        self.device.lock().at
    }

    /// The position of the clock.
    fn position(&mut self) -> MediaTime {
        let at = self.now();
        self.player.clock.position(at).unwrap().media
    }

    /// The picture at this instant: its time, if there is one.
    fn look(&mut self) -> Option<i64> {
        let at = u64::try_from(self.now()).unwrap();
        let picture = self.player.frame_at(self.origin + Duration::from_nanos(at));
        assert!(!picture.busy);
        let (is_there, fresh) = (picture.frame.is_some(), picture.fresh);
        let media = self.player.shown.media.as_millis();
        if is_there && fresh {
            self.seen.push(media);
        }
        is_there.then_some(media)
    }

    /// The subtitles with the picture of this instant, and whether they are another thing than the last time.
    fn subtitles(&mut self) -> (Cue, bool) {
        let at = u64::try_from(self.now()).unwrap();
        let picture = self.player.frame_at(self.origin + Duration::from_nanos(at));
        assert!(!picture.busy);
        let cue = picture.subtitles.map(|canvas| canvas.pixels().to_vec());
        (cue, picture.fresh_subtitles)
    }

    fn cue(&mut self) -> Cue {
        self.subtitles().0
    }

    /// One that has paused the clip with the ASS track at `at` and selected the track.
    fn subtitled(at: i64) -> Self {
        let mut bench = Self::new();
        bench.show_subtitle(at);
        bench
    }

    fn show_subtitle(&mut self, at: i64) {
        self.command(open("ass", at, true));
        self.command(subtitle(Some(1)));
    }

    /// The thread called `name` takes a turn, and no other one.
    fn step(&mut self, name: &str) {
        let job = self.jobs.iter_mut().find(|job| job.0 == name).unwrap();
        job.1.turn();
    }

    /// Lets this much time pass, with a look at the picture every 10 ms. Returns what was heard.
    fn play(&mut self, millis: i64) -> Vec<f32> {
        let mut heard = Vec::new();
        for _ in 0..millis / 10 {
            self.settle();
            self.look();
            match self.device.play() {
                Some(sound) => heard.extend(sound),
                None => self.device.lock().at += 10_000_000,
            }
        }
        self.settle();
        self.look();
        heard
    }

    /// The thread called `name` hangs from now on.
    fn hang(&mut self, name: &str) {
        let found = self.jobs.iter().position(|job| job.0 == name).unwrap();
        self.hung.push(self.jobs.remove(found));
    }

    /// The thread called `name` ends as by a panic.
    fn crash(&mut self, name: &str) {
        let found = self.jobs.iter().position(|job| job.0 == name).unwrap();
        self.jobs.remove(found);
        self.settle();
    }

    fn events(&self) -> Vec<PlayerEvent> {
        self.events.try_iter().collect()
    }

    /// The states since the last look at the events.
    fn states(&self) -> Vec<PlayerState> {
        states(&self.events())
    }
}

fn states(events: &[PlayerEvent]) -> Vec<PlayerState> {
    let state = |event: &PlayerEvent| match event {
        PlayerEvent::State(state) => Some(*state),
        _ => None,
    };
    events.iter().filter_map(state).collect()
}

/// The times of `count` pictures of 40 ms from `first` on.
fn every_40(first: i64, count: i64) -> Vec<i64> {
    (0..count).map(|n| first + n * 40).collect()
}

fn is_silent(heard: &[f32]) -> bool {
    heard.iter().all(|sample| sample.abs() < 1e-4)
}

use PlayerState::{Buffering, Ended, Idle, Opening, Paused, Playing, Seeking};

const FAILED: PlayerState = PlayerState::Error(PlaybackError::Failed);

#[test]
fn a_film_plays_to_its_end() {
    let mut bench = Bench::new();
    bench.command(open("mp4", 0, false));
    assert_eq!(bench.look(), Some(0));
    while bench.now() < 2_500_000_000 {
        let heard = bench.play(10);
        let position = bench.position().as_millis();
        if (100..1_900).contains(&position) {
            assert!(!is_silent(&heard), "{position}");
            // The picture is the one of this time.
            let picture = bench.look().unwrap();
            assert!((0..40).contains(&(position - picture)), "{position}");
        }
    }
    assert_eq!(bench.seen, every_40(0, 50));
    assert_eq!(bench.player.frame_at(bench.origin).skipped, 0);

    let events = bench.events();
    assert_eq!(states(&events), [Opening, Buffering, Playing, Ended]);
    let tracks = PlayerEvent::Tracks {
        video: Some(TrackId(0)),
        audio: Some(TrackId(1)),
        subtitle: None,
    };
    assert_eq!(events[0], tracks);
    let pictures = events
        .iter()
        .filter(|event| **event == PlayerEvent::Picture);
    assert_eq!(pictures.count(), 1);
    let positions: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            PlayerEvent::Position(position) => Some(position.as_millis()),
            _ => None,
        })
        .collect();
    assert!(
        positions.is_sorted() && positions.len() > 8,
        "{positions:?}"
    );
    assert_eq!((positions[0], positions.last()), (0, Some(&2_000)));
}

#[test]
fn pausing_holds_the_position_and_the_picture() {
    let mut bench = Bench::playing(500);
    bench.command(Command::Pause);
    assert_eq!(bench.states(), [Paused]);
    // The fade takes 5 ms, and the limiter keeps 5 ms more.
    bench.play(20);
    let (position, picture) = (bench.position(), bench.look());
    assert!(is_silent(&bench.play(300)));
    assert_eq!((bench.position(), bench.look()), (position, picture));

    bench.command(Command::Play);
    assert_eq!(bench.states(), [Playing]);
    assert!(!is_silent(&bench.play(300)));
    let went = bench.position().as_millis() - position.as_millis();
    assert!((290..=300).contains(&went), "{went}");
}

#[test]
fn a_seek_while_paused_shows_the_picture_of_its_place() {
    let mut bench = Bench::playing(500);
    bench.command(Command::Pause);
    bench.play(20);
    let before = bench.look();
    bench.seen.clear();
    bench.events();
    // Until the new picture is there, the old one stays.
    bench.player.command(Command::Seek(ms(1_500)));
    bench.turn();
    assert_eq!(bench.look(), before);
    bench.settle();
    assert_eq!(bench.look(), Some(1_480));
    assert_eq!(bench.seen, [1_480]);
    let events = bench.events();
    assert_eq!(states(&events), [Seeking, Paused]);
    assert!(events.contains(&PlayerEvent::Picture));
    bench.play(100);
    assert_eq!(bench.look(), Some(1_480));
    bench.command(Command::Play);
    bench.play(100);
    assert_eq!(bench.states(), [Playing]);
    let position = bench.position().as_millis();
    assert!((1_590..=1_600).contains(&position), "{position}");
}

#[test]
fn dragging_shows_keyframes_without_sound() {
    let mut bench = Bench::playing(300);
    bench.command(Command::Scrub(ms(1_700)));
    assert_eq!(bench.look(), Some(1_000));
    assert_eq!(bench.states(), [Seeking]);
    assert!(is_silent(&bench.play(100)[2 * 960..]));
    bench.command(Command::Seek(ms(1_700)));
    assert_eq!(bench.look(), Some(1_680));
    bench.play(50);
    assert_eq!(bench.states(), [Buffering, Playing]);
}

#[test]
fn the_picture_of_an_old_film_goes() {
    let mut bench = Bench::playing(500);
    assert!(bench.look().is_some());
    bench.command(Command::Stop);
    assert_eq!(bench.states(), [Idle]);
    assert_eq!(bench.look(), None);
    assert!(!bench.device.is_open());

    bench.command(open("mp4", 0, false));
    bench.play(100);
    assert!(bench.look().is_some());
    bench.player.command(open("flac", 0, false));
    // The engine has it, and the other threads do not know yet.
    bench.turn();
    assert_eq!(bench.look(), None);
    bench.settle();
    assert_eq!(bench.look(), Some(0));
    bench.play(1_100);
    assert_eq!(bench.states().last(), Some(&Ended));
}

#[test]
fn another_sound_track_goes_on_at_the_position() {
    let mut bench = Bench::new();
    bench.command(open("features", 0, false));
    bench.play(500);
    // The forced track in the language of the sound shows without asking.
    let first = PlayerEvent::Tracks {
        video: Some(TrackId(0)),
        audio: Some(TrackId(1)),
        subtitle: Some(TrackId(3)),
    };
    let events = bench.events();
    assert_eq!(events[0], first);
    let before = bench.position().as_millis();
    let other = Command::SelectTrack {
        kind: TrackKind::Audio,
        id: Some(TrackId(2)),
    };
    bench.command(other);
    let heard = bench.play(200);
    let events = bench.events();
    assert_eq!(states(&events), [Seeking, Buffering, Playing]);
    let tracks = PlayerEvent::Tracks {
        video: Some(TrackId(0)),
        audio: Some(TrackId(2)),
        subtitle: Some(TrackId(3)),
    };
    assert!(events.contains(&tracks), "{events:?}");
    assert!(!is_silent(&heard));
    let went = bench.position().as_millis() - before;
    // No more than one block of sound is heard twice or lost.
    assert!((180..=220).contains(&went), "{went}");
}

#[test]
fn a_lost_device_changes_nothing_but_the_device() {
    let mut bench = Bench::playing(500);
    let before = bench.position().as_millis();
    bench.device.lose();
    bench.settle();
    assert!(!is_silent(&bench.play(300)));
    let went = bench.position().as_millis() - before;
    assert!((280..=320).contains(&went), "{went}");
    let events = bench.events();
    assert_eq!(states(&events).last(), Some(&Playing));
    let sound = |available| PlayerEvent::SoundOutput { available };
    assert!(!events.contains(&sound(false)));

    // Without any device the film goes on by the system's clock.
    let before = bench.position().as_millis();
    bench.device.lock().info = Err(OutputError::NoDevice);
    bench.device.lose();
    bench.settle();
    bench.play(300);
    let went = bench.position().as_millis() - before;
    assert!((280..=320).contains(&went), "{went}");
    let events = bench.events();
    assert_eq!(states(&events).last(), Some(&Playing));
    assert!(events.contains(&sound(false)));
    bench.play(1_500);
    assert_eq!(bench.states(), [Ended]);
    assert_eq!(bench.seen.last(), Some(&1_960));
}

#[test]
fn sound_alone_without_a_device_leads_to_the_end() {
    let mut bench = Bench::new();
    bench.device.lock().info = Err(OutputError::NoDevice);
    bench.command(open("mp4", 0, true));
    let picture_off = Command::SelectTrack {
        kind: TrackKind::Video,
        id: None,
    };
    bench.command(picture_off);
    bench.command(Command::Play);
    bench.play(1_900);
    assert_eq!(bench.states().last(), Some(&Playing));
    bench.play(200);
    assert_eq!(bench.states(), [Ended]);
}

#[test]
fn a_callback_that_fails_counts_as_a_lost_device() {
    let mut bench = Bench::playing(500);
    let before = bench.position().as_millis();
    bench.device.fail();
    // It is noticed with the next look at the time.
    bench.play(600);
    assert!(!is_silent(&bench.play(100)));
    assert_eq!(bench.states().last(), Some(&Playing));
    let went = bench.position().as_millis() - before;
    assert!((400..=720).contains(&went), "{went}");
}

#[test]
fn a_thread_that_hangs_is_left_behind() {
    let mut bench = Bench::playing(500);
    bench.hang(DEMUX);
    bench.command(Command::Seek(ms(1_000)));
    bench.play(90);
    assert_eq!(bench.states(), [Seeking]);
    // It gets 100 ms and not more.
    bench.play(10);
    assert_eq!(bench.look(), Some(1_000));
    bench.play(20);
    assert_eq!(bench.states(), [Buffering, Playing]);
    // What becomes of it later changes nothing.
    bench.hung.clear();
    bench.play(100);
    assert_eq!(bench.states(), []);

    bench.hang(DEMUX);
    bench.command(Command::Stop);
    assert_eq!(bench.states(), [Idle]);
    assert!(!bench.device.is_open());
    bench.command(open("mp4", 0, false));
    bench.play(100);
    assert_eq!(bench.states(), [Opening, Buffering, Playing]);
}

#[test]
fn a_source_that_panics_is_an_error() {
    let mut bench = Bench::new();
    bench.command(open("panics", 0, false));
    assert_eq!(bench.states(), [Opening, FAILED]);
    bench.command(open("missing", 0, false));
    let missing = PlayerState::Error(PlaybackError::Source(SourceError::NotFound));
    assert_eq!(bench.states(), [Opening, missing]);
    bench.command(open("mp4", 0, false));
    bench.play(100);
    assert_eq!(bench.states(), [Opening, Buffering, Playing]);
}

#[test]
fn a_crashed_thread_is_an_error_and_playing_starts_it_again() {
    for name in [DEMUX, VIDEO, AUDIO, SUBTITLES] {
        let mut bench = Bench::playing(500);
        let before = bench.position().as_millis();
        bench.crash(name);
        assert_eq!(bench.states(), [FAILED], "{name}");
        assert!(!bench.device.is_open());
        bench.command(Command::Play);
        assert!(!is_silent(&bench.play(200)));
        assert_eq!(bench.states().last(), Some(&Playing), "{name}");
        let went = bench.position().as_millis() - before;
        assert!((180..=220).contains(&went), "{name}: {went}");
        // Each runs once.
        let mut names: Vec<_> = bench.jobs.iter().map(|job| job.0.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, [AUDIO, DEMUX, "koma-engine", SUBTITLES, VIDEO]);
    }
}

#[test]
fn subtitles_follow_the_picture() {
    let mut bench = Bench::new();
    bench.command(open("ass", 0, false));
    bench.command(subtitle(Some(1)));
    let mut cues = Vec::new();
    while bench.now() < 2_500_000_000 {
        bench.play(10);
        let at = u64::try_from(bench.now()).unwrap();
        let picture = bench
            .player
            .frame_at(bench.origin + Duration::from_nanos(at));
        let media = picture.media.unwrap().as_millis();
        let cue = picture.subtitles.map(|canvas| canvas.pixels().to_vec());
        cues.push((media, cue));
    }
    for (media, cue) in &cues {
        let shows = (200..800).contains(media) || (1_000..1_800).contains(media);
        assert_eq!(cue.is_some(), shows, "{media}");
    }
    let at = |millis| cues.iter().find(|cue| cue.0 == millis).unwrap().1.clone();
    assert_ne!(at(400), at(1_200));
    assert!(bench.events().contains(&PlayerEvent::Subtitles));
}

#[test]
fn a_bitmap_track_is_shown_with_the_picture() {
    let mut bench = Bench::new();
    bench.command(open("bitmap", 400, true));
    // Its first subtitle track is the default one.
    assert!(bench.cue().is_some());
    assert!(bench.events().contains(&PlayerEvent::Subtitles));
    bench.command(Command::Seek(ms(900)));
    assert_eq!(bench.cue(), None);
}

#[test]
fn a_film_with_a_forced_track_shows_it_without_asking() {
    let mut bench = Bench::new();
    bench.command(open("features", 400, true));
    assert!(bench.cue().is_some());
}

/// A viewer that draws only when it has a reason: an event that asks for it, a player that asked to be asked again or
/// something that moves.
struct Viewer {
    bench: Bench,
    moves: bool,
    busy: bool,
    cue: Cue,
}

impl Viewer {
    fn draw_if_told(&mut self) {
        let mut told = false;
        for event in self.bench.events() {
            match event {
                PlayerEvent::State(state) => {
                    self.moves = matches!(state, Opening | Buffering | Playing | Seeking);
                    told = true;
                }
                PlayerEvent::Picture | PlayerEvent::Subtitles => told = true,
                _ => {}
            }
        }
        if told || self.busy || self.moves {
            let at = u64::try_from(self.bench.now()).unwrap();
            let at = self.bench.origin + Duration::from_nanos(at);
            let picture = self.bench.player.frame_at(at);
            self.busy = picture.busy;
            self.cue = picture.subtitles.map(|canvas| canvas.pixels().to_vec());
        }
    }

    /// Asks, lets the threads work, and draws whenever it is told. What is on the screen then.
    fn after(&mut self, command: Command) -> Cue {
        self.bench.player.command(command);
        let mut quiet = 0;
        while quiet < 10 {
            quiet = if self.bench.turn() { 0 } else { quiet + 1 };
            self.draw_if_told();
        }
        self.cue.clone()
    }
}

#[test]
fn a_viewer_that_draws_only_on_events_sees_subtitles() {
    let mut viewer = Viewer {
        bench: Bench::new(),
        moves: false,
        busy: false,
        cue: None,
    };
    viewer.after(open("ass", 400, true));
    assert_eq!(viewer.after(subtitle(None)), None);
    let first = viewer.after(subtitle(Some(1)));
    assert!(first.is_some());
    // The cue time goes back before the first cue.
    assert_eq!(viewer.after(Command::SetSubtitleDelay(ms(500))), None);
    assert_eq!(viewer.after(Command::Seek(ms(900))), first);
    assert_eq!(viewer.after(Command::SetSubtitleDelay(ms(0))), None);
    let second = viewer.after(Command::Seek(ms(1_200)));
    assert!(second.is_some() && second != first);
    // A text track takes the viewer's style.
    let white = viewer.after(open("features", 400, true));
    let style = TextStyle {
        colour: SubtitleColour::Yellow,
        ..TextStyle::default()
    };
    let yellow = viewer.after(Command::SetSubtitleStyle(style));
    assert!(white.is_some() && yellow.is_some() && white != yellow);
}

#[test]
fn switching_subtitles_off_clears_them() {
    let mut bench = Bench::subtitled(400);
    assert!(bench.cue().is_some());
    bench.events();
    bench.command(subtitle(None));
    assert!(bench.events().contains(&PlayerEvent::Subtitles));
    assert_eq!(bench.subtitles(), (None, true));
    assert_eq!(bench.subtitles(), (None, false));
}

#[test]
fn a_seek_never_shows_the_old_subtitle() {
    let second = Bench::subtitled(1_200).cue();
    assert!(second.is_some());
    // The picture at a place between two is the one before it.
    for (to, shows, after) in [(1_200, 1_200, second), (900, 880, None)] {
        let mut bench = Bench::subtitled(400);
        let before = bench.cue();
        assert!(before.is_some() && before != after);
        bench.player.command(Command::Seek(ms(to)));
        let mut quiet = 0;
        while quiet < 10 {
            quiet = if bench.turn() { 0 } else { quiet + 1 };
            let cue = bench.cue();
            match bench.look() {
                Some(400) => assert_eq!(cue, before),
                // The new picture can come before its subtitle.
                _ => assert!(cue.is_none() || cue == after, "{to}"),
            }
        }
        assert_eq!((bench.look(), bench.cue()), (Some(shows), after));
    }
}

#[test]
fn stop_and_open_clear_subtitles() {
    let mut bench = Bench::subtitled(400);
    assert!(bench.cue().is_some());
    bench.command(Command::Stop);
    assert_eq!(bench.subtitles(), (None, true));
    bench.command(open("ass", 400, true));
    bench.command(subtitle(Some(1)));
    assert!(bench.cue().is_some());
    // Another film, which has none.
    bench.command(open("mp4", 0, true));
    assert_eq!(bench.look(), Some(0));
    assert_eq!(bench.cue(), None);
}

#[test]
fn an_error_closes_the_subtitles_of_the_film() {
    let mut bench = Bench::subtitled(400);
    assert!(bench.cue().is_some());
    bench.events();
    // The demux thread ends as by a panic, and the video thread drops its pictures before the subtitle thread hears.
    bench.jobs.retain(|job| job.0 != DEMUX);
    bench.step("koma-engine");
    bench.step(VIDEO);
    bench.settle();
    assert!(bench.events().contains(&PlayerEvent::Subtitles));
    assert_eq!((bench.look(), bench.cue()), (Some(400), None));
    bench.command(subtitle(None));
    assert_eq!((bench.look(), bench.cue()), (Some(400), None));
}

#[test]
fn switching_off_with_a_seek_under_way_clears_the_picture_that_is_on() {
    let mut bench = Bench::subtitled(400);
    assert!(bench.cue().is_some());
    // No picture of the new place arrives.
    bench.hang(DEMUX);
    bench.command(Command::Seek(ms(1_200)));
    bench.events();
    bench.command(subtitle(None));
    assert!(bench.events().contains(&PlayerEvent::Subtitles));
    assert_eq!((bench.look(), bench.cue()), (Some(400), None));
}

#[test]
fn a_hung_demux_thread_keeps_the_subtitles() {
    let second = Bench::subtitled(1_200).cue();
    let mut bench = Bench::subtitled(400);
    assert!(second.is_some() && bench.cue() != second);
    bench.hang(DEMUX);
    bench.command(Command::Seek(ms(1_200)));
    // It gets 100 ms, and then the new one reads into a new store.
    bench.play(120);
    assert_eq!((bench.look(), bench.cue()), (Some(1_200), second));
}

#[test]
fn a_subtitle_failure_is_told_and_playback_goes_on() {
    let mut bench = Bench::new();
    bench.command(with_sidecars(&["gone.srt"], 0, false));
    bench.play(100);
    bench.events();
    bench.command(subtitle(Some(2)));
    bench.play(200);
    let events = bench.events();
    let failed = PlayerEvent::TrackFailed {
        id: TrackId(2),
        error: PlaybackError::Source(SourceError::NotFound),
    };
    assert!(events.contains(&failed), "{events:?}");
    assert_eq!(states(&events), []);
    assert_eq!(bench.cue(), None);
}

#[test]
fn a_failure_of_the_last_film_is_ignored() {
    let mut bench = Bench::new();
    bench.command(with_sidecars(&["subs.srt", "gone.srt"], 0, false));
    bench.play(100);
    bench.events();
    // The engine hands the track on. The next film is asked for before the thread has looked at it, so its report
    // comes after the new film, which shows a track with the same id.
    bench.player.command(subtitle(Some(3)));
    bench.step("koma-engine");
    bench.player.command(open("features", 400, true));
    bench.step(SUBTITLES);
    bench.settle();
    let events = bench.events();
    let tracks = PlayerEvent::Tracks {
        video: Some(TrackId(0)),
        audio: Some(TrackId(1)),
        subtitle: Some(TrackId(3)),
    };
    assert!(events.contains(&tracks), "{events:?}");
    let is_failure = |event: &PlayerEvent| matches!(event, PlayerEvent::TrackFailed { .. });
    assert!(!events.iter().any(is_failure), "{events:?}");
    assert!(bench.cue().is_some());
}

#[test]
fn a_crashed_subtitle_thread_is_an_error() {
    let mut bench = Bench::new();
    bench.player.set_subtitle_output((640, 360));
    bench.command(open("ass", 400, true));
    bench.command(subtitle(Some(1)));
    bench.events();
    bench.crash(SUBTITLES);
    let events = bench.events();
    assert_eq!(states(&events), [FAILED]);
    assert!(events.contains(&PlayerEvent::Subtitles));
    // Nobody is left to take the cue off the screen.
    assert_eq!(bench.cue(), None);
    bench.command(Command::Play);
    bench.play(100);
    assert_eq!(bench.states().last(), Some(&Playing));
    // The new thread knows the size of the surface.
    assert_eq!(bench.cue().unwrap().len(), 640 * 360 * 4);
}

#[test]
fn the_output_size_reaches_the_canvas() {
    let mut bench = Bench::new();
    // Before there is a thread it is only kept.
    bench.player.set_subtitle_output((640, 360));
    bench.command(open("ass", 400, true));
    bench.command(subtitle(Some(1)));
    assert_eq!(bench.cue().unwrap().len(), 640 * 360 * 4);
    bench.events();
    bench.player.set_subtitle_output((160, 90));
    bench.settle();
    assert!(bench.events().contains(&PlayerEvent::Subtitles));
    let (cue, fresh) = bench.subtitles();
    assert_eq!((cue.unwrap().len(), fresh), (160 * 90 * 4, true));
    // The same size again, as from a viewer that gives it with each draw, changes nothing.
    bench.events();
    bench.player.set_subtitle_output((160, 90));
    bench.settle();
    assert_eq!(bench.events(), []);
}

#[test]
#[allow(clippy::used_underscore_binding)] // the field is only there to be dropped
fn staged_subtitles_come_once_and_closing_waits_for_their_thread() {
    let gpu = shared_gpu();
    for (staging_device, staged, tracked) in [(None, false, 1), (Some(gpu.device.clone()), true, 2)]
    {
        let video = VideoConfig {
            hardware: None,
            staging_device,
        };
        let mut bench = Bench::on(OneThread::default(), video).unwrap();
        bench.show_subtitle(400);
        assert_eq!(bench.player._closing.gpu.count(), tracked);
        let at = bench.origin + Duration::from_nanos(u64::try_from(bench.now()).unwrap());
        let picture = bench.player.frame_at(at);
        assert!(picture.subtitles.is_some() && picture.fresh_subtitles);
        assert_eq!(picture.staged_subtitles.is_some(), staged);
        drop(picture);
        let picture = bench.player.frame_at(at);
        assert!(picture.subtitles.is_some() && !picture.fresh_subtitles);
        assert!(picture.staged_subtitles.is_none());
    }
}

#[test]
fn a_canvas_of_another_place_is_not_shown_while_the_queue_is_in_use() {
    let mut bench = Bench::subtitled(400);
    assert!(bench.cue().is_some());
    let canvases = bench.player.canvases.clone();
    let look = |bench: &mut Bench| {
        let picture = bench.player.frame_at(bench.origin);
        let cue = picture.subtitles.is_some();
        (cue, picture.fresh_subtitles, picture.busy)
    };
    let held = canvases.hold();
    assert_eq!(look(&mut bench), (true, false, true));
    drop(held);
    // With the thread that draws out of the way, nothing replaces the canvas of the place before.
    bench.hang(SUBTITLES);
    bench.command(Command::Seek(ms(1_200)));
    let held = canvases.hold();
    assert_eq!(look(&mut bench), (false, true, true));
    assert_eq!(look(&mut bench), (false, false, true));
    drop(held);
    assert_eq!(look(&mut bench), (false, false, false));
}

#[test]
fn a_system_without_threads_is_an_error() {
    let mut bench = Bench::new();
    bench.settle();
    lock(&bench.threads.0).is_full = true;
    bench.command(open("mp4", 0, false));
    assert_eq!(bench.states(), [Opening, FAILED]);
    lock(&bench.threads.0).is_full = false;
    bench.command(Command::Play);
    bench.play(100);
    assert_eq!(bench.states(), [Opening, Buffering, Playing]);

    let threads = OneThread::default();
    lock(&threads.0).is_full = true;
    assert!(Bench::on(threads, VideoConfig::default()).is_err());
}

#[test]
fn the_settings_reach_the_sound() {
    let mut bench = Bench::new();
    // Before there is a thread or a device they are only kept.
    bench.command(Command::SetVolume(0));
    bench.command(Command::SetSpeed(Speed::new(2_000).unwrap()));
    bench.command(open("mp4", 0, false));
    assert!(is_silent(&bench.play(400)));
    let position = bench.position().as_millis();
    assert!((780..=800).contains(&position), "{position}");
    bench.command(Command::SetVolume(100));
    assert!(!is_silent(&bench.play(100)));
    let before = bench.position().as_millis();
    bench.command(Command::SetAudioDelay(ms(100)));
    assert_eq!(bench.position().as_millis(), before + 100);
}

#[test]
fn a_paused_device_sleeps_and_wakes() {
    let mut bench = Bench::playing(500);
    bench.command(Command::Pause);
    bench.play(4_900);
    assert!(bench.device.play().is_some());
    bench.play(200);
    assert!(bench.device.play().is_none());
    let before = bench.position().as_millis();
    bench.command(Command::Play);
    assert!(!is_silent(&bench.play(200)));
    let went = bench.position().as_millis() - before;
    assert!((180..=220).contains(&went), "{went}");
}

const LONG: Duration = Duration::from_secs(5);

/// A player with threads of its own, and its events.
fn real(opener: Opener, device: &FakeDevice) -> (Player, mpsc::Receiver<PlayerEvent>) {
    let (tell, events) = mpsc::channel();
    let tell = move |event| {
        // At the end nobody listens any longer.
        let _ = tell.send(event);
    };
    let player = Player::new(opener, Box::new(device.clone()), tell);
    (player.unwrap(), events)
}

#[track_caller]
fn wait_for(events: &mpsc::Receiver<PlayerEvent>, state: PlayerState) {
    let end = Instant::now() + LONG;
    while Instant::now() < end {
        if events.recv_timeout(LONG) == Ok(PlayerEvent::State(state)) {
            return;
        }
    }
    panic!("never {state:?}");
}

/// Asks `done` until it says yes, for threads that answer in their own time.
#[track_caller]
fn wait_until(mut done: impl FnMut() -> bool) {
    let end = Instant::now() + LONG;
    while !done() {
        assert!(Instant::now() < end, "never");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn the_threads_wake_each_other() {
    let device = FakeDevice::new(48_000, 2);
    let (mut player, events) = real(opener(), &device);
    let start = Instant::now();
    player.command(open("mp4", 1_700, false));
    let mut last = None;
    while last != Some(PlayerEvent::State(Ended)) {
        let now = Instant::now();
        assert!(now - start < LONG, "{last:?}");
        // The device asks for sound as time goes by, and the window for pictures.
        let at = i64::try_from((now - start).as_nanos()).unwrap();
        while device.lock().at < at && device.play().is_some() {}
        player.frame_at(now);
        last = events.recv_timeout(Duration::from_millis(5)).ok().or(last);
    }
    assert_eq!(player.shown.media, ms(1_960));
}

#[test]
fn the_subtitle_thread_is_woken_by_the_others() {
    let device = FakeDevice::new(48_000, 2);
    let (mut player, events) = real(opener(), &device);
    player.command(open("ass", 400, true));
    wait_for(&events, Paused);
    player.command(subtitle(Some(1)));
    let mut cues = Vec::new();
    let mut look = |player: &mut Player| {
        let picture = player.frame_at(Instant::now());
        cues.extend(picture.subtitles.map(|canvas| canvas.pixels().to_vec()));
        cues.dedup();
        cues.len()
    };
    // The first cue can take long, as the renderer is made for it.
    wait_until(|| look(&mut player) == 1);
    // The next one is drawn only if the pictures that are taken wake the thread.
    player.command(Command::Play);
    wait_until(|| look(&mut player) == 2);
}

#[test]
fn a_canvas_that_comes_back_wakes_the_subtitle_thread() {
    let device = FakeDevice::new(48_000, 2);
    let (mut player, events) = real(opener(), &device);
    player.command(open("ass", 400, true));
    wait_for(&events, Paused);
    player.command(subtitle(Some(1)));
    wait_until(|| player.frame_at(Instant::now()).subtitles.is_some());
    // What the selection has told is read, so the next one tells that the cue goes.
    while events.try_recv().is_ok() {}
    player.command(subtitle(None));
    wait_until(|| events.try_recv() == Ok(PlayerEvent::Subtitles));
    // The thread rests before the canvas of the screen comes back, which it then frees.
    std::thread::sleep(Duration::from_millis(100));
    wait_until(|| {
        player.frame_at(Instant::now()).subtitles.is_none() && player.canvases.spares() == 0
    });
}

#[test]
fn a_sidecar_read_that_never_returns_holds_nobody_up() {
    let (tell, reads) = mpsc::channel();
    let (hold, gate): (Sender<()>, _) = mpsc::channel();
    let (inner, gate) = (opener(), Mutex::new(gate));
    // The read of the sidecar ends only when the sender is gone, whatever its interrupt says.
    let blocking: Opener = Arc::new(move |location: &VPath, interrupt: Interrupt| {
        if *location == path("subs.srt") {
            tell.send(()).unwrap();
            let _ = lock(&gate).recv();
            return Err(SourceError::Unavailable);
        }
        inner(location, interrupt)
    });
    let device = FakeDevice::new(48_000, 2);
    let (player, events) = real(blocking, &device);
    player.command(with_sidecars(&["subs.srt"], 400, true));
    wait_for(&events, Paused);
    player.command(subtitle(Some(2)));
    assert_eq!(reads.recv_timeout(LONG), Ok(()));
    let start = Instant::now();
    drop(player);
    assert!(start.elapsed() < Duration::from_millis(400));
    drop(hold);
}

#[test]
fn a_command_ends_the_read_of_a_sidecar() {
    let (tell, reads) = mpsc::channel();
    let (inner, tries) = (opener(), AtomicUsize::new(0));
    // The first read of the sidecar returns only with the interrupt of the subtitle thread.
    let blocking: Opener = Arc::new(move |location: &VPath, interrupt: Interrupt| {
        if *location == path("subs.srt") && tries.fetch_add(1, Ordering::Relaxed) == 0 {
            tell.send("started").unwrap();
            while !interrupt.is_triggered() {
                std::thread::sleep(Duration::from_millis(1));
            }
            tell.send("interrupted").unwrap();
            return Err(SourceError::Interrupted);
        }
        inner(location, interrupt)
    });
    let device = FakeDevice::new(48_000, 2);
    let (mut player, events) = real(blocking, &device);
    player.command(with_sidecars(&["subs.srt"], 400, true));
    wait_for(&events, Paused);
    player.command(subtitle(Some(2)));
    assert_eq!(reads.recv_timeout(LONG), Ok("started"));
    player.command(Command::SetSubtitleDelay(ms(0)));
    assert_eq!(reads.recv_timeout(LONG), Ok("interrupted"));
    // The next step reads it again.
    wait_until(|| player.frame_at(Instant::now()).subtitles.is_some());
}

#[test]
fn a_source_that_never_returns_holds_nobody_up() {
    /// Opens the clips, but this name only when the sender is gone, or with the interrupt.
    fn blocking(heeds: bool, gate: mpsc::Receiver<()>) -> Opener {
        let (gate, inner) = (Mutex::new(gate), opener());
        Arc::new(move |location: &VPath, interrupt: Interrupt| {
            if *location == path("blocks") {
                let gate = lock(&gate);
                while gate.recv_timeout(Duration::from_millis(1)) == Err(RecvTimeoutError::Timeout)
                    && !(heeds && interrupt.is_triggered())
                {}
                return Err(SourceError::Interrupted);
            }
            inner(location, interrupt)
        })
    }
    for heeds in [true, false] {
        let (hold, gate): (Sender<()>, _) = mpsc::channel();
        let device = FakeDevice::new(48_000, 2);
        let (player, events) = real(blocking(heeds, gate), &device);
        player.command(open("blocks", 0, false));
        wait_for(&events, Opening);
        player.command(Command::Seek(ms(500)));
        player.command(Command::Stop);
        wait_for(&events, Idle);
        player.command(open("mp4", 0, false));
        wait_for(&events, Playing);
        player.command(open("blocks", 0, false));
        wait_for(&events, Opening);
        let start = Instant::now();
        drop(player);
        // Closing waits 100 ms for a thread that hangs, and no longer.
        assert!(start.elapsed() < Duration::from_millis(400), "{heeds}");
        drop(hold);
    }
}

#[test]
fn closing_waits_a_moment_for_the_threads() {
    let (alive, gone) = mpsc::channel::<()>();
    let start = Instant::now();
    drop(Closing {
        all: gone,
        gpu: GpuExit::default(),
    });
    // Windows ends a wait up to a clock tick early.
    assert!((80..400).contains(&start.elapsed().as_millis()));
    drop(alive);
}

#[test]
fn gpu_exit_waits_for_its_threads_and_times_out() {
    let exit = GpuExit::default();
    exit.enter();
    exit.enter();
    exit.leave();
    let start = Instant::now();
    exit.wait(Duration::from_millis(20));
    assert!(start.elapsed() >= Duration::from_millis(10));

    let worker = exit.clone();
    let leaving = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        worker.leave();
    });
    let start = Instant::now();
    exit.wait(Duration::from_secs(2));
    assert!(start.elapsed() < Duration::from_millis(500));
    leaving.join().unwrap();

    // Leaving an idle tracker must not underflow.
    exit.leave();
    let start = Instant::now();
    exit.wait(Duration::from_secs(2));
    assert!(start.elapsed() < Duration::from_millis(100));
}

#[test]
fn an_engine_that_ends_tells_no_error() {
    let threads = OneThread::default();
    let shared: Arc<dyn Threads> = Arc::new(threads.clone());
    let (tell, events) = mpsc::channel();
    let device = FakeDevice::new(48_000, 2);
    let on_event = Box::new(move |event| tell.send(event).unwrap());
    let now: TimeSource = Arc::new(|| 0);
    let player = Player::start(
        &shared,
        opener(),
        Box::new(device),
        VideoConfig::default(),
        on_event,
        Instant::now(),
        now,
    );
    let starts = mem::take(&mut lock(&threads.0).starts);
    let mut jobs: Vec<_> = starts.into_iter().map(|(_, start)| start()).collect();
    // The engine has not taken a turn, so closing waits its 100 ms; the engine ends at its next turn.
    drop(player.unwrap());
    assert!(jobs.iter_mut().all(|job| job.turn().is_none()));
    drop(jobs);
    assert_eq!(events.try_iter().count(), 0);
}

#[test]
fn a_crash_of_the_engine_is_an_error() {
    let device = FakeDevice::new(48_000, 2);
    let (tell, events) = mpsc::channel();
    let on_event = move |event| {
        // A bug in the code that takes the events ends the engine's thread.
        assert!(event != PlayerEvent::State(Opening), "a bug");
        tell.send(event).unwrap();
    };
    let player = Player::new(opener(), Box::new(device), on_event).unwrap();
    player.command(open("mp4", 0, false));
    wait_for(&events, FAILED);
}

#[test]
fn player_with_video_stages_frames_and_defers_release() {
    let gpu = shared_gpu();
    let device = FakeDevice::new(48_000, 2);
    let (tell, events) = mpsc::channel();
    let config = VideoConfig {
        hardware: None,
        staging_device: Some(gpu.device.clone()),
    };
    let mut player = Player::with_video(opener(), Box::new(device.clone()), config, move |event| {
        let _ = tell.send(event);
    })
    .unwrap();
    assert!(player.defer_release().is_none());

    player.command(open("mp4", 0, true));
    wait_for(&events, Paused);

    // A busy queue brings no picture; the contract is to ask again soon, also while paused.
    let shown = (0..500).find_map(|_| {
        let picture = player.frame_at(Instant::now());
        let shown = (!picture.busy).then(|| {
            (
                picture.frame.is_some(),
                picture.fresh,
                picture.staged.is_some(),
            )
        });
        std::thread::sleep(Duration::from_millis(2));
        shown
    });
    assert_eq!(shown, Some((true, true, true)));

    // Deferring release keeps the shown frame alive even if the player is dropped before completion.
    let frames = Arc::clone(&player.frames);
    let spare_before = frames.spare_len();
    let ticket = player.defer_release().expect("shown frame can be deferred");
    drop(player);
    ticket.complete();
    assert_eq!(
        frames.spare_len(),
        spare_before + 1,
        "the deferred shown frame returns to the spare pool"
    );
}

#[test]
fn a_drawn_surface_is_held_until_the_gpu_is_done() {
    let gpu = shared_gpu();
    let mut bench = Bench::new();
    bench.command(open("mp4", 0, true));
    assert_eq!(bench.look(), Some(0));
    bench.fake_surface();
    let drawn = bench.player.draw_surface((3, 2), &gpu.queue, |surface| {
        assert_eq!(surface.sample_aspect, (3, 2));
        Ok::<(), ()>(())
    });
    assert_eq!(drawn, Some(Ok(())));
    assert_eq!(bench.player.frames.in_flight_len(), 1);
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    assert_eq!(bench.player.frames.in_flight_len(), 0);
}

#[test]
fn a_surface_that_was_not_drawn_is_not_held() {
    let gpu = shared_gpu();
    let mut bench = Bench::new();
    bench.command(open("mp4", 0, true));
    assert_eq!(bench.look(), Some(0));
    bench.fake_surface();
    let drawn = bench.player.draw_surface((1, 1), &gpu.queue, |_| Err(7));
    assert_eq!(drawn, Some(Err(7)));
    assert_eq!(bench.player.frames.in_flight_len(), 0);
}

#[test]
fn a_software_picture_has_no_surface() {
    let gpu = shared_gpu();
    let mut bench = Bench::new();
    let draw = |_: &GpuFrame<'_>| -> Result<(), ()> { panic!("nothing to draw") };
    assert_eq!(bench.player.draw_surface((1, 1), &gpu.queue, draw), None);
    bench.command(open("mp4", 0, true));
    assert_eq!(bench.look(), Some(0));
    assert_eq!(bench.player.draw_surface((1, 1), &gpu.queue, draw), None);
    assert_eq!(bench.player.frames.in_flight_len(), 0);
}
