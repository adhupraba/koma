//! All decisions of the engine. Inputs go in with the time, and actions come out; nothing here waits, reads a clock or knows a thread.

mod film;
mod lanes;
mod output;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use koma_audio::{OutputError, Position};
use koma_core::{
    Command, MediaTime, Playable, PlaybackError, PlayerEvent, PlayerState, Speed, TextStyle,
    TrackId, TrackKind, gain,
};

use self::film::{Film, Phase, Scrub};
use self::lanes::Lanes;
pub(crate) use self::lanes::{Lane, Level};
use self::output::Output;
use crate::clock::SystemClock;

const SECOND: i64 = 1_000_000_000;

/// How often the position is told.
const REPORT: i64 = SECOND / 4;

/// How long the demux thread may take to notice a [`Go`] (ADR-0031). A thread that takes longer hangs in a call of the system.
const ANSWER: i64 = SECOND / 10;

/// A device that works this long has not failed at once.
const STEADY: i64 = SECOND;

/// How often in a row a device may fail at once. Trying on would never end.
const TRIES: u8 = 3;

/// How often to look whether the last sound has been heard.
const LAST: i64 = SECOND / 100;

/// The instant of an input, in nanoseconds of the player's clock, and what the sound clock says then.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Now {
    pub(crate) at: i64,
    /// What is heard.
    pub(crate) heard: Option<Position>,
    /// Whether everything written has been heard and nothing follows.
    pub(crate) finished: bool,
}

/// What follows the end of the data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Then {
    /// Nothing: the film is over.
    Finish,
    /// The film goes on at this time, after a part that ended early.
    Continue(MediaTime),
    /// The source failed there.
    Fail(PlaybackError),
}

/// What happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Input {
    /// What the viewer wants.
    Command(Command),
    /// The demux thread has the last [`Go`]. A new thread says so once it has opened the file, because that can take long.
    Taken { epoch: u32 },
    /// The demux thread has read all there is.
    Read {
        epoch: u32,
        /// The end of the data, in Playable time.
        until: MediaTime,
        then: Then,
    },
    /// A decoder thread's report.
    Level {
        epoch: u32,
        lane: Lane,
        level: Level,
    },
    /// The device of this request has opened or is awake again, or cannot be opened.
    Output {
        device: u32,
        result: Result<(), OutputError>,
    },
    /// The device of this request is gone.
    OutputLost { device: u32 },
    /// The subtitle track of the open film cannot be shown.
    #[cfg_attr(not(test), expect(dead_code, reason = "used from plan task 11"))]
    SubtitleFailed { id: TrackId, error: PlaybackError },
    /// A thread crashed.
    Crashed,
    /// The [`Core::deadline`] has come.
    Tick,
}

/// Where the demux thread and the decoders go on, and with which tracks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Go {
    pub(crate) epoch: u32,
    /// Playable time.
    pub(crate) to: MediaTime,
    /// Exactly there, or at the keyframe before it.
    pub(crate) exact: bool,
    pub(crate) video: Option<TrackId>,
    pub(crate) audio: Option<TrackId>,
}

/// What the engine has to do.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    /// Start a new demux thread for this film. The old one ends by itself.
    Replace(Arc<Playable>),
    Go(Go),
    /// End everything that plays and close the device.
    Halt,
    /// Open the default device. The number tells its answers from those of an older request.
    OpenOutput(u32),
    Suspend,
    Resume,
    /// Let the sound run, or hold it.
    Run(bool),
    Speed(Speed),
    Gain(f32),
    Delay(MediaTime),
    /// The subtitle track to show, or none.
    Subtitle(Option<TrackId>),
    /// How much later than their times the subtitles show.
    SubtitleDelay(MediaTime),
    /// The style of subtitles that have none of their own.
    SubtitleStyle(TextStyle),
    /// The clock that counts; `None` for the sound's.
    Clock(Option<SystemClock>),
    Tell(PlayerEvent),
}

/// The state machine. The public state is never set: it follows from a few facts.
pub(crate) struct Core {
    speed: Speed,
    volume: u8,
    boost: u16,
    delay: MediaTime,
    subtitle_delay: MediaTime,
    style: TextStyle,
    epoch: u32,
    film: Option<Film>,
    output: Output,
    /// The number of the last request for a device.
    device: u32,
    /// The system clock while it counts.
    clock: Option<SystemClock>,
    running: bool,
    /// The state told last.
    told: PlayerState,
    /// Whether the viewer thinks that there is a sound device.
    available: bool,
    /// When to tell the next position.
    report_at: i64,
    /// Since when nobody has needed the sound device.
    idle: Option<i64>,
    /// When the device answered last.
    answered_at: i64,
    /// How often in a row it has failed at once.
    failures: u8,
    /// The first epoch of the demux thread while it has not answered yet.
    new_since: Option<u32>,
    /// When the demux thread should have taken the last [`Go`].
    taken_by: Option<i64>,
    /// When to look whether the end is heard.
    end_at: Option<i64>,
}

impl Core {
    pub(crate) fn new() -> Self {
        Self {
            speed: Speed::NORMAL,
            volume: 100,
            boost: 0,
            delay: MediaTime::ZERO,
            subtitle_delay: MediaTime::ZERO,
            style: TextStyle::default(),
            epoch: 0,
            film: None,
            output: Output::Closed,
            device: 0,
            clock: None,
            running: false,
            told: PlayerState::Idle,
            available: true,
            report_at: 0,
            idle: None,
            answered_at: 0,
            failures: 0,
            new_since: None,
            taken_by: None,
            end_at: None,
        }
    }

    /// Takes in what happened at `now` and adds what has to be done to `out`.
    pub(crate) fn handle(&mut self, now: &Now, input: Input, out: &mut Vec<Action>) {
        let mut film = self.film.take();
        match input {
            Input::Command(Command::Open {
                playable,
                at,
                paused,
            }) => film = Some(self.open(now, playable, at, paused, out)),
            Input::Command(Command::Stop) => {
                if film.take().is_some() {
                    self.stop(now, out);
                }
            }
            input => {
                if let Input::Command(command) = &input {
                    self.set(now, command, out);
                }
                if let Some(film) = &mut film {
                    self.update(now, film, input, out);
                }
            }
        }
        if let Some(film) = &mut film {
            self.conclude(now, film, out);
        }
        self.film = film;
    }

    /// When to send the next [`Input::Tick`].
    pub(crate) fn deadline(&self) -> Option<i64> {
        let report = self.running.then_some(self.report_at);
        let device = [self.output.answer_by(), self.output.suspend_at(self.idle)];
        let others = [report, self.taken_by, self.end_at];
        device.into_iter().chain(others).flatten().min()
    }

    /// The settings, which hold from film to film.
    fn set(&mut self, now: &Now, command: &Command, out: &mut Vec<Action>) {
        match *command {
            Command::SetSpeed(speed) => {
                self.speed = speed;
                out.push(Action::Speed(speed));
                if let Some(clock) = &mut self.clock {
                    clock.set_speed(now.at, speed);
                    out.push(Action::Clock(Some(*clock)));
                }
            }
            Command::SetVolume(volume) => {
                self.volume = volume;
                out.push(self.gain());
            }
            Command::SetBoost(boost) => {
                self.boost = boost;
                out.push(self.gain());
            }
            Command::SetAudioDelay(delay) => {
                self.delay = delay;
                out.push(Action::Delay(delay));
            }
            Command::SetSubtitleDelay(delay) => {
                self.subtitle_delay = delay;
                out.push(Action::SubtitleDelay(delay));
            }
            Command::SetSubtitleStyle(style) => {
                self.style = style;
                out.push(Action::SubtitleStyle(style));
            }
            _ => {}
        }
    }

    fn open(
        &mut self,
        now: &Now,
        playable: Playable,
        at: MediaTime,
        paused: bool,
        out: &mut Vec<Action>,
    ) -> Film {
        if self.output == (Output::Failed { asked: false }) {
            // A new film waits for the sound again.
            self.output = Output::Closed;
        }
        let mut film = Film::new(playable, paused);
        out.push(film.tracks());
        let at = film.limit(at);
        self.begin(now, &mut film, at, true, out);
        film
    }

    fn stop(&mut self, now: &Now, out: &mut Vec<Action>) {
        self.halt(out);
        self.run(now, false, out);
        self.idle = None;
        self.end_at = None;
        self.tell(PlayerState::Idle, out);
    }

    /// Takes in what concerns the open film.
    fn update(&mut self, now: &Now, film: &mut Film, input: Input, out: &mut Vec<Action>) {
        match input {
            Input::Command(command) => self.command(now, film, &command, out),
            Input::Taken { epoch } => self.taken(now, epoch),
            Input::Read { epoch, until, then } => {
                if epoch == self.epoch {
                    film.read = Some((until, then));
                }
            }
            Input::Level { epoch, lane, level } => {
                if epoch == self.epoch {
                    self.level(now, film, lane, level, out);
                }
            }
            Input::Output { device, result } => {
                if device == self.device && self.output.is_asked() {
                    match result {
                        Ok(()) => self.answered(now, film, out),
                        Err(_) => self.lose_sound(film, false, out),
                    }
                }
            }
            Input::OutputLost { device } => {
                if device == self.device {
                    self.lost(now, film, out);
                }
            }
            // A report about the track shown before can still come.
            Input::SubtitleFailed { id, error } => {
                if film.subtitle == Some(id) {
                    film.track_failed(id, error, out);
                }
            }
            Input::Crashed => {
                film.fail(self.position(now, film), PlaybackError::Failed);
                self.halt(out);
            }
            Input::Tick => self.tick(now, film, out),
        }
    }

    fn command(&mut self, now: &Now, film: &mut Film, command: &Command, out: &mut Vec<Action>) {
        match *command {
            Command::Play => {
                film.paused = false;
                if film.error.is_some() {
                    self.begin(now, film, film.target, false, out);
                } else if film.phase == Phase::Ended {
                    self.go(now, film, MediaTime::ZERO, out);
                } else if film.audio.is_some() {
                    self.output.wake(now.at, &mut self.device, out);
                }
            }
            Command::Pause => film.paused = true,
            Command::Seek(to) => {
                film.scrub = None;
                self.begin(now, film, film.limit(to), false, out);
            }
            Command::Scrub(to) => self.scrub(now, film, film.limit(to), out),
            Command::SelectTrack { kind, id } => {
                let position = self.position(now, film);
                if film.select(kind, id) {
                    out.push(film.tracks());
                    if kind == TrackKind::Subtitle {
                        // The demux thread reads every subtitle track, so nothing has to seek.
                        out.push(Action::Subtitle(film.subtitle));
                    } else if film.scrub.is_none() {
                        // While the viewer drags, the seek that follows uses the track.
                        self.begin(now, film, position, false, out);
                    }
                }
            }
            _ => {}
        }
    }

    /// Goes exactly to `to`; for a new film, and after an error, with a fresh demux thread.
    fn begin(
        &mut self,
        now: &Now,
        film: &mut Film,
        to: MediaTime,
        new: bool,
        out: &mut Vec<Action>,
    ) {
        if film.video.or(film.audio).is_none() {
            film.fail(to, PlaybackError::NothingToPlay);
            self.halt(out);
            return;
        }
        if film.error.take().is_some() || new {
            self.replace(film, out);
            out.push(Action::Speed(self.speed));
        }
        self.go(now, film, to, out);
    }

    /// Shows a picture near `to`. Until it is there, only the newest place waits.
    fn scrub(&mut self, now: &Now, film: &mut Film, to: MediaTime, out: &mut Vec<Action>) {
        if film.error.is_some() {
            return;
        }
        if film.phase == Phase::Ended {
            film.phase = Phase::Arrived;
        }
        let waits = film.video.is_some() && film.is_waiting();
        let next = waits.then_some(to);
        film.scrub = Some(Scrub { next });
        if film.video.is_none() {
            self.run(now, false, out);
            self.stand_at(film, to, out);
        } else if !waits {
            self.go(now, film, to, out);
        }
    }

    /// Starts a new demux thread. It reads into a new subtitle store, so the subtitle thread gets everything again.
    fn replace(&mut self, film: &Film, out: &mut Vec<Action>) {
        out.extend([
            Action::Replace(film.playable.clone()),
            Action::SubtitleDelay(self.subtitle_delay),
            Action::SubtitleStyle(self.style),
            Action::Subtitle(film.subtitle),
        ]);
        self.new_since = Some(self.epoch + 1);
        self.taken_by = None;
    }

    /// Begins a new epoch at `to`: exactly there, or near it while the viewer drags.
    fn go(&mut self, now: &Now, film: &mut Film, to: MediaTime, out: &mut Vec<Action>) {
        self.go_asking(now, film, to, true, out);
    }

    /// Like [`go`](Self::go). `ask`: ask for a device that has failed again, as every seek does.
    fn go_asking(
        &mut self,
        now: &Now,
        film: &mut Film,
        to: MediaTime,
        ask: bool,
        out: &mut Vec<Action>,
    ) {
        // First of all the old sound stops.
        self.run(now, false, out);
        let exact = film.scrub.is_none();
        if ask && exact && film.audio.is_some() {
            self.output.wake(now.at, &mut self.device, out);
        }
        let silent = !exact || self.output.has_failed();
        // Without a picture the sound is still read, to find the end.
        let audio = film
            .audio
            .filter(|_| !silent || exact && !film.has_picture());
        film.reads_sound = audio.is_some();
        film.restart(Lanes::new(
            film.video.is_some(),
            film.audio.is_some() && !silent,
        ));
        self.epoch += 1;
        out.push(Action::Go(Go {
            epoch: self.epoch,
            to,
            exact,
            video: film.video,
            audio,
        }));
        // A thread that hangs does not get more time by the next place. A new one opens the file, which can take long, and another would not be
        // faster.
        if self.new_since.is_none() {
            self.taken_by.get_or_insert(now.at.saturating_add(ANSWER));
        }
        self.stand_at(film, to, out);
    }

    /// The position is `to` until something runs.
    fn stand_at(&mut self, film: &mut Film, to: MediaTime, out: &mut Vec<Action>) {
        film.target = to;
        let silent = !self.sound_counts(film);
        self.clock = silent.then(|| SystemClock::new(self.epoch, film.target, self.speed));
        out.push(Action::Clock(self.clock));
        out.push(film.tell(to));
    }

    fn level(
        &mut self,
        now: &Now,
        film: &mut Film,
        lane: Lane,
        level: Level,
        out: &mut Vec<Action>,
    ) {
        film.level(lane, level, out);
        // While the viewer drags, the sound is off in any case.
        if let Level::Broken(error) = level
            && film.lanes.are_off()
            && film.scrub.is_none()
        {
            let position = self.position(now, film);
            if !film.has_sound() {
                film.fail(position, error);
            } else if !film.reads_sound {
                // Only the device is missing, and the sound leads to the end.
                self.go(now, film, position, out);
            }
        }
    }

    fn taken(&mut self, now: &Now, epoch: u32) {
        if self.new_since.is_some_and(|first| epoch < first) {
            // The thread before.
            return;
        }
        // With an older `Go` in hand it is alive, and gets the time again for the newest.
        let waits = self.new_since.take().is_some() || self.taken_by.is_some();
        self.taken_by = (waits && epoch != self.epoch).then(|| now.at.saturating_add(ANSWER));
    }

    /// The device has opened or woken up.
    fn answered(&mut self, now: &Now, film: &mut Film, out: &mut Vec<Action>) {
        let back = self.output.has_failed();
        let position = self.position(now, film);
        self.output = Output::Awake;
        self.answered_at = now.at;
        // It may be a new one, with a clock of its own.
        out.extend([self.gain(), Action::Delay(self.delay)]);
        self.tell_available(true, out);
        if back && film.is_live() && film.audio.is_some() {
            self.go(now, film, position, out);
        } else if self.sound_counts(film) {
            self.clock = None;
            out.push(Action::Clock(None));
        }
    }

    /// Goes on without a device. `asked`: it may still answer.
    fn lose_sound(&mut self, film: &mut Film, asked: bool, out: &mut Vec<Action>) {
        film.lanes.drop_sound();
        self.tell_available(false, out);
        self.output = Output::Failed { asked };
    }

    /// The device is gone: usually the system already has another one.
    fn lost(&mut self, now: &Now, film: &mut Film, out: &mut Vec<Action>) {
        let worked = self.output.has_answered();
        if !worked && !self.output.is_asked() {
            return;
        }
        let steady = worked && now.at.saturating_sub(self.answered_at) >= STEADY;
        self.failures = if steady { 0 } else { self.failures + 1 };
        if self.failures >= TRIES {
            self.failures = 0;
            let position = self.position(now, film);
            self.lose_sound(film, false, out);
            // Otherwise the demux thread fills the sound's queue for nobody, and then waits for it.
            if film.is_live() {
                self.go_asking(now, film, position, false, out);
            }
            return;
        }
        let position = self.position(now, film);
        self.output = Output::Closed;
        if film.is_live() && film.lanes.has_sound() {
            self.go(now, film, position, out);
        }
    }

    /// Ends all threads' work.
    fn halt(&mut self, out: &mut Vec<Action>) {
        self.output = Output::Closed;
        self.clock = None;
        self.taken_by = None;
        out.push(Action::Halt);
    }

    /// Looks after threads that do not answer.
    fn tick(&mut self, now: &Now, film: &mut Film, out: &mut Vec<Action>) {
        let is_over = |by: Option<i64>| by.is_some_and(|by| by <= now.at);
        let mute = is_over(self.output.answer_by());
        if mute {
            self.lose_sound(film, true, out);
        }
        let hangs = is_over(self.taken_by);
        if hangs {
            self.replace(film, out);
        }
        // A sound thread that hangs would hold up the others, so they go on without it.
        if film.error.is_none() && hangs || film.is_live() && mute {
            self.go(now, film, self.position(now, film), out);
        }
    }

    /// Draws the conclusions from the facts.
    fn conclude(&mut self, now: &Now, film: &mut Film, out: &mut Vec<Action>) {
        film.arrive();
        if !film.is_waiting()
            && let Some(to) = film.scrub.as_mut().and_then(|scrub| scrub.next.take())
        {
            self.go(now, film, to, out);
        }
        self.pick_clock(now, film, out);
        self.finish(now, film, out);
        let state = film.state(self.output == Output::Awake);
        let stops = self.running && state != PlayerState::Playing;
        self.run(now, state == PlayerState::Playing, out);
        if stops || self.running && now.at >= self.report_at {
            self.report_at = now.at.saturating_add(REPORT);
            out.push(film.tell(self.position(now, film)));
        }
        self.tell(state, out);
        self.rest(now, state, out);
        self.end_at = self.end_at(now, film);
    }

    /// Goes over to the system clock when the sound is gone.
    fn pick_clock(&mut self, now: &Now, film: &Film, out: &mut Vec<Action>) {
        if film.error.is_none() && self.clock.is_none() && !self.sound_counts(film) {
            let mut clock = SystemClock::new(self.epoch, self.position(now, film), self.speed);
            clock.run(now.at, self.running);
            self.clock = Some(clock);
            out.push(Action::Clock(self.clock));
        }
    }

    /// Does what follows the end of the data once it has been heard and seen.
    fn finish(&mut self, now: &Now, film: &mut Film, out: &mut Vec<Action>) {
        let Some((until, then)) = film.end().filter(|_| film.is_live()) else {
            return;
        };
        let heard = self.running && film.lanes.have_ended() && self.has_heard(now, until);
        match then {
            // Nothing will come.
            Then::Fail(error) if heard || film.is_waiting() => {
                film.fail(self.position(now, film), error);
            }
            Then::Finish if heard => film.phase = Phase::Ended,
            Then::Continue(to) if heard => self.go(now, film, to, out),
            _ => {}
        }
    }

    /// Whether the clock has reached the end of the data, at `until`.
    fn has_heard(&self, now: &Now, until: MediaTime) -> bool {
        match self.clock {
            Some(clock) => clock.position(now.at).media >= until,
            None => now.finished && now.heard.is_some_and(|heard| heard.epoch == self.epoch),
        }
    }

    /// When to look again whether the end is heard.
    fn end_at(&self, now: &Now, film: &Film) -> Option<i64> {
        let (until, _) = film
            .end()
            .filter(|_| self.running && film.lanes.have_ended())?;
        let left = until
            .as_nanos()
            .saturating_sub(self.position(now, film).as_nanos());
        let left = left.clamp(0, SECOND) * 1_000 / i64::from(self.speed.thousandths());
        Some(now.at.saturating_add(left.max(LAST)))
    }

    /// Suspends a device that nobody needs. While playback waits for data it stays awake, because nothing would wake it then.
    fn rest(&mut self, now: &Now, state: PlayerState, out: &mut Vec<Action>) {
        let idle = matches!(
            state,
            PlayerState::Paused | PlayerState::Ended | PlayerState::Error(_)
        );
        self.idle = idle.then(|| self.idle.unwrap_or(now.at));
        let suspend_at = self.output.suspend_at(self.idle);
        if suspend_at.is_some_and(|at| at <= now.at) {
            self.output = Output::Suspended;
            out.push(Action::Suspend);
        }
    }

    fn run(&mut self, now: &Now, running: bool, out: &mut Vec<Action>) {
        if running == self.running {
            return;
        }
        self.running = running;
        self.report_at = now.at.saturating_add(REPORT);
        out.push(Action::Run(running));
        if let Some(clock) = &mut self.clock {
            clock.run(now.at, running);
            out.push(Action::Clock(Some(*clock)));
        }
    }

    fn tell(&mut self, state: PlayerState, out: &mut Vec<Action>) {
        if state != self.told {
            self.told = state;
            out.push(Action::Tell(PlayerEvent::State(state)));
        }
    }

    fn tell_available(&mut self, available: bool, out: &mut Vec<Action>) {
        if available != self.available {
            self.available = available;
            out.push(Action::Tell(PlayerEvent::SoundOutput { available }));
        }
    }

    /// Whether the sound is the clock.
    fn sound_counts(&self, film: &Film) -> bool {
        film.lanes.has_sound() && self.output.has_answered()
    }

    /// The Playable time that is heard and seen. Until the clock has reached the epoch, it is where the epoch began. It can lie beyond the duration,
    /// because the length a file claims can be wrong.
    fn position(&self, now: &Now, film: &Film) -> MediaTime {
        let clock = self.clock.map(|clock| clock.position(now.at)).or(now.heard);
        let clock = clock
            .filter(|clock| clock.epoch == self.epoch)
            .filter(|_| film.error.is_none() && film.scrub.is_none());
        clock
            .map_or(film.target, |clock| clock.media)
            .max(MediaTime::ZERO)
    }

    fn gain(&self) -> Action {
        Action::Gain(gain(self.volume, self.boost))
    }
}
