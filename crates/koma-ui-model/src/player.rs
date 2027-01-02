//! The view-model of the player screen (UI spec §2.9): what the viewer asked for, when the controls and the spinner
//! show, and how repeated skips turn into one seek. Time is passed in.
#![forbid(unsafe_code)]

use std::fmt;
use std::time::Duration;

use koma_core::{Card, CardKind, MediaTime, PlayerState};

use crate::input::PlayerKey;
use crate::names::on_one_line;
use crate::strings::Strings;

/// The focus id of the back button.
pub const BACK_NODE: &str = "player/back";
/// The focus id of play/pause, which has the focus when the player opens.
pub const PLAY_NODE: &str = "player/play";
/// How long the controls stay without input.
pub const IDLE: Duration = Duration::from_secs(3);
/// How long a skip waits for another one.
pub const SKIP_REST: Duration = Duration::from_millis(300);
/// How long the player may wait before it shows that it does.
const BUSY_AFTER: Duration = Duration::from_millis(500);
/// How far one skip goes.
const STEP: MediaTime = MediaTime::from_nanos(10_000_000_000);

/// What the viewer asks the player to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerIntent {
    /// Go on.
    Play,
    /// Pause.
    Pause,
    /// Show the picture near this time: another skip may follow.
    Scrub(MediaTime),
    /// Go to this time exactly.
    Seek(MediaTime),
}

/// What the player screen draws besides the video. Its `Debug` leaves the texts out (ADR-0028).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PlayerView {
    /// The title.
    pub title: String,
    /// The line below it.
    pub line: String,
    /// The viewer paused: the button offers to play.
    pub paused: bool,
    /// The controls and window buttons show.
    pub controls: bool,
    /// The spinner takes the place of play/pause.
    pub busy: bool,
}

impl fmt::Debug for PlayerView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayerView")
            .field("paused", &self.paused)
            .field("controls", &self.controls)
            .field("busy", &self.busy)
            .finish_non_exhaustive()
    }
}

/// A run of skips that may go on.
#[derive(Clone, Copy)]
struct Skip {
    target: MediaTime,
    /// When the run is over.
    until: Duration,
    /// A later press only scrubbed, so the exact seek is still due.
    scrubbed: bool,
}

/// What the player waits for.
#[derive(Clone, Copy)]
enum Wait {
    Nothing,
    /// The spinner shows from this time on.
    Short(Duration),
    Long,
}

impl Wait {
    fn shows(self, now: Duration) -> bool {
        match self {
            Wait::Nothing => false,
            Wait::Short(due) => now >= due,
            Wait::Long => true,
        }
    }
}

/// The player screen of one film. The owner calls [`tick`](Self::tick) at [`next_wake`](Self::next_wake).
pub struct PlayerPage {
    title: String,
    line: String,
    paused: bool,
    length: Option<MediaTime>,
    position: MediaTime,
    skip: Option<Skip>,
    /// When the controls hide; `None` once they did.
    hide_at: Option<Duration>,
    wait: Wait,
}

impl PlayerPage {
    /// A film that is to play, with its texts.
    #[must_use]
    pub fn new(title: String, line: String, now: Duration) -> Self {
        Self {
            title,
            line,
            paused: false,
            length: None,
            position: MediaTime::ZERO,
            skip: None,
            hide_at: Some(now + IDLE),
            wait: Wait::Nothing,
        }
    }

    /// Other texts, once the film's card is known. All else of the page stays.
    pub fn set_texts(&mut self, title: String, line: String) {
        self.title = title;
        self.line = line;
    }

    /// The length when it is known; skipping stops there.
    pub fn set_length(&mut self, length: Option<MediaTime>) {
        self.length = length;
    }

    /// The player does something else now. What the viewer asked for stays.
    pub fn state(&mut self, state: PlayerState, now: Duration) {
        use PlayerState::{Buffering, Opening, Seeking};
        if matches!(state, Opening | Buffering | Seeking) {
            if matches!(self.wait, Wait::Nothing) {
                self.wait = Wait::Short(now + BUSY_AFTER);
            }
        } else {
            // After the spinner the controls stay for a while, as after an input.
            if self.wait.shows(now) {
                self.wake(now);
            }
            self.wait = Wait::Nothing;
        }
    }

    /// The time that plays now. While skips run it is the time they left, which says nothing.
    pub fn position(&mut self, position: MediaTime) {
        if self.skip.is_none() {
            self.position = position;
        }
    }

    /// The viewer went to this time by another way than a skip, which ends a run of skips.
    pub fn seek(&mut self, to: MediaTime, now: Duration) {
        self.wake(now);
        self.skip = None;
        self.position = to;
    }

    /// A key of the player was pressed.
    pub fn key(&mut self, key: PlayerKey, now: Duration) -> Option<PlayerIntent> {
        match key {
            PlayerKey::Toggle => Some(self.toggle(now)),
            PlayerKey::Back10 => Some(self.skip(false, now)),
            PlayerKey::Forward10 => Some(self.skip(true, now)),
        }
    }

    /// Play or pause.
    pub fn toggle(&mut self, now: Duration) -> PlayerIntent {
        self.wake(now);
        self.paused = !self.paused;
        if self.paused {
            PlayerIntent::Pause
        } else {
            PlayerIntent::Play
        }
    }

    /// The pointer moved, or a key or button was used.
    pub fn wake(&mut self, now: Duration) {
        self.hide_at = Some(now + IDLE);
    }

    /// Time went by. `held` says that a menu or sheet is open, which keeps the controls.
    pub fn tick(&mut self, held: bool, now: Duration) -> Option<PlayerIntent> {
        if held {
            self.wake(now);
        } else {
            self.hide_at = self.hide_at.filter(|at| now < *at);
        }
        if self.wait.shows(now) {
            self.wait = Wait::Long;
        }
        let skip = self.skip.filter(|skip| now >= skip.until)?;
        self.skip = None;
        self.position = skip.target;
        skip.scrubbed.then_some(PlayerIntent::Seek(skip.target))
    }

    /// When [`tick`](Self::tick) has something to do next.
    #[must_use]
    pub fn next_wake(&self) -> Option<Duration> {
        // Paused, the controls do not hide.
        let idle = self.hide_at.filter(|_| !self.paused);
        let skip = self.skip.map(|skip| skip.until);
        let busy = match self.wait {
            Wait::Short(due) => Some(due),
            Wait::Nothing | Wait::Long => None,
        };
        [idle, skip, busy].into_iter().flatten().min()
    }

    /// What to draw at `now`.
    #[must_use]
    pub fn view(&self, now: Duration) -> PlayerView {
        let busy = self.wait.shows(now);
        PlayerView {
            title: self.title.clone(),
            line: self.line.clone(),
            paused: self.paused,
            controls: self.paused || busy || self.hide_at.is_some_and(|at| now < at),
            busy,
        }
    }

    /// The first press of a run seeks; each further one moves the target and only scrubs.
    fn skip(&mut self, forward: bool, now: Duration) -> PlayerIntent {
        self.wake(now);
        let from = self.skip.map_or(self.position, |skip| skip.target);
        let running = self.skip.is_some_and(|skip| now < skip.until);
        let to = if forward {
            from.checked_add(STEP)
        } else {
            from.checked_sub(STEP)
        };
        let mut target = to.unwrap_or(from).max(MediaTime::ZERO);
        if let Some(length) = self.length {
            target = target.min(length);
        }
        self.skip = Some(Skip {
            target,
            until: now + SKIP_REST,
            scrubbed: running,
        });
        if running {
            PlayerIntent::Scrub(target)
        } else {
            PlayerIntent::Seek(target)
        }
    }
}

/// The title and the line below it: of a film year and genres, of an episode "Season 2, episode 4: Interference", of
/// another video its file name and the name of its source.
#[must_use]
pub fn title_lines(
    card: Option<&Card>,
    file_name: &str,
    source: &str,
    strings: &Strings,
) -> (String, String) {
    let file = || (on_one_line(file_name), on_one_line(source));
    let Some(card) = card else {
        return file();
    };
    match card.kind {
        CardKind::Film | CardKind::Show { .. } => {
            let year = card.year.map(|year| year.to_string());
            let genres = card.genres.iter().map(String::as_str);
            let pieces: Vec<&str> = year
                .as_deref()
                .into_iter()
                .chain(genres)
                .filter(|piece| !piece.is_empty())
                .collect();
            (on_one_line(&card.title), on_one_line(&pieces.join(", ")))
        }
        CardKind::Episode {
            season, episode, ..
        } => {
            let title = on_one_line(&card.title);
            let line = match season {
                Some(season) => strings.format(
                    "player-episode",
                    &[
                        ("season", season.into()),
                        ("episode", episode.into()),
                        ("title", title.as_str().into()),
                    ],
                ),
                None => strings.format(
                    "player-episode-number",
                    &[
                        ("episode", episode.into()),
                        ("title", title.as_str().into()),
                    ],
                ),
            };
            let show = card.show_title.as_deref().map(on_one_line);
            (show.unwrap_or(title), line)
        }
        CardKind::Other => file(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koma_core::{ItemId, ItemState, Progress};

    fn ms(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    fn at(seconds: i64) -> MediaTime {
        MediaTime::from_millis(seconds * 1000).unwrap()
    }

    /// A page that plays, made at time 0, at `seconds` of the film.
    fn playing(seconds: i64) -> PlayerPage {
        let mut page = PlayerPage::new("Title".into(), "Line".into(), ms(0));
        page.state(PlayerState::Playing, ms(0));
        page.position(at(seconds));
        page
    }

    fn skip(page: &mut PlayerPage, key: PlayerKey, now: u64) -> Option<PlayerIntent> {
        page.key(key, ms(now))
    }

    #[test]
    fn a_new_page_plays_and_shows_its_controls() {
        let page = PlayerPage::new("Title".into(), "Line".into(), ms(0));
        let expected = PlayerView {
            title: "Title".into(),
            line: "Line".into(),
            paused: false,
            controls: true,
            busy: false,
        };
        assert!(page.view(ms(0)) == expected);
    }

    #[test]
    fn the_texts_can_come_after_the_page() {
        let mut page = playing(0);
        page.toggle(ms(0));
        page.state(PlayerState::Opening, ms(0));
        page.set_texts("Film".into(), "2024".into());
        let view = page.view(ms(500));
        assert_eq!((view.title.as_str(), view.line.as_str()), ("Film", "2024"));
        assert!(view.paused && view.busy, "all else stays");
    }

    #[test]
    fn controls_hide_three_seconds_after_the_last_input() {
        let mut page = playing(0);
        page.wake(ms(1000));
        assert!(page.view(ms(3999)).controls);
        assert!(!page.view(ms(4000)).controls);
        assert_eq!(page.tick(false, ms(4000)), None);
        assert!(!page.view(ms(4000)).controls);
        assert_eq!(page.next_wake(), None, "nothing is left to do");
        page.wake(ms(5000));
        assert!(page.view(ms(5000)).controls);
        assert_eq!(page.next_wake(), Some(ms(8000)));
    }

    #[test]
    fn controls_stay_while_paused_or_held() {
        let mut page = playing(0);
        assert_eq!(page.toggle(ms(0)), PlayerIntent::Pause);
        page.tick(false, ms(10_000));
        assert!(page.view(ms(10_000)).controls);
        assert_eq!(page.next_wake(), None);

        let mut page = playing(0);
        assert_eq!(page.tick(true, ms(3000)), None);
        assert!(page.view(ms(5999)).controls);
        assert_eq!(page.next_wake(), Some(ms(6000)));
        page.tick(false, ms(6000));
        assert!(!page.view(ms(6000)).controls);
    }

    #[test]
    fn pausing_shows_the_controls() {
        let mut page = playing(0);
        page.tick(false, ms(3000));
        assert_eq!(page.toggle(ms(10_000)), PlayerIntent::Pause);
        let view = page.view(ms(20_000));
        assert!(view.paused && view.controls);
        assert_eq!(page.toggle(ms(20_000)), PlayerIntent::Play);
        assert!(!page.view(ms(20_000)).paused);
        assert!(page.view(ms(22_999)).controls);
        assert!(!page.view(ms(23_000)).controls);
    }

    #[test]
    fn the_keys_of_the_player_do_what_they_say() {
        let mut page = playing(60);
        assert_eq!(
            skip(&mut page, PlayerKey::Toggle, 0),
            Some(PlayerIntent::Pause)
        );
        assert_eq!(
            skip(&mut page, PlayerKey::Toggle, 1),
            Some(PlayerIntent::Play)
        );
    }

    #[test]
    fn a_single_skip_seeks_at_once() {
        let mut page = playing(60);
        let seek = skip(&mut page, PlayerKey::Forward10, 1000);
        assert_eq!(seek, Some(PlayerIntent::Seek(at(70))));
        assert_eq!(page.tick(false, ms(1299)), None);
        assert_eq!(page.next_wake(), Some(ms(1300)));
        assert_eq!(page.tick(false, ms(1300)), None, "it has sought already");
        assert_eq!(page.next_wake(), Some(ms(4000)));

        let mut page = playing(60);
        let seek = skip(&mut page, PlayerKey::Back10, 0);
        assert_eq!(seek, Some(PlayerIntent::Seek(at(50))));
    }

    #[test]
    fn quick_skips_scrub_and_end_in_one_seek() {
        let mut page = playing(60);
        let first = skip(&mut page, PlayerKey::Forward10, 1000);
        assert_eq!(first, Some(PlayerIntent::Seek(at(70))));
        let second = skip(&mut page, PlayerKey::Forward10, 1100);
        assert_eq!(second, Some(PlayerIntent::Scrub(at(80))));
        let third = skip(&mut page, PlayerKey::Forward10, 1200);
        assert_eq!(third, Some(PlayerIntent::Scrub(at(90))));
        assert_eq!(page.tick(false, ms(1499)), None);
        assert_eq!(page.tick(false, ms(1500)), Some(PlayerIntent::Seek(at(90))));
        assert_eq!(page.tick(false, ms(1500)), None, "once");
    }

    #[test]
    fn a_skip_after_the_rest_starts_over_from_the_target() {
        let mut page = playing(60);
        skip(&mut page, PlayerKey::Forward10, 0);
        // Nobody ticked: the first run is over all the same.
        let next = skip(&mut page, PlayerKey::Forward10, 300);
        assert_eq!(next, Some(PlayerIntent::Seek(at(80))));
        assert_eq!(page.tick(false, ms(600)), None);
        // After a tick the position is the target.
        let next = skip(&mut page, PlayerKey::Forward10, 1000);
        assert_eq!(next, Some(PlayerIntent::Seek(at(90))));
    }

    #[test]
    fn skips_stay_inside_the_film() {
        let mut page = playing(4);
        page.set_length(Some(at(100)));
        let seek = skip(&mut page, PlayerKey::Back10, 0);
        assert_eq!(seek, Some(PlayerIntent::Seek(MediaTime::ZERO)));

        let mut page = playing(98);
        page.set_length(Some(at(100)));
        let seek = skip(&mut page, PlayerKey::Forward10, 0);
        assert_eq!(seek, Some(PlayerIntent::Seek(at(100))));
    }

    #[test]
    fn without_a_length_forward_is_not_limited() {
        let mut page = playing(98);
        page.set_length(Some(at(100)));
        page.set_length(None);
        let seek = skip(&mut page, PlayerKey::Forward10, 0);
        assert_eq!(seek, Some(PlayerIntent::Seek(at(108))));
    }

    #[test]
    fn positions_do_not_move_a_pending_skip() {
        let mut page = playing(60);
        skip(&mut page, PlayerKey::Forward10, 0);
        page.position(at(61));
        let next = skip(&mut page, PlayerKey::Forward10, 100);
        assert_eq!(next, Some(PlayerIntent::Scrub(at(80))));
        page.position(at(62));
        assert_eq!(page.tick(false, ms(400)), Some(PlayerIntent::Seek(at(80))));
        // With the skip over, positions count again.
        page.position(at(200));
        let next = skip(&mut page, PlayerKey::Back10, 1000);
        assert_eq!(next, Some(PlayerIntent::Seek(at(190))));
    }

    #[test]
    fn a_seek_from_elsewhere_ends_a_run_of_skips() {
        let mut page = playing(50);
        skip(&mut page, PlayerKey::Forward10, 0);
        skip(&mut page, PlayerKey::Forward10, 100);
        page.seek(at(20), ms(200));
        assert_eq!(page.tick(false, ms(400)), None, "no seek of the run is due");
        let next = skip(&mut page, PlayerKey::Forward10, 250);
        assert_eq!(next, Some(PlayerIntent::Seek(at(30))));

        // It is an input, so the controls show.
        page.tick(false, ms(5000));
        page.seek(at(20), ms(5000));
        assert!(page.view(ms(7999)).controls);
    }

    #[test]
    fn toggle_while_seeking_follows_the_wish() {
        let mut page = playing(60);
        page.state(PlayerState::Seeking, ms(0));
        assert_eq!(page.toggle(ms(10)), PlayerIntent::Pause);
        page.state(PlayerState::Buffering, ms(20));
        assert_eq!(page.toggle(ms(30)), PlayerIntent::Play);
        page.state(PlayerState::Paused, ms(40));
        assert_eq!(
            page.toggle(ms(50)),
            PlayerIntent::Pause,
            "reports do not change the wish"
        );
    }

    #[test]
    fn busy_shows_after_half_a_second() {
        for state in [
            PlayerState::Opening,
            PlayerState::Buffering,
            PlayerState::Seeking,
        ] {
            let mut page = playing(0);
            page.state(state, ms(1000));
            page.state(state, ms(1400));
            assert!(!page.view(ms(1499)).busy, "{state:?}");
            assert!(page.view(ms(1500)).busy, "{state:?}");
        }
        let mut page = playing(0);
        page.state(PlayerState::Opening, ms(0));
        page.state(PlayerState::Playing, ms(400));
        assert!(!page.view(ms(900)).busy);
        assert_eq!(
            page.next_wake(),
            Some(ms(3000)),
            "a short wait moves nothing"
        );
    }

    #[test]
    fn controls_stay_while_the_spinner_shows_and_a_while_after() {
        let mut page = playing(0);
        page.state(PlayerState::Buffering, ms(2000));
        page.tick(false, ms(2500));
        page.tick(false, ms(3000));
        let view = page.view(ms(9000));
        assert!(view.busy && view.controls);
        assert_eq!(page.next_wake(), None);
        page.state(PlayerState::Playing, ms(9000));
        let view = page.view(ms(11_999));
        assert!(!view.busy && view.controls);
        assert!(!page.view(ms(12_000)).controls);

        // Also when nobody ticked while it waited.
        let mut page = playing(0);
        page.state(PlayerState::Opening, ms(0));
        page.state(PlayerState::Playing, ms(8000));
        assert!(page.view(ms(8000)).controls);
    }

    #[test]
    fn next_wake_is_the_earliest_of_idle_skip_and_busy() {
        let mut page = playing(60);
        assert_eq!(page.next_wake(), Some(ms(3000)), "idle");
        skip(&mut page, PlayerKey::Forward10, 1000);
        assert_eq!(page.next_wake(), Some(ms(1300)), "skip");
        page.state(PlayerState::Seeking, ms(700));
        assert_eq!(page.next_wake(), Some(ms(1200)), "busy");
        page.tick(false, ms(1200));
        assert_eq!(page.next_wake(), Some(ms(1300)));
        page.tick(false, ms(1300));
        assert_eq!(page.next_wake(), Some(ms(4000)));
    }

    fn card(kind: CardKind) -> Card {
        Card {
            id: ItemId(1),
            kind,
            key: None,
            title: "Interference".into(),
            show_title: None,
            year: Some(2024),
            state: ItemState::default(),
            progress: Progress::Unwatched,
            poster: None,
            backdrop: None,
            blurhash: None,
            wash: None,
            length: None,
            rating_tenths: None,
            genres: vec!["Drama".into(), "Mystery".into()],
        }
    }

    fn lines(card: Option<&Card>) -> (String, String) {
        title_lines(card, "clip\n01.mkv", "Living\tNAS", &Strings::english())
    }

    fn pair(title: &str, line: &str) -> (String, String) {
        (title.to_owned(), line.to_owned())
    }

    #[test]
    fn title_lines_of_a_film_an_episode_and_a_file() {
        let mut film = card(CardKind::Film);
        assert_eq!(
            lines(Some(&film)),
            pair("Interference", "2024, Drama, Mystery")
        );
        film.year = None;
        assert_eq!(lines(Some(&film)), pair("Interference", "Drama, Mystery"));
        film.genres.clear();
        assert_eq!(lines(Some(&film)), pair("Interference", ""));
        film.year = Some(1999);
        assert_eq!(lines(Some(&film)), pair("Interference", "1999"));

        let mut episode = card(CardKind::Episode {
            show: ItemId(2),
            season: Some(2),
            episode: 4,
        });
        episode.show_title = Some("Static".into());
        let line = "Season 2, episode 4: Interference";
        assert_eq!(lines(Some(&episode)), pair("Static", line));
        episode.show_title = None;
        assert_eq!(lines(Some(&episode)), pair("Interference", line));
        let counted = card(CardKind::Episode {
            show: ItemId(2),
            season: None,
            episode: 14,
        });
        assert_eq!(lines(Some(&counted)).1, "Episode 14: Interference");

        let by_name = pair("clip 01.mkv", "Living NAS");
        assert_eq!(lines(None), by_name);
        assert_eq!(lines(Some(&card(CardKind::Other))), by_name);
    }

    #[test]
    fn debug_leaves_the_texts_out() {
        let view = playing(0).view(ms(0));
        let debug = format!("{view:?}");
        assert!(debug.contains("paused: false"), "{debug}");
        assert!(
            !debug.contains("Title") && !debug.contains("Line"),
            "{debug}"
        );
    }
}
