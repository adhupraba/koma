//! The playback session (UI spec 2.9; step 11 design 4.1): a pure state machine. What the viewer, `koma-open` and the
//! player report goes in, and what has to be done comes out as actions. Time is passed in.
#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::mem;
use std::ops::Range;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use koma_core::{
    Chapter, Command, FileId, ItemKey, MediaTime, PlaybackError, PlayerEvent, PlayerState, SourceId,
};
use koma_platform::{MediaCommand, NowPlaying, PlaybackStatus};
use koma_ui::input::PlayerKey;
use koma_ui::player::{PlayerIntent, PlayerPage, PlayerView, title_lines};
use koma_ui::strings::Strings;

use crate::film::{OpenError, OpenedFilm, PlayTarget};
use crate::media_thread::MediaState;
use crate::open_thread::file_name;
use crate::source_root::SourceRoot;
use crate::store_thread::Change;

/// The key of the toast for a video that cannot be opened or played.
const CANNOT_PLAY: &str = "toast-cannot-play";

/// How far a film plays before its position is saved again.
const SAVE_EVERY: MediaTime = MediaTime::from_nanos(10_000_000_000);
/// How far a film plays on from a seek past the watched mark before it counts as watched. More than the few
/// milliseconds that the engine reports before it ends a copy whose data is missing.
const PLAYED: MediaTime = MediaTime::from_nanos(1_000_000_000);
/// How many reports of another place are taken for older than a seek that the player has not answered.
const OLD_REPORTS: u8 = 4;
/// The titles of a chapter that starts the credits, in any case.
const CREDITS: [&str; 4] = ["credits", "end credits", "closing credits", "ending"];

/// What the owner of the session has to do, in the order given.
pub enum PlaybackAction {
    /// Ask `koma-open` for a film, with the number of the wish.
    OpenFilm(u64, PlayTarget),
    /// No film is wanted from `koma-open` any more.
    CancelOpen,
    /// Make the player if there is none, and give the opener these sources.
    Sources(Vec<(SourceId, Arc<dyn SourceRoot>)>),
    /// Send the player this command.
    Player(Command),
    /// The player takes no more commands: drop it and what it still reports.
    ReplacePlayer,
    /// The pictures that follow are those of a film like this.
    Film {
        /// The coded size of its first picture, zero without one.
        size: (u32, u32),
        /// The shape of one pixel, `(0, 1)` when the file does not say.
        sample_aspect: (u32, u32),
    },
    /// Let go of the pictures of the film.
    ForgetFilm,
    /// Send a change to `koma-store`.
    Change(Change),
    /// Open the player screen over the page.
    ShowPlayer,
    /// Close the player screen. It keeps its look while it slides out.
    HidePlayer,
    /// Tell the system what plays.
    Media(MediaState),
    /// What [`Playback::view`] gives has changed.
    Render,
    /// Draw a video picture.
    Redraw,
    /// Show the text with this key in a toast.
    Toast(&'static str),
}

/// Where the session is with its film.
enum Stage {
    Closed,
    /// `koma-open` prepares the film.
    Opening(PlayerPage),
    /// The player has the film.
    Open(PlayerPage, Watching),
    /// The screen slides out until this time.
    Closing {
        until: Duration,
    },
    /// The program ends.
    Quit,
}

/// How far the film that the player has got, and what was saved of that.
struct Watching {
    /// The key of the position and the file to mark as watched; `None` when nothing is saved.
    saves: Option<(ItemKey, FileId)>,
    /// From here on the film counts as watched.
    mark: Option<MediaTime>,
    position: MediaTime,
    /// `None` when a part does not say how long it is.
    length: Option<MediaTime>,
    /// The position saved last, at first the one that the film starts at; `None` once the film was finished.
    saved: Option<MediaTime>,
    /// The next save is due [`SAVE_EVERY`] after this: the position saved last, the start, or where a seek went.
    from: MediaTime,
    /// A run of skips goes on: what the player reports are places on the way.
    dragging: bool,
    /// A seek went past the mark and playing has not gone on from there: until then the film does not count as watched.
    sought: bool,
    /// Where the last seek or scrub went, until the player reports that place or a state: what it reports before is
    /// older than the seek. The range counts those reports, so that a seek that is never answered cannot hold them
    /// back for good.
    awaits: Option<(MediaTime, Range<u8>)>,
}

impl Watching {
    fn new(film: &OpenedFilm) -> Self {
        let mark = watched_mark(film.length, film.playable.chapters());
        // Another version, or a film with a part gone, can be shorter than the position saved under its key.
        let past = mark.is_some_and(|mark| film.position >= mark);
        let position = if past { MediaTime::ZERO } else { film.position };
        Self {
            saves: film.key.clone().zip(film.last_file),
            mark,
            position,
            length: film.length,
            saved: Some(position),
            from: position,
            dragging: false,
            sought: false,
            awaits: None,
        }
    }

    /// Does what the viewer asked for, when that is something for the player.
    fn obey(&mut self, intent: Option<PlayerIntent>, out: &mut Vec<PlaybackAction>) {
        let Some(intent) = intent else {
            return;
        };
        match intent {
            PlayerIntent::Play => out.push(PlaybackAction::Player(Command::Play)),
            PlayerIntent::Pause => {
                out.push(PlaybackAction::Player(Command::Pause));
                self.save(false, out);
            }
            PlayerIntent::Scrub(to) => {
                self.jump(to);
                self.dragging = true;
                out.push(PlaybackAction::Player(Command::Scrub(to)));
            }
            PlayerIntent::Seek(to) => {
                self.jump(to);
                self.dragging = false;
                out.push(PlaybackAction::Player(Command::Seek(to)));
                self.save(false, out);
            }
        }
    }

    /// Playing is sent to another place, which is not playing up to it.
    fn jump(&mut self, to: MediaTime) {
        let past = |time| self.mark.is_some_and(|mark| time >= mark);
        // A seek from past the mark changes nothing about what was played there before.
        self.sought = past(to) && (self.sought || !past(self.position));
        self.position = to;
        self.from = to;
        self.awaits = Some((to, 0..OLD_REPORTS));
    }

    /// Playing came to this position. The page is told it too, unless it is from before a seek.
    fn moved(&mut self, position: MediaTime, page: &mut PlayerPage, out: &mut Vec<PlaybackAction>) {
        if self.dragging {
            return;
        }
        self.awaits.take_if(|(to, _)| *to == position);
        let older = self.awaits.as_mut();
        if older.is_some_and(|(_, reports)| reports.next().is_some()) {
            return;
        }
        page.position(position);
        self.position = position;
        let played = position.checked_sub(self.from);
        if played.is_some_and(|played| played >= PLAYED) {
            self.sought = false;
        }
        // After the film was finished, the next position before the mark is always saved.
        if self.saved.is_none() || played.is_some_and(|played| played >= SAVE_EVERY) {
            self.save(true, out);
        }
    }

    /// Saves the position unless it is saved already. At or after the mark nothing is saved: with `finish` the film is
    /// marked as watched instead, once, unless a seek brought it there.
    fn save(&mut self, finish: bool, out: &mut Vec<PlaybackAction>) {
        let Some((key, file)) = &self.saves else {
            return;
        };
        if self.mark.is_some_and(|mark| self.position >= mark) {
            if !finish || self.sought {
                return;
            }
            if self.saved.take().is_some() {
                out.push(PlaybackAction::Change(Change::Finish(*file)));
            }
        } else if self.saved != Some(self.position) {
            self.saved = Some(self.position);
            self.from = self.position;
            out.push(PlaybackAction::Change(Change::SavePosition {
                key: key.clone(),
                position: self.position,
            }));
        }
    }

    /// The data of the film ran out. At or after the mark, unless only a seek came there, or without a mark, the film is
    /// watched and nothing is saved after this. Before the mark the data stopped early, as in a copy that is not
    /// complete: this does nothing, and the position is saved like at any other stop.
    fn end(&mut self, out: &mut Vec<PlaybackAction>) {
        if self.sought {
            return;
        }
        if self.mark.is_none_or(|mark| self.position >= mark)
            && let Some((_, file)) = self.saves.take()
            && self.saved.is_some()
        {
            out.push(PlaybackAction::Change(Change::Finish(file)));
        }
    }
}

/// The film on the screen, from the wish for it until the screen has slid out. Each call gives what has to be done.
pub struct Playback {
    /// How long the screen takes to leave.
    slide: Duration,
    stage: Stage,
    /// Of the last wish for a film. Only its answer counts.
    number: u64,
    /// The player was given a film and not told to stop since.
    loaded: bool,
    /// The `Stop`s that the player has not answered yet. Until it has, its reports tell of a film before.
    stops: u32,
    /// What the screen shows, as far as the owner was told.
    shown: Option<PlayerView>,
    /// What the system was told last.
    media: MediaState,
}

impl Playback {
    /// A session without a film. `slide` is how long the screen takes to leave.
    #[must_use]
    pub fn new(slide: Duration) -> Self {
        Self {
            slide,
            stage: Stage::Closed,
            number: 0,
            loaded: false,
            stops: 0,
            shown: None,
            media: MediaState::default(),
        }
    }

    /// Ends the film before, shows the player at once and asks for this one.
    pub fn play(
        &mut self,
        target: PlayTarget,
        strings: &Strings,
        now: Duration,
    ) -> Vec<PlaybackAction> {
        self.step(now, |it, out| {
            it.save(out);
            it.unload(out);
            end_wish(out);
            it.number += 1;
            let (title, line) = title_lines(None, &name(&target), "", strings);
            let mut page = PlayerPage::new(title, line, now);
            page.state(PlayerState::Opening, now);
            it.stage = Stage::Opening(page);
            // Told again also when the new screen looks like the old one.
            it.shown = None;
            out.push(PlaybackAction::ShowPlayer);
            out.push(PlaybackAction::OpenFilm(it.number, target));
        })
    }

    /// An answer of `koma-open`. One to an earlier wish, or to one that was closed, does nothing: what `koma-open` noted
    /// for it was taken back when that wish ended.
    pub fn opened(
        &mut self,
        answer: Result<Box<OpenedFilm>, (u64, OpenError)>,
        strings: &Strings,
        now: Duration,
    ) -> Vec<PlaybackAction> {
        self.step(now, |it, out| {
            let number = answer
                .as_ref()
                .map_or_else(|(number, _)| *number, |film| film.number);
            if number != it.number {
                return;
            }
            match (mem::replace(&mut it.stage, Stage::Closed), answer) {
                (Stage::Opening(page), Ok(film)) => it.open(*film, page, strings, now, out),
                (Stage::Opening(_), Err((_, error))) => {
                    tracing::warn!(?error, "cannot open a video");
                    it.leave(now, out);
                    out.push(PlaybackAction::Toast(CANNOT_PLAY));
                }
                // The film was opened or closed meanwhile.
                (stage, _) => it.stage = stage,
            }
        })
    }

    /// A report of the player.
    pub fn on_player(&mut self, event: PlayerEvent, now: Duration) -> Vec<PlaybackAction> {
        self.step(now, |it, out| it.report(event, now, out))
    }

    /// The viewer leaves the player.
    pub fn close(&mut self, now: Duration) -> Vec<PlaybackAction> {
        self.step(now, |it, out| {
            if matches!(it.stage, Stage::Opening(_) | Stage::Open(..)) {
                it.leave(now, out);
            }
        })
    }

    /// The program ends: an open film pauses and its position is saved. `Stop` is for the owner to send, once the
    /// position is stored. No later call gives anything.
    pub fn quit(&mut self, now: Duration) -> Vec<PlaybackAction> {
        self.step(now, |it, out| {
            if matches!(it.stage, Stage::Open(..)) {
                out.push(PlaybackAction::Player(Command::Pause));
                it.save(out);
            }
            it.stage = Stage::Quit;
        })
    }

    /// A key of the player. While the film opens only play and pause count: there is nothing to skip in yet.
    pub fn key(&mut self, key: PlayerKey, now: Duration) -> Vec<PlaybackAction> {
        self.step(now, |it, out| match (&mut it.stage, key) {
            (Stage::Opening(page), PlayerKey::Toggle) => {
                page.toggle(now);
            }
            (Stage::Open(page, watching), _) => watching.obey(page.key(key, now), out),
            (Stage::Opening(_), PlayerKey::Back10 | PlayerKey::Forward10)
            | (Stage::Closed | Stage::Closing { .. } | Stage::Quit, _) => {}
        })
    }

    /// Play or pause, as the button does.
    pub fn toggle(&mut self, now: Duration) -> Vec<PlaybackAction> {
        self.key(PlayerKey::Toggle, now)
    }

    /// The pointer moved: the controls show.
    pub fn wake(&mut self, now: Duration) -> Vec<PlaybackAction> {
        self.step(now, |it, _| {
            if let Stage::Opening(page) | Stage::Open(page, _) = &mut it.stage {
                page.wake(now);
            }
        })
    }

    /// How long the screen takes to leave from now on, zero with reduced motion.
    pub fn set_slide(&mut self, slide: Duration) {
        self.slide = slide;
    }

    /// A command of the media keys or of the system's media panel. There is nothing yet for `Next` and `Previous` to go
    /// to, and `Raise` and `Quit` are the window's.
    pub fn on_media(&mut self, command: MediaCommand, now: Duration) -> Vec<PlaybackAction> {
        match command {
            MediaCommand::Play | MediaCommand::Pause => {
                let play = matches!(command, MediaCommand::Play);
                // Only a paused film is to play, and only one that plays is to pause.
                if self.view(now).is_some_and(|view| view.paused == play) {
                    self.toggle(now)
                } else {
                    Vec::new()
                }
            }
            MediaCommand::TogglePlayPause => self.toggle(now),
            MediaCommand::Stop => self.close(now),
            MediaCommand::SeekRelative(micros) => {
                let by = micros.saturating_mul(1000);
                self.seek(|from| from.as_nanos().saturating_add(by), now)
            }
            MediaCommand::SeekAbsolute(to) => {
                let to = i64::try_from(to.as_nanos()).unwrap_or(i64::MAX);
                self.seek(|_| to, now)
            }
            MediaCommand::Next
            | MediaCommand::Previous
            | MediaCommand::Raise
            | MediaCommand::Quit => Vec::new(),
        }
    }

    /// Time went by. `held` says that a menu or sheet is open.
    pub fn tick(&mut self, held: bool, now: Duration) -> Vec<PlaybackAction> {
        self.step(now, |it, out| {
            match &mut it.stage {
                // Nothing skips while the film opens, so no seek can be due.
                Stage::Opening(page) => {
                    page.tick(held, now);
                }
                // The seek that ends a run of skips.
                Stage::Open(page, watching) => watching.obey(page.tick(held, now), out),
                Stage::Closed | Stage::Closing { .. } | Stage::Quit => {}
            }
            it.finish_slide(now, out);
        })
    }

    /// When [`tick`](Self::tick) has something to do next.
    #[must_use]
    pub fn next_wake(&self) -> Option<Duration> {
        match &self.stage {
            Stage::Closed | Stage::Quit => None,
            Stage::Opening(page) | Stage::Open(page, _) => page.next_wake(),
            Stage::Closing { until } => Some(*until),
        }
    }

    /// What the player screen draws; `None` without a film. While the screen slides out, and after
    /// [`quit`](Self::quit), it keeps its last look.
    #[must_use]
    pub fn view(&self, now: Duration) -> Option<PlayerView> {
        match &self.stage {
            Stage::Closed => None,
            Stage::Opening(page) | Stage::Open(page, _) => Some(page.view(now)),
            Stage::Closing { .. } | Stage::Quit => self.shown.clone(),
        }
    }

    /// Goes to the time that `to` makes of the position, in nanoseconds, kept inside the film.
    fn seek(&mut self, to: impl FnOnce(MediaTime) -> i64, now: Duration) -> Vec<PlaybackAction> {
        self.step(now, |it, out| {
            if let Stage::Open(page, watching) = &mut it.stage {
                let to = MediaTime::from_nanos(to(watching.position)).max(MediaTime::ZERO);
                // Without a length the engine sets the limit.
                let to = watching.length.map_or(to, |length| to.min(length));
                page.seek(to, now);
                watching.obey(Some(PlayerIntent::Seek(to)), out);
            }
        })
    }

    /// Runs one call and tells when the screen looks different after it, and the system when what plays did.
    fn step(
        &mut self,
        now: Duration,
        act: impl FnOnce(&mut Self, &mut Vec<PlaybackAction>),
    ) -> Vec<PlaybackAction> {
        let mut out = Vec::new();
        if matches!(self.stage, Stage::Quit) {
            return out;
        }
        act(self, &mut out);
        let view = self.view(now);
        let media = self.media_state(view.as_ref());
        if media != self.media {
            self.media = media.clone();
            out.push(PlaybackAction::Media(media));
        }
        if view != self.shown {
            self.shown = view;
            out.push(PlaybackAction::Render);
        }
        out
    }

    /// What the system is to know, with the screen looking like this. Only an open film plays: one that
    /// `koma-open` still prepares, one whose screen slides out and one at the end of the program do not.
    fn media_state(&self, view: Option<&PlayerView>) -> MediaState {
        let (Stage::Open(_, watching), Some(view)) = (&self.stage, view) else {
            return MediaState::default();
        };
        MediaState {
            now: Some(NowPlaying {
                title: Some(view.title.clone()),
                // No line is no artist, not an artist without a name.
                subtitle: (!view.line.is_empty()).then(|| view.line.clone()),
                duration: watching.length.map(duration),
                ..NowPlaying::default()
            }),
            status: if view.paused {
                PlaybackStatus::Paused
            } else {
                PlaybackStatus::Playing
            },
            position: duration(watching.position),
            awake: !view.paused,
        }
    }

    /// Gives the film that was prepared to the player.
    fn open(
        &mut self,
        film: OpenedFilm,
        mut page: PlayerPage,
        strings: &Strings,
        now: Duration,
        out: &mut Vec<PlaybackAction>,
    ) {
        let (title, line) = title_lines(
            film.card.as_ref(),
            &film.file_name,
            &film.source_name,
            strings,
        );
        page.set_texts(title, line);
        page.set_length(film.length);
        let watching = Watching::new(&film);
        page.position(watching.position);
        out.push(PlaybackAction::Sources(film.sources));
        out.push(PlaybackAction::Film {
            size: film.film_size,
            sample_aspect: film.sample_aspect,
        });
        out.push(PlaybackAction::Player(Command::Open {
            playable: film.playable,
            at: watching.position,
            paused: page.view(now).paused,
        }));
        self.loaded = true;
        self.stage = Stage::Open(page, watching);
    }

    fn report(&mut self, event: PlayerEvent, now: Duration, out: &mut Vec<PlaybackAction>) {
        // `Failed` is never held back: the engine may have crashed, and then no answer to a `Stop` would come.
        if event == PlayerEvent::State(PlayerState::Error(PlaybackError::Failed)) {
            tracing::warn!("the player failed");
            self.stops = 0;
            self.loaded = false;
            out.push(PlaybackAction::ReplacePlayer);
            if matches!(self.stage, Stage::Open(..)) {
                self.leave(now, out);
                out.push(PlaybackAction::Toast(CANNOT_PLAY));
            }
            return;
        }
        if let Some(left) = self.stops.checked_sub(1) {
            if event == PlayerEvent::State(PlayerState::Idle) {
                self.stops = left;
            }
            return;
        }
        let Stage::Open(page, watching) = &mut self.stage else {
            return;
        };
        match event {
            PlayerEvent::State(state) => {
                out.push(PlaybackAction::Redraw);
                watching.awaits = None;
                match state {
                    PlayerState::Ended => {
                        watching.end(out);
                        self.leave(now, out);
                    }
                    PlayerState::Error(error) => {
                        tracing::warn!(?error, "cannot play a video");
                        self.leave(now, out);
                        out.push(PlaybackAction::Toast(CANNOT_PLAY));
                    }
                    _ => page.state(state, now),
                }
            }
            PlayerEvent::Position(position) => watching.moved(position, page, out),
            PlayerEvent::Picture | PlayerEvent::Subtitles => out.push(PlaybackAction::Redraw),
            _ => {}
        }
    }

    /// Closes the screen. The film pauses at once and is let go when the screen has slid out.
    fn leave(&mut self, now: Duration, out: &mut Vec<PlaybackAction>) {
        if self.loaded {
            out.push(PlaybackAction::Player(Command::Pause));
        }
        // Before the change that ends playback: `koma-store` reads the keys of a finished file when it comes to it.
        self.save(out);
        end_wish(out);
        out.push(PlaybackAction::HidePlayer);
        self.stage = Stage::Closing {
            until: now + self.slide,
        };
        self.finish_slide(now, out);
    }

    /// Saves where an open film is.
    fn save(&mut self, out: &mut Vec<PlaybackAction>) {
        if let Stage::Open(_, watching) = &mut self.stage {
            watching.save(true, out);
        }
    }

    fn finish_slide(&mut self, now: Duration, out: &mut Vec<PlaybackAction>) {
        if matches!(self.stage, Stage::Closing { until } if now >= until) {
            self.unload(out);
            self.stage = Stage::Closed;
        }
    }

    /// Lets go of the film that the player has.
    fn unload(&mut self, out: &mut Vec<PlaybackAction>) {
        if mem::take(&mut self.loaded) {
            out.push(PlaybackAction::Player(Command::Stop));
            self.stops += 1;
        }
        out.push(PlaybackAction::ForgetFilm);
    }
}

/// A time of a film, which is never before its start.
fn duration(time: MediaTime) -> Duration {
    Duration::from_nanos(u64::try_from(time.as_nanos()).unwrap_or_default())
}

/// From where on a film counts as watched (D10 of the plan): the last chapter in its second half that is named for the
/// credits, else nine tenths of its length. Without a length only the end counts.
fn watched_mark(length: Option<MediaTime>, chapters: &[Chapter]) -> Option<MediaTime> {
    let length = length?.as_nanos();
    let credits = chapters.iter().rev().find(|chapter| {
        let title = chapter.title.as_deref().map(str::trim);
        let named =
            title.is_some_and(|title| CREDITS.iter().any(|name| title.eq_ignore_ascii_case(name)));
        named && chapter.start.as_nanos() >= length / 2
    });
    let usual = MediaTime::from_nanos(length / 10 * 9);
    Some(credits.map_or(usual, |chapter| chapter.start))
}

/// Takes the last wish back. The order matters: either `koma-open` noted its film before the cancel, and the change
/// that follows undoes it, or it sees the cancel and undoes it itself.
fn end_wish(out: &mut Vec<PlaybackAction>) {
    out.push(PlaybackAction::CancelOpen);
    let (answer, _) = mpsc::channel();
    out.push(PlaybackAction::Change(Change::Play { item: None, answer }));
}

/// The file name of what is to be played.
fn name(target: &PlayTarget) -> Cow<'_, str> {
    match target {
        PlayTarget::Video { path, .. } => Cow::Borrowed(file_name(path)),
        PlayTarget::File(file) => file.file_name().unwrap_or_default().to_string_lossy(),
    }
}

#[cfg(test)]
mod tests;
