//! The actions of the session as short texts, because they hold a sender and sources.

use std::sync::Arc;
use std::time::Duration;

use koma_core::{
    Card, CardKind, Chapter, Command, FileId, ItemId, ItemKey, ItemState, MediaTime, Playable,
    PlaybackError, PlayerEvent, PlayerState, Progress, Segment, SourceError, SourceId, TrackId,
    VPath,
};
use koma_platform::MediaCommand;
use koma_ui::input::PlayerKey;
use koma_ui::player::PlayerIntent;
use koma_ui::strings::Strings;

use super::*;
use crate::logging::tests::logged;
use crate::source_root::tests::FakeRoot;

const SLIDE: Duration = Duration::from_millis(450);
const STOP_AT_ONCE: Duration = Duration::ZERO;

fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

fn text(action: &PlaybackAction) -> String {
    match action {
        PlaybackAction::OpenFilm(number, PlayTarget::Video { path, .. }) => {
            format!("open {number} {}", path.path())
        }
        PlaybackAction::OpenFilm(number, PlayTarget::File(file)) => {
            format!("open {number} {}", file.display())
        }
        PlaybackAction::CancelOpen => "cancel".to_owned(),
        PlaybackAction::Sources(sources) => {
            let ids: Vec<i64> = sources.iter().map(|(id, _)| id.0).collect();
            format!("sources {ids:?}")
        }
        PlaybackAction::Player(Command::Open {
            playable,
            at,
            paused,
        }) => {
            let path = playable.segments()[0].location.path();
            let at = at.as_nanos() / 1_000_000;
            format!("player open {path} at {at} paused {paused}")
        }
        PlaybackAction::Player(command) => format!("player {command:?}"),
        PlaybackAction::ReplacePlayer => "replace".to_owned(),
        PlaybackAction::Film {
            size,
            sample_aspect,
        } => format!("film {size:?} {sample_aspect:?}"),
        PlaybackAction::ForgetFilm => "forget".to_owned(),
        PlaybackAction::Change(Change::Play { item: None, .. }) => "playing none".to_owned(),
        PlaybackAction::Change(Change::SavePosition { key, position }) => {
            format!("save {} {}", key.as_str(), position.as_millis())
        }
        PlaybackAction::Change(Change::Finish(file)) => format!("finish {}", file.0),
        PlaybackAction::Change(_) => "another change".to_owned(),
        PlaybackAction::ShowPlayer => "show".to_owned(),
        PlaybackAction::HidePlayer => "hide".to_owned(),
        PlaybackAction::Media(state) => media_text(state),
        PlaybackAction::Render => "render".to_owned(),
        PlaybackAction::Redraw => "redraw".to_owned(),
        PlaybackAction::Toast(key) => (*key).to_owned(),
    }
}

/// All but what the system is told, which [`told`] gives: it goes to a thread of its own, in no order with the rest.
fn texts(actions: &[PlaybackAction]) -> Vec<String> {
    let media = |action: &&PlaybackAction| !matches!(action, PlaybackAction::Media(_));
    actions.iter().filter(media).map(text).collect()
}

/// What the system is told by these actions.
fn told(actions: &[PlaybackAction]) -> Vec<String> {
    let media = |action: &&PlaybackAction| matches!(action, PlaybackAction::Media(_));
    actions.iter().filter(media).map(text).collect()
}

fn media_text(state: &MediaState) -> String {
    let Some(now) = &state.now else {
        assert!(
            *state == MediaState::default(),
            "without a film nothing is left"
        );
        return "no film".to_owned();
    };
    let title = now.title.as_deref().unwrap();
    let line = now.subtitle.as_deref().unwrap();
    assert_eq!((&now.album, &now.art_url), (&None, &None));
    let length = now.duration.map(|length| length.as_secs());
    let position = state.position.as_millis();
    let (status, awake) = (state.status, state.awake);
    format!("{title} ({line}) {status:?} at {position} of {length:?} awake {awake}")
}

const NOTHING: [&str; 0] = [];
const TOAST: &str = "toast-cannot-play";

fn video(path: &str) -> PlayTarget {
    PlayTarget::Video {
        item: ItemId(1),
        path: VPath::new(SourceId(1), path).unwrap(),
    }
}

/// The answer to the wish `number`: `a.mkv`, which goes on at 5 s.
fn film(number: u64) -> OpenedFilm {
    let location = VPath::new(SourceId(1), "a.mkv").unwrap();
    let segment = Segment {
        location,
        start: MediaTime::ZERO,
        end: MediaTime::from_millis(100_000).unwrap(),
    };
    OpenedFilm {
        number,
        playable: Playable::new(vec![segment], Vec::new(), Vec::new()).unwrap(),
        sources: vec![(SourceId(1), Arc::new(FakeRoot::default()))],
        card: None,
        file_name: "a.mkv".to_owned(),
        source_name: "Films".to_owned(),
        item: None,
        key: None,
        last_file: None,
        position: MediaTime::from_millis(5000).unwrap(),
        length: None,
        film_size: (1920, 1080),
        sample_aspect: (4, 3),
    }
}

fn at(millis: i64) -> MediaTime {
    MediaTime::from_millis(millis).unwrap()
}

/// [`film`] with a key, the file 7 and a length of 100 s, so that it counts as watched from 90 s on.
fn keyed(number: u64) -> OpenedFilm {
    OpenedFilm {
        key: Some(ItemKey::movie(number)),
        last_file: Some(FileId(7)),
        length: Some(at(100_000)),
        ..film(number)
    }
}

const KEY: &str = "tmdb:movie:1";

fn saved(time: i64) -> String {
    format!("save {KEY} {time}")
}

fn chapter(start: i64, title: &str) -> Chapter {
    Chapter {
        start: at(start),
        title: Some(title.to_owned()),
    }
}

fn answer(playback: &mut Playback, film: OpenedFilm, now: u64) -> Vec<String> {
    let answer = Ok(Box::new(film));
    texts(&playback.opened(answer, &Strings::english(), ms(now)))
}

fn position(playback: &mut Playback, time: i64) -> Vec<String> {
    report(playback, PlayerEvent::Position(at(time)), 0)
}

/// A session in which this answer to the first wish plays since time 0.
fn playing_film(film: OpenedFilm) -> Playback {
    let mut playback = Playback::new(SLIDE);
    play(&mut playback, "a.mkv", 0);
    answer(&mut playback, film, 0);
    state(&mut playback, PlayerState::Playing, 0);
    playback
}

fn play(playback: &mut Playback, path: &str, now: u64) -> Vec<String> {
    texts(&playback.play(video(path), &Strings::english(), ms(now)))
}

fn opened(playback: &mut Playback, number: u64, now: u64) -> Vec<String> {
    let answer = Ok(Box::new(film(number)));
    texts(&playback.opened(answer, &Strings::english(), ms(now)))
}

fn failed(playback: &mut Playback, number: u64, now: u64) -> Vec<String> {
    let answer = Err((number, OpenError::Missing));
    texts(&playback.opened(answer, &Strings::english(), ms(now)))
}

fn report(playback: &mut Playback, event: PlayerEvent, now: u64) -> Vec<String> {
    texts(&playback.on_player(event, ms(now)))
}

fn state(playback: &mut Playback, state: PlayerState, now: u64) -> Vec<String> {
    report(playback, PlayerEvent::State(state), now)
}

fn error(playback: &mut Playback, error: PlaybackError, now: u64) -> Vec<String> {
    state(playback, PlayerState::Error(error), now)
}

fn close(playback: &mut Playback, now: u64) -> Vec<String> {
    texts(&playback.close(ms(now)))
}

fn tick(playback: &mut Playback, now: u64) -> Vec<String> {
    texts(&playback.tick(false, ms(now)))
}

/// A session with this slide, in which `a.mkv` plays since time 0.
fn playing_with(slide: Duration) -> Playback {
    let mut playback = Playback::new(slide);
    play(&mut playback, "a.mkv", 0);
    opened(&mut playback, 1, 0);
    state(&mut playback, PlayerState::Playing, 0);
    playback
}

fn playing() -> Playback {
    playing_with(SLIDE)
}

fn busy(playback: &Playback, now: u64) -> bool {
    playback.view(ms(now)).unwrap().busy
}

#[test]
fn playing_shows_the_player_at_once_and_opens_the_film() {
    let mut playback = Playback::new(SLIDE);
    assert!(playback.view(ms(0)).is_none());
    assert_eq!(playback.next_wake(), None);
    assert_eq!(tick(&mut playback, 0), NOTHING);
    assert_eq!(close(&mut playback, 0), NOTHING);
    let actions = play(&mut playback, "a.mkv", 0);
    let expected = [
        "forget",
        "cancel",
        "playing none",
        "show",
        "open 1 a.mkv",
        "render",
    ];
    assert_eq!(actions, expected);
    assert!(playback.view(ms(0)).is_some());
}

#[test]
fn the_file_name_shows_while_the_film_opens() {
    let mut playback = Playback::new(SLIDE);
    play(&mut playback, "a/b/Film.mkv", 0);
    let view = playback.view(ms(0)).unwrap();
    assert_eq!((view.title.as_str(), view.line.as_str()), ("Film.mkv", ""));
    assert!(!busy(&playback, 499));
    assert!(busy(&playback, 500));
    assert_eq!(playback.next_wake(), Some(ms(500)));
    assert_eq!(tick(&mut playback, 500), ["render"]);

    let file = PlayTarget::File("/x/Other.mp4".into());
    playback.play(file, &Strings::english(), ms(600));
    assert_eq!(playback.view(ms(600)).unwrap().title, "Other.mp4");
}

#[test]
fn an_opened_film_starts_at_its_position() {
    let mut playback = Playback::new(SLIDE);
    play(&mut playback, "a.mkv", 0);
    let actions = opened(&mut playback, 1, 100);
    let expected = [
        "sources [1]",
        "film (1920, 1080) (4, 3)",
        "player open a.mkv at 5000 paused false",
        "render",
    ];
    assert_eq!(actions, expected);
    let view = playback.view(ms(100)).unwrap();
    assert_eq!(
        (view.title.as_str(), view.line.as_str()),
        ("a.mkv", "Films")
    );
    assert!(busy(&playback, 500), "the spinner's time runs on");
}

/// The card of a film with this year and no genres.
fn card(year: Option<u16>) -> Card {
    Card {
        id: ItemId(1),
        kind: CardKind::Film,
        key: None,
        title: "Interference".to_owned(),
        show_title: None,
        year,
        state: ItemState::default(),
        progress: Progress::Unwatched,
        poster: None,
        backdrop: None,
        blurhash: None,
        wash: None,
        length: None,
        rating_tenths: None,
        genres: Vec::new(),
    }
}

#[test]
fn an_empty_line_is_not_told_as_an_artist() {
    let mut playback = Playback::new(SLIDE);
    play(&mut playback, "a.mkv", 0);
    let mut answer = film(1);
    answer.card = Some(card(None));
    let actions = playback.opened(Ok(Box::new(answer)), &Strings::english(), ms(0));
    let now = actions.iter().find_map(|action| match action {
        PlaybackAction::Media(state) => state.now.as_ref(),
        _ => None,
    });
    let now = now.unwrap();
    assert_eq!(now.title.as_deref(), Some("Interference"));
    assert_eq!(now.subtitle, None);
}

#[test]
fn an_opened_film_shows_the_title_of_its_card() {
    let mut playback = Playback::new(SLIDE);
    play(&mut playback, "a.mkv", 0);
    let mut answer = film(1);
    answer.card = Some(card(Some(2024)));
    playback.opened(Ok(Box::new(answer)), &Strings::english(), ms(0));
    let view = playback.view(ms(0)).unwrap();
    assert_eq!(
        (view.title.as_str(), view.line.as_str()),
        ("Interference", "2024")
    );
}

#[test]
fn an_answer_with_an_old_number_is_dropped() {
    let mut playback = Playback::new(SLIDE);
    assert_eq!(
        opened(&mut playback, 0, 0),
        NOTHING,
        "nothing was asked for"
    );
    play(&mut playback, "a.mkv", 0);
    play(&mut playback, "b.mkv", 0);
    assert_eq!(opened(&mut playback, 1, 0), NOTHING);
    assert_eq!(failed(&mut playback, 1, 0), NOTHING);
    assert_eq!(opened(&mut playback, 2, 0).len(), 4);
    assert_eq!(opened(&mut playback, 2, 0), NOTHING, "once");
    assert_eq!(failed(&mut playback, 2, 0), NOTHING, "once");
}

#[test]
fn a_film_closed_while_opening_is_cancelled() {
    let mut playback = Playback::new(SLIDE);
    play(&mut playback, "a.mkv", 0);
    let actions = close(&mut playback, 100);
    assert_eq!(actions, ["cancel", "playing none", "hide"]);
    assert_eq!(opened(&mut playback, 1, 100), NOTHING);
    assert_eq!(failed(&mut playback, 1, 100), NOTHING);
    assert_eq!(tick(&mut playback, 550), ["forget", "render"]);
    assert!(playback.view(ms(550)).is_none());
}

#[test]
fn closing_stops_after_the_slide() {
    let mut playback = playing();
    let look = playback.view(ms(1000)).unwrap();
    let actions = close(&mut playback, 1000);
    assert_eq!(actions, ["player Pause", "cancel", "playing none", "hide"]);
    assert_eq!(playback.next_wake(), Some(ms(1450)));
    assert_eq!(close(&mut playback, 1100), NOTHING);
    assert_eq!(state(&mut playback, PlayerState::Paused, 1100), NOTHING);
    assert_eq!(report(&mut playback, PlayerEvent::Picture, 1100), NOTHING);
    assert_eq!(tick(&mut playback, 1449), NOTHING);
    assert!(
        playback.view(ms(9000)) == Some(look),
        "the screen keeps its last look"
    );
    assert_eq!(
        tick(&mut playback, 1450),
        ["player Stop", "forget", "render"]
    );
    assert!(playback.view(ms(1450)).is_none());
    assert_eq!(playback.next_wake(), None);
    assert_eq!(tick(&mut playback, 2000), NOTHING);
    assert_eq!(close(&mut playback, 2000), NOTHING);
}

#[test]
fn without_a_slide_the_film_stops_at_once() {
    let mut playback = playing_with(STOP_AT_ONCE);
    let expected = [
        "player Pause",
        "cancel",
        "playing none",
        "hide",
        "player Stop",
        "forget",
        "render",
    ];
    assert_eq!(close(&mut playback, 10), expected);
    assert!(playback.view(ms(10)).is_none());
}

#[test]
fn another_film_ends_the_first_before_it_is_asked_for() {
    let mut playback = playing();
    let expected = [
        "player Stop",
        "forget",
        "cancel",
        "playing none",
        "show",
        "open 2 b.mkv",
        "render",
    ];
    assert_eq!(play(&mut playback, "b.mkv", 1000), expected);

    // Also while the screen slides out; the slide is over then.
    let mut playback = playing();
    close(&mut playback, 1000);
    assert_eq!(play(&mut playback, "b.mkv", 1100), expected);
    assert_eq!(tick(&mut playback, 1450), NOTHING);
    assert_eq!(playback.next_wake(), Some(ms(1600)), "the spinner");
}

#[test]
fn the_same_file_again_is_rendered_again() {
    let file = || PlayTarget::File("/x/a.mkv".into());
    let mut playback = Playback::new(SLIDE);
    playback.play(file(), &Strings::english(), ms(0));
    close(&mut playback, 0);
    let actions = playback.play(file(), &Strings::english(), ms(0));
    assert_eq!(texts(&actions).last().map(String::as_str), Some("render"));
}

#[test]
fn a_failed_answer_notes_that_nothing_plays() {
    let mut playback = Playback::new(SLIDE);
    play(&mut playback, "a.mkv", 0);
    let actions = failed(&mut playback, 1, 100);
    assert_eq!(actions, ["cancel", "playing none", "hide", TOAST]);
    assert_eq!(tick(&mut playback, 550), ["forget", "render"]);
}

#[test]
fn an_error_closes_the_player_with_a_toast() {
    let mut playback = playing();
    let actions = error(&mut playback, PlaybackError::InvalidData, 100);
    let expected = [
        "redraw",
        "player Pause",
        "cancel",
        "playing none",
        "hide",
        TOAST,
    ];
    assert_eq!(actions, expected);
    assert_eq!(
        tick(&mut playback, 550),
        ["player Stop", "forget", "render"]
    );
}

#[test]
fn the_end_closes_without_a_toast() {
    let mut playback = playing();
    let actions = state(&mut playback, PlayerState::Ended, 100);
    let expected = ["redraw", "player Pause", "cancel", "playing none", "hide"];
    assert_eq!(actions, expected);
}

#[test]
fn a_failed_engine_is_replaced() {
    let mut playback = playing();
    let actions = error(&mut playback, PlaybackError::Failed, 100);
    let expected = ["replace", "cancel", "playing none", "hide", TOAST];
    assert_eq!(actions, expected);
    assert_eq!(
        error(&mut playback, PlaybackError::Failed, 200),
        ["replace"]
    );

    let mut playback = Playback::new(SLIDE);
    assert_eq!(error(&mut playback, PlaybackError::Failed, 0), ["replace"]);
    // The film that opens goes to the new player.
    play(&mut playback, "a.mkv", 0);
    assert_eq!(error(&mut playback, PlaybackError::Failed, 0), ["replace"]);
    assert_eq!(opened(&mut playback, 1, 0).len(), 4);
}

#[test]
fn a_replaced_player_gets_no_stop() {
    let mut playback = playing();
    error(&mut playback, PlaybackError::Failed, 100);
    assert_eq!(tick(&mut playback, 550), ["forget", "render"]);

    let mut playback = playing();
    error(&mut playback, PlaybackError::Failed, 100);
    assert!(!play(&mut playback, "b.mkv", 200).contains(&"player Stop".to_owned()));
}

#[test]
fn events_wait_for_the_answer_to_stop() {
    let mut playback = playing();
    play(&mut playback, "b.mkv", 100);
    opened(&mut playback, 2, 100);
    play(&mut playback, "c.mkv", 100);
    opened(&mut playback, 3, 100);
    // Two stops are unanswered: what comes belongs to a film before.
    for _ in 0..2 {
        assert_eq!(state(&mut playback, PlayerState::Ended, 200), NOTHING);
        assert_eq!(
            error(&mut playback, PlaybackError::InvalidData, 200),
            NOTHING
        );
        assert_eq!(report(&mut playback, PlayerEvent::Picture, 200), NOTHING);
        assert_eq!(state(&mut playback, PlayerState::Idle, 200), NOTHING);
    }
    assert_eq!(report(&mut playback, PlayerEvent::Picture, 200), ["redraw"]);
}

#[test]
fn a_failure_while_a_stop_is_open_does_not_block_the_next_film() {
    let mut playback = playing();
    play(&mut playback, "b.mkv", 100);
    assert_eq!(
        error(&mut playback, PlaybackError::Failed, 100),
        ["replace"]
    );
    opened(&mut playback, 2, 100);
    assert_eq!(state(&mut playback, PlayerState::Playing, 100), ["redraw"]);
}

#[test]
fn only_an_open_film_listens() {
    let mut playback = Playback::new(SLIDE);
    assert_eq!(report(&mut playback, PlayerEvent::Picture, 0), NOTHING);
    play(&mut playback, "a.mkv", 0);
    assert_eq!(state(&mut playback, PlayerState::Ended, 0), NOTHING);
    assert_eq!(report(&mut playback, PlayerEvent::Picture, 0), NOTHING);
}

#[test]
fn reports_of_an_open_film_reach_the_screen() {
    let mut playback = playing();
    for event in [PlayerEvent::Picture, PlayerEvent::Subtitles] {
        assert_eq!(report(&mut playback, event, 100), ["redraw"]);
    }
    let others = [
        PlayerEvent::Position(MediaTime::ZERO),
        PlayerEvent::Tracks {
            video: None,
            audio: None,
            subtitle: None,
        },
        PlayerEvent::TrackFailed {
            id: TrackId(1),
            error: PlaybackError::InvalidData,
        },
        PlayerEvent::SoundOutput { available: false },
    ];
    for event in others {
        assert_eq!(report(&mut playback, event, 100), NOTHING);
    }
    assert_eq!(
        state(&mut playback, PlayerState::Buffering, 1000),
        ["redraw"]
    );
    assert_eq!(tick(&mut playback, 1500), ["render"]);
    assert!(busy(&playback, 1500));
    let actions = state(&mut playback, PlayerState::Playing, 1600);
    assert_eq!(actions, ["redraw", "render"]);
}

#[test]
fn the_controls_hide_unless_something_holds_them() {
    let mut playback = playing();
    assert_eq!(texts(&playback.tick(true, ms(3000))), NOTHING);
    assert_eq!(playback.next_wake(), Some(ms(6000)));
    assert_eq!(tick(&mut playback, 6000), ["render"]);
    assert!(!playback.view(ms(6000)).unwrap().controls);
    assert_eq!(playback.next_wake(), None);
}

#[test]
fn why_a_video_cannot_be_opened_is_logged() {
    let mut playback = Playback::new(SLIDE);
    play(&mut playback, "a.mkv", 0);
    play(&mut playback, "b.mkv", 0);
    let (_, log) = logged(|| failed(&mut playback, 1, 0));
    assert_eq!(log, "", "the answer to an old wish");
    let (_, log) = logged(|| failed(&mut playback, 2, 0));
    assert!(log.contains("WARN"), "{log}");
    assert!(log.contains("cannot open a video error=Missing"), "{log}");
    assert!(!log.contains("b.mkv"), "{log}");
}

#[test]
fn why_a_video_cannot_be_played_is_logged() {
    let mut playback = playing();
    let cause = PlaybackError::Source(SourceError::NotFound);
    let (_, log) = logged(|| error(&mut playback, cause, 100));
    assert!(log.contains("WARN"), "{log}");
    let line = "cannot play a video error=Source(NotFound)";
    assert!(log.contains(line), "{log}");
}

#[test]
fn a_crash_of_the_engine_is_logged() {
    // Also without a film.
    let mut playback = Playback::new(SLIDE);
    let (_, log) = logged(|| error(&mut playback, PlaybackError::Failed, 0));
    assert!(log.contains("WARN"), "{log}");
    assert!(log.contains("the player failed"), "{log}");
}

#[test]
fn the_page_knows_where_the_film_is() {
    let mut playback = playing_film(keyed(1));
    let skip = |playback: &mut Playback, now: u64| {
        let Stage::Open(page, ..) = &mut playback.stage else {
            panic!("no film is open");
        };
        page.key(PlayerKey::Forward10, ms(now))
    };
    assert_eq!(skip(&mut playback, 0), Some(PlayerIntent::Seek(at(15_000))));
    assert_eq!(playback.tick(false, ms(300)).len(), 0);
    position(&mut playback, 30_000);
    let seek = Some(PlayerIntent::Seek(at(40_000)));
    assert_eq!(skip(&mut playback, 1000), seek);
}

#[test]
fn a_position_is_saved_every_ten_seconds_of_playing() {
    // It starts at 5 s.
    let mut playback = playing_film(keyed(1));
    assert_eq!(position(&mut playback, 14_999), NOTHING);
    assert_eq!(position(&mut playback, 15_000), [saved(15_000)]);
    assert_eq!(position(&mut playback, 24_999), NOTHING);
    assert_eq!(position(&mut playback, 25_000), [saved(25_000)]);
}

#[test]
fn closing_saves() {
    let mut playback = playing_film(keyed(1));
    position(&mut playback, 7000);
    let expected = [
        "player Pause",
        &saved(7000),
        "cancel",
        "playing none",
        "hide",
    ];
    assert_eq!(close(&mut playback, 10), expected);
    assert_eq!(
        tick(&mut playback, 460),
        ["player Stop", "forget", "render"]
    );
}

#[test]
fn playing_another_film_saves_and_stops_the_first() {
    let mut playback = playing_film(keyed(1));
    position(&mut playback, 7000);
    let expected = [
        &saved(7000),
        "player Stop",
        "forget",
        "cancel",
        "playing none",
        "show",
        "open 2 b.mkv",
        "render",
    ];
    assert_eq!(play(&mut playback, "b.mkv", 10), expected);
}

#[test]
fn an_error_saves_the_position() {
    let mut playback = playing_film(keyed(1));
    position(&mut playback, 7000);
    let actions = error(&mut playback, PlaybackError::InvalidData, 0);
    let expected = [
        "redraw",
        "player Pause",
        &saved(7000),
        "cancel",
        "playing none",
        "hide",
        TOAST,
    ];
    assert_eq!(actions, expected);

    let mut playback = playing_film(keyed(1));
    position(&mut playback, 7000);
    let actions = error(&mut playback, PlaybackError::Failed, 0);
    let expected = [
        "replace",
        &saved(7000),
        "cancel",
        "playing none",
        "hide",
        TOAST,
    ];
    assert_eq!(actions, expected);
}

#[test]
fn events_before_the_answer_to_stop_are_ignored() {
    let mut playback = playing_film(keyed(1));
    position(&mut playback, 50_000);
    close(&mut playback, 100);
    play(&mut playback, "b.mkv", 200);
    let other = OpenedFilm {
        position: MediaTime::ZERO,
        ..keyed(2)
    };
    answer(&mut playback, other, 200);
    // The film before still reports.
    assert_eq!(position(&mut playback, 50_000), NOTHING);
    assert_eq!(state(&mut playback, PlayerState::Idle, 200), NOTHING);
    state(&mut playback, PlayerState::Opening, 200);
    assert_eq!(position(&mut playback, 1000), NOTHING);
    assert_eq!(close(&mut playback, 300)[1], "save tmdb:movie:2 1000");
}

#[test]
fn without_a_key_nothing_is_saved() {
    let no_key = OpenedFilm {
        key: None,
        ..keyed(1)
    };
    let no_file = OpenedFilm {
        last_file: None,
        ..keyed(1)
    };
    for film in [no_key, no_file] {
        let mut playback = playing_film(film);
        assert_eq!(position(&mut playback, 20_000), NOTHING);
        assert_eq!(position(&mut playback, 95_000), NOTHING);
        let actions = state(&mut playback, PlayerState::Ended, 0);
        let expected = ["redraw", "player Pause", "cancel", "playing none", "hide"];
        assert_eq!(actions, expected);
    }
}

#[test]
fn past_the_mark_the_film_is_finished_once() {
    let mut playback = playing_film(keyed(1));
    assert_eq!(position(&mut playback, 89_999), [saved(89_999)]);
    // Only when the next save is due.
    assert_eq!(position(&mut playback, 90_000), NOTHING);
    assert_eq!(position(&mut playback, 99_999), ["finish 7"]);
    assert_eq!(position(&mut playback, 100_000), NOTHING);
    let actions = close(&mut playback, 10);
    assert_eq!(actions, ["player Pause", "cancel", "playing none", "hide"]);

    // Closing finishes too, at the mark and before the next save.
    let mut playback = playing_film(keyed(1));
    position(&mut playback, 89_000);
    position(&mut playback, 90_000);
    assert_eq!(close(&mut playback, 10)[1], "finish 7");
}

#[test]
fn a_film_with_credits_is_finished_when_they_start() {
    let mut film = keyed(1);
    let segment = film.playable.segments()[0].clone();
    let chapters = vec![chapter(60_000, "Credits")];
    film.playable = Playable::new(vec![segment], chapters, Vec::new()).unwrap();
    let mut playback = playing_film(film);
    assert_eq!(position(&mut playback, 60_000), ["finish 7"]);
}

#[test]
fn going_back_before_the_mark_saves_again() {
    let mut playback = playing_film(keyed(1));
    assert_eq!(position(&mut playback, 95_000), ["finish 7"]);
    // At once, also though 10 s have not gone by.
    assert_eq!(position(&mut playback, 89_000), [saved(89_000)]);
    assert_eq!(position(&mut playback, 95_000), NOTHING);
    assert_eq!(close(&mut playback, 10)[1], "finish 7");
}

#[test]
fn the_end_finishes_and_closes() {
    let expected = [
        "redraw",
        "finish 7",
        "player Pause",
        "cancel",
        "playing none",
        "hide",
    ];
    // At the mark, before the next save, and nothing is saved after it.
    let mut playback = playing_film(keyed(1));
    position(&mut playback, 89_000);
    position(&mut playback, 90_000);
    assert_eq!(state(&mut playback, PlayerState::Ended, 0), expected);
    assert_eq!(
        tick(&mut playback, 450),
        ["player Stop", "forget", "render"]
    );

    // Once.
    let mut playback = playing_film(keyed(1));
    position(&mut playback, 95_000);
    let actions = state(&mut playback, PlayerState::Ended, 0);
    let expected = ["redraw", "player Pause", "cancel", "playing none", "hide"];
    assert_eq!(actions, expected);
}

#[test]
fn an_end_without_a_length_finishes() {
    let film = OpenedFilm {
        length: None,
        ..keyed(1)
    };
    let mut playback = playing_film(film);
    position(&mut playback, 7000);
    let expected = [
        "redraw",
        "finish 7",
        "player Pause",
        "cancel",
        "playing none",
        "hide",
    ];
    assert_eq!(state(&mut playback, PlayerState::Ended, 0), expected);
}

#[test]
fn an_end_before_the_mark_saves_as_a_stop_does() {
    // A copy whose data stops early ends at once at the saved position. The position stays.
    let film = || OpenedFilm {
        position: at(60_000),
        ..keyed(1)
    };
    let mut playback = playing_film(film());
    assert_eq!(position(&mut playback, 60_010), NOTHING);
    let expected = [
        "redraw",
        "player Pause",
        &saved(60_010),
        "cancel",
        "playing none",
        "hide",
    ];
    assert_eq!(state(&mut playback, PlayerState::Ended, 0), expected);

    // Nothing moved, so nothing is written.
    let mut playback = playing_film(film());
    let expected = ["redraw", "player Pause", "cancel", "playing none", "hide"];
    assert_eq!(state(&mut playback, PlayerState::Ended, 0), expected);

    // Just before the mark.
    let mut playback = playing_film(keyed(1));
    position(&mut playback, 89_000);
    position(&mut playback, 89_999);
    assert_eq!(
        state(&mut playback, PlayerState::Ended, 0)[2],
        saved(89_999)
    );
}

#[test]
fn a_film_that_did_not_move_saves_nothing() {
    let closed = ["player Pause", "cancel", "playing none", "hide"];
    let mut playback = playing_film(keyed(1));
    assert_eq!(close(&mut playback, 10), closed);

    let mut playback = playing_film(keyed(1));
    assert_eq!(position(&mut playback, 5000), NOTHING);
    assert_eq!(close(&mut playback, 10), closed);

    // One that starts over, because its position is past the mark.
    let past = OpenedFilm {
        position: at(95_000),
        ..keyed(1)
    };
    let mut playback = playing_film(past);
    assert_eq!(position(&mut playback, 0), NOTHING);
    assert_eq!(close(&mut playback, 10), closed);
}

#[test]
fn a_position_past_the_mark_starts_at_the_beginning() {
    for (saved, start) in [(89_999, 89_999), (90_000, 0), (100_000, 0), (150_000, 0)] {
        let mut playback = Playback::new(SLIDE);
        play(&mut playback, "a.mkv", 0);
        let film = OpenedFilm {
            position: at(saved),
            ..keyed(1)
        };
        let expected = format!("player open a.mkv at {start} paused false");
        assert_eq!(answer(&mut playback, film, 0)[2], expected, "{saved}");
    }
}

#[test]
fn without_a_length_there_is_no_mark() {
    assert_eq!(watched_mark(None, &[chapter(60_000, "Credits")]), None);

    let film = OpenedFilm {
        length: None,
        position: at(500_000),
        ..keyed(1)
    };
    let mut playback = Playback::new(SLIDE);
    play(&mut playback, "a.mkv", 0);
    let actions = answer(&mut playback, film, 0);
    assert_eq!(actions[2], "player open a.mkv at 500000 paused false");
    assert_eq!(position(&mut playback, 900_000), [saved(900_000)]);
}

#[test]
fn watched_mark_prefers_late_credits() {
    let mark = |chapters: &[Chapter]| watched_mark(Some(at(100_000)), chapters);
    let usual = Some(at(90_000));
    assert_eq!(mark(&[]), usual);
    assert_eq!(mark(&[chapter(0, "Credits")]), usual);
    assert_eq!(mark(&[chapter(49_999, "Credits")]), usual);
    assert_eq!(mark(&[chapter(50_000, "Credits")]), Some(at(50_000)));
    for name in ["credits", "END CREDITS", "Closing Credits", " Ending\t"] {
        let found = mark(&[chapter(60_000, name)]);
        assert_eq!(found, Some(at(60_000)), "{name}");
    }
    for name in ["Opening credits", "The ending", "Credits 2", ""] {
        assert_eq!(mark(&[chapter(60_000, name)]), usual, "{name}");
    }
    let unnamed = Chapter {
        start: at(60_000),
        title: None,
    };
    assert_eq!(mark(&[unnamed]), usual);
    let several = [
        chapter(0, "Credits"),
        chapter(60_000, "Credits"),
        chapter(70_000, "Ending"),
        chapter(95_000, "Scene"),
    ];
    assert_eq!(mark(&several), Some(at(70_000)));

    // It divides before it multiplies, so that nothing overflows.
    let tenths = |nanos| watched_mark(Some(MediaTime::from_nanos(nanos)), &[]);
    assert_eq!(tenths(19), Some(MediaTime::from_nanos(9)));
    let longest = i64::MAX / 10 * 9;
    assert_eq!(tenths(i64::MAX), Some(MediaTime::from_nanos(longest)));
}

fn quit(playback: &mut Playback, now: u64) -> Vec<String> {
    texts(&playback.quit(ms(now)))
}

#[test]
fn quitting_saves_the_position_before_stop() {
    let mut playback = playing_film(keyed(1));
    position(&mut playback, 7000);
    let look = playback.view(ms(0)).unwrap();
    // The controls have hidden by now; nothing is drawn any more all the same.
    let actions = quit(&mut playback, 5000);
    assert_eq!(actions, ["player Pause", &saved(7000)]);
    assert!(playback.view(ms(9000)) == Some(look));
    assert_eq!(playback.next_wake(), None);
}

#[test]
fn after_quit_nothing_happens() {
    let opening = || {
        let mut playback = Playback::new(SLIDE);
        play(&mut playback, "a.mkv", 0);
        playback
    };
    let closing = || {
        let mut playback = playing_film(keyed(1));
        close(&mut playback, 0);
        playback
    };
    // Without an open film there is nothing to save.
    for mut playback in [Playback::new(SLIDE), opening(), closing()] {
        assert_eq!(quit(&mut playback, 10), NOTHING);
        assert_eq!(playback.next_wake(), None);
        assert_eq!(play(&mut playback, "b.mkv", 20), NOTHING);
        assert_eq!(opened(&mut playback, 1, 20), NOTHING);
        assert_eq!(error(&mut playback, PlaybackError::Failed, 20), NOTHING);
        assert_eq!(close(&mut playback, 20), NOTHING);
        assert_eq!(tick(&mut playback, 9000), NOTHING);
        assert_eq!(quit(&mut playback, 9000), NOTHING);
    }

    let mut playback = playing_film(keyed(1));
    position(&mut playback, 7000);
    quit(&mut playback, 10);
    assert_eq!(position(&mut playback, 30_000), NOTHING);
    assert_eq!(close(&mut playback, 20), NOTHING);
    assert_eq!(quit(&mut playback, 20), NOTHING);
}

fn key(playback: &mut Playback, key: PlayerKey, now: u64) -> Vec<String> {
    texts(&playback.key(key, ms(now)))
}

fn forward(playback: &mut Playback, now: u64) -> Vec<String> {
    key(playback, PlayerKey::Forward10, now)
}

fn back(playback: &mut Playback, now: u64) -> Vec<String> {
    key(playback, PlayerKey::Back10, now)
}

fn toggle(playback: &mut Playback, now: u64) -> Vec<String> {
    texts(&playback.toggle(ms(now)))
}

fn wake(playback: &mut Playback, now: u64) -> Vec<String> {
    texts(&playback.wake(ms(now)))
}

fn seek(time: i64) -> String {
    format!("player {:?}", Command::Seek(at(time)))
}

fn scrub(time: i64) -> String {
    format!("player {:?}", Command::Scrub(at(time)))
}

const CLOSED: [&str; 4] = ["player Pause", "cancel", "playing none", "hide"];
const ENDED: [&str; 5] = ["redraw", "player Pause", "cancel", "playing none", "hide"];

/// [`keyed`] from `time` on.
fn keyed_at(time: i64) -> OpenedFilm {
    OpenedFilm {
        position: at(time),
        ..keyed(1)
    }
}

#[test]
fn pause_seek_and_close_save() {
    let mut playback = playing_film(keyed(1));
    position(&mut playback, 7000);
    let paused = ["player Pause", &saved(7000), "render"];
    assert_eq!(toggle(&mut playback, 0), paused);
    assert_eq!(toggle(&mut playback, 0), ["player Play", "render"]);
    // Nothing is saved twice.
    assert_eq!(toggle(&mut playback, 0), ["player Pause", "render"]);
    assert_eq!(
        key(&mut playback, PlayerKey::Toggle, 0),
        ["player Play", "render"]
    );
    assert_eq!(forward(&mut playback, 1000), [seek(17_000), saved(17_000)]);
    // The 10 s count from where the seek went.
    tick(&mut playback, 1300);
    position(&mut playback, 17_000);
    assert_eq!(position(&mut playback, 26_999), NOTHING);
    assert_eq!(position(&mut playback, 27_000), [saved(27_000)]);
    assert_eq!(back(&mut playback, 2000), [seek(17_000), saved(17_000)]);
    position(&mut playback, 17_000);
    position(&mut playback, 19_000);
    tick(&mut playback, 2300);
    position(&mut playback, 19_000);
    assert_eq!(close(&mut playback, 2400)[1], saved(19_000));
    // A film that is closing takes no keys.
    assert_eq!(toggle(&mut playback, 2500), NOTHING);
    assert_eq!(forward(&mut playback, 2500), NOTHING);
}

#[test]
fn a_film_paused_while_opening_opens_paused() {
    for (presses, paused) in [(1, true), (2, false)] {
        let mut playback = Playback::new(SLIDE);
        play(&mut playback, "a.mkv", 0);
        for _ in 0..presses {
            assert_eq!(toggle(&mut playback, 0), ["render"]);
        }
        let open = format!("player open a.mkv at 5000 paused {paused}");
        assert_eq!(opened(&mut playback, 1, 0)[2], open);
    }
}

#[test]
fn skips_wait_for_the_film() {
    let mut playback = Playback::new(SLIDE);
    assert_eq!(toggle(&mut playback, 0), NOTHING, "no film");
    play(&mut playback, "a.mkv", 0);
    assert_eq!(forward(&mut playback, 0), NOTHING);
    assert_eq!(back(&mut playback, 0), NOTHING);
    assert_eq!(tick(&mut playback, 300), NOTHING, "no seek is due");
    let open = "player open a.mkv at 5000 paused false";
    assert_eq!(opened(&mut playback, 1, 300)[2], open);
}

#[test]
fn held_skips_end_in_one_seek() {
    let mut playback = playing_film(keyed(1));
    assert_eq!(forward(&mut playback, 0), [seek(15_000), saved(15_000)]);
    assert_eq!(forward(&mut playback, 100), [scrub(25_000)]);
    assert_eq!(forward(&mut playback, 200), [scrub(35_000)]);
    assert_eq!(playback.next_wake(), Some(ms(500)));
    assert_eq!(tick(&mut playback, 499), NOTHING);
    assert_eq!(tick(&mut playback, 500), [seek(35_000), saved(35_000)]);
    assert_eq!(tick(&mut playback, 900), NOTHING);
}

#[test]
fn nothing_is_saved_while_skips_run() {
    let mut playback = playing_film(keyed_at(60_000));
    back(&mut playback, 0);
    assert_eq!(back(&mut playback, 100), [scrub(40_000)]);
    assert_eq!(back(&mut playback, 200), [scrub(30_000)]);
    // Reports of places on the way, also one from before the skips.
    assert_eq!(position(&mut playback, 60_000), NOTHING);
    assert_eq!(position(&mut playback, 40_000), NOTHING);
    assert_eq!(tick(&mut playback, 500), [seek(30_000), saved(30_000)]);
    assert_eq!(position(&mut playback, 30_000), NOTHING);
    assert_eq!(position(&mut playback, 40_000), [saved(40_000)]);

    // A close during a run saves where the run went.
    let mut playback = playing_film(keyed(1));
    forward(&mut playback, 0);
    forward(&mut playback, 100);
    position(&mut playback, 24_000);
    assert_eq!(close(&mut playback, 200)[1], saved(25_000));
}

#[test]
fn a_seek_past_the_mark_marks_nothing() {
    let mut playback = playing_film(keyed_at(85_000));
    assert_eq!(forward(&mut playback, 0), [seek(95_000)]);
    assert_eq!(toggle(&mut playback, 0), ["player Pause", "render"]);
    toggle(&mut playback, 0);
    assert_eq!(position(&mut playback, 95_000), NOTHING);
    assert_eq!(position(&mut playback, 95_999), NOTHING);
    assert_eq!(close(&mut playback, 400), CLOSED);

    // An incomplete copy ends as soon as it is sought past its data.
    let mut playback = playing_film(keyed_at(85_000));
    forward(&mut playback, 0);
    assert_eq!(position(&mut playback, 95_010), NOTHING);
    assert_eq!(state(&mut playback, PlayerState::Ended, 0), ENDED);

    // Also after another skip behind the mark, here as a drag up to the end.
    let mut playback = playing_film(keyed_at(85_000));
    forward(&mut playback, 0);
    assert_eq!(forward(&mut playback, 100), [scrub(100_000)]);
    assert_eq!(tick(&mut playback, 400), [seek(100_000)]);
    assert_eq!(state(&mut playback, PlayerState::Ended, 400), ENDED);

    let mut playback = playing_film(keyed_at(85_000));
    forward(&mut playback, 0);
    forward(&mut playback, 400);
    assert_eq!(quit(&mut playback, 500), ["player Pause"]);
}

#[test]
fn playing_on_after_a_seek_past_the_mark_counts() {
    let sought = || {
        let mut playback = playing_film(keyed_at(85_000));
        forward(&mut playback, 0);
        tick(&mut playback, 300);
        assert_eq!(position(&mut playback, 95_000), NOTHING);
        assert_eq!(position(&mut playback, 96_000), NOTHING);
        playback
    };
    assert_eq!(close(&mut sought(), 400)[1], "finish 7");
    let mut playback = sought();
    assert_eq!(state(&mut playback, PlayerState::Ended, 0)[1], "finish 7");
    let mut playback = sought();
    assert_eq!(position(&mut playback, 104_999), NOTHING);
    assert_eq!(position(&mut playback, 105_000), ["finish 7"]);
}

#[test]
fn a_seek_inside_the_credits_takes_nothing_back() {
    // It played past the mark before the skip.
    let mut playback = playing_film(keyed_at(85_000));
    position(&mut playback, 91_000);
    assert_eq!(forward(&mut playback, 0), [seek(100_000)]);
    assert_eq!(state(&mut playback, PlayerState::Ended, 0)[1], "finish 7");

    // A skip to just before the mark counts as soon as the mark is there.
    let mut playback = playing_film(keyed_at(79_500));
    assert_eq!(forward(&mut playback, 0), [seek(89_500), saved(89_500)]);
    tick(&mut playback, 300);
    position(&mut playback, 89_500);
    position(&mut playback, 90_200);
    assert_eq!(close(&mut playback, 400)[1], "finish 7");
}

#[test]
fn waking_shows_the_controls() {
    let mut playback = Playback::new(SLIDE);
    assert_eq!(wake(&mut playback, 0), NOTHING, "no film");
    play(&mut playback, "a.mkv", 0);
    assert_eq!(wake(&mut playback, 2000), ["render"], "the spinner is due");
    opened(&mut playback, 1, 2000);
    state(&mut playback, PlayerState::Playing, 2000);
    assert_eq!(tick(&mut playback, 6000), ["render"]);
    assert_eq!(wake(&mut playback, 7000), ["render"]);
    assert!(playback.view(ms(7000)).unwrap().controls);
}

#[test]
fn the_slide_can_change() {
    let mut playback = playing();
    playback.set_slide(STOP_AT_ONCE);
    assert!(close(&mut playback, 10).contains(&"player Stop".to_owned()));
}

fn media(playback: &mut Playback, command: MediaCommand, now: u64) -> Vec<String> {
    texts(&playback.on_media(command, ms(now)))
}

/// A media seek by this many milliseconds.
fn by(millis: i64) -> MediaCommand {
    MediaCommand::SeekRelative(millis * 1000)
}

fn to(millis: u64) -> MediaCommand {
    MediaCommand::SeekAbsolute(ms(millis))
}

#[test]
fn media_commands_do_what_the_keys_do() {
    use MediaCommand::{Next, Pause, Play, Previous, Quit, Raise, Stop, TogglePlayPause};
    let mut playback = playing_film(keyed(1));
    position(&mut playback, 7000);
    assert_eq!(media(&mut playback, Play, 0), NOTHING, "it plays already");
    let paused = ["player Pause", &saved(7000), "render"];
    assert_eq!(media(&mut playback, Pause, 0), paused);
    assert_eq!(media(&mut playback, Pause, 0), NOTHING, "paused already");
    assert_eq!(media(&mut playback, Play, 0), ["player Play", "render"]);
    assert_eq!(
        media(&mut playback, TogglePlayPause, 0),
        ["player Pause", "render"]
    );
    assert_eq!(
        media(&mut playback, TogglePlayPause, 0),
        ["player Play", "render"]
    );
    for command in [Next, Previous, Raise, Quit] {
        assert_eq!(media(&mut playback, command, 0), NOTHING, "{command:?}");
    }
    let forward = [seek(12_000), saved(12_000)];
    assert_eq!(media(&mut playback, by(5000), 0), forward);
    assert_eq!(
        media(&mut playback, by(-1500), 0),
        [seek(10_500), saved(10_500)]
    );
    assert_eq!(tick(&mut playback, 6000), ["render"], "the controls hide");
    assert_eq!(
        media(&mut playback, to(40_000), 7000),
        [seek(40_000), saved(40_000), "render".to_owned()]
    );
    assert_eq!(media(&mut playback, Stop, 7000), CLOSED);
    assert_eq!(media(&mut playback, Play, 7000), NOTHING);
    assert_eq!(media(&mut playback, by(5000), 7000), NOTHING);
}

#[test]
fn media_seeks_stay_inside_the_film() {
    let mut playback = playing_film(keyed(1));
    assert_eq!(media(&mut playback, by(-60_000), 0), [seek(0), saved(0)]);
    // Past the mark, so nothing is saved, and nothing is marked by it.
    let end = MediaCommand::SeekRelative(i64::MAX);
    assert_eq!(media(&mut playback, end, 0), [seek(100_000)]);
    assert_eq!(state(&mut playback, PlayerState::Ended, 0), ENDED);

    let mut playback = playing_film(keyed(1));
    let start = MediaCommand::SeekRelative(i64::MIN);
    assert_eq!(media(&mut playback, start, 0), [seek(0), saved(0)]);
    let far = MediaCommand::SeekAbsolute(Duration::MAX);
    assert_eq!(media(&mut playback, far, 0), [seek(100_000)]);

    // Without a length the engine sets the limit.
    let mut playback = playing_film(OpenedFilm {
        length: None,
        ..keyed(1)
    });
    assert_eq!(
        media(&mut playback, to(200_000), 0),
        [seek(200_000), saved(200_000)]
    );
}

#[test]
fn media_keys_while_a_film_opens_only_pause_and_play() {
    let mut playback = Playback::new(SLIDE);
    assert_eq!(media(&mut playback, MediaCommand::Pause, 0), NOTHING);
    play(&mut playback, "a.mkv", 0);
    assert_eq!(media(&mut playback, by(5000), 0), NOTHING);
    assert_eq!(media(&mut playback, MediaCommand::Pause, 0), ["render"]);
    let open = "player open a.mkv at 5000 paused true";
    assert_eq!(opened(&mut playback, 1, 0)[2], open);
}

#[test]
fn a_report_from_before_a_seek_does_not_count() {
    // Past the mark and back: a report that still waited lies 10 s ahead of where the seek went.
    let mut playback = playing_film(keyed_at(85_000));
    assert_eq!(forward(&mut playback, 0), [seek(95_000)]);
    tick(&mut playback, 300);
    position(&mut playback, 95_000);
    assert_eq!(back(&mut playback, 400), [seek(85_000)]);
    assert_eq!(position(&mut playback, 95_500), NOTHING);
    assert_eq!(close(&mut playback, 500), CLOSED);

    // Before the mark it would write the old place over the new one, and the next skip would start from it.
    let mut playback = playing_film(keyed_at(60_000));
    assert_eq!(back(&mut playback, 0), [seek(50_000), saved(50_000)]);
    assert_eq!(position(&mut playback, 60_100), NOTHING);
    tick(&mut playback, 300);
    assert_eq!(back(&mut playback, 1000), [seek(40_000), saved(40_000)]);
}

#[test]
fn a_state_ends_the_wait_for_the_place_of_a_seek() {
    // A newer report can take the place of the one of the seek before it is taken.
    let mut playback = playing_film(keyed(1));
    forward(&mut playback, 0);
    state(&mut playback, PlayerState::Playing, 0);
    assert_eq!(position(&mut playback, 25_000), [saved(25_000)]);
}

#[test]
fn a_seek_that_is_never_answered_holds_saving_up_for_four_reports() {
    let mut playback = playing_film(keyed(1));
    forward(&mut playback, 0);
    for time in [25_000, 25_250, 25_500, 25_750] {
        assert_eq!(position(&mut playback, time), NOTHING, "{time}");
    }
    assert_eq!(position(&mut playback, 26_000), [saved(26_000)]);
}

#[test]
fn a_media_seek_ends_a_run_of_skips() {
    let mut playback = playing_film(keyed_at(50_000));
    toggle(&mut playback, 0);
    forward(&mut playback, 0);
    assert_eq!(forward(&mut playback, 100), [scrub(70_000)]);
    let sought = media(&mut playback, to(20_000), 200);
    assert_eq!(sought, [seek(20_000), saved(20_000)]);
    assert_eq!(tick(&mut playback, 600), NOTHING, "the skips do not win");
    assert_eq!(forward(&mut playback, 1000), [seek(30_000), saved(30_000)]);
}

/// What the system is told of the film of [`keyed`].
fn told_of(status: &str, time: i64, awake: bool) -> [String; 1] {
    [format!(
        "a.mkv (Films) {status} at {time} of Some(100) awake {awake}"
    )]
}

#[test]
fn the_system_is_told_what_plays() {
    let strings = Strings::english();
    let mut playback = Playback::new(SLIDE);
    let actions = playback.play(video("a.mkv"), &strings, ms(0));
    assert_eq!(told(&actions), NOTHING, "nothing is open yet");
    let actions = playback.opened(Ok(Box::new(keyed(1))), &strings, ms(0));
    assert_eq!(told(&actions), told_of("Playing", 5000, true));
    let mut report = |event| told(&playback.on_player(event, ms(0)));
    let position = PlayerEvent::Position(at(6000));
    assert_eq!(report(position), told_of("Playing", 6000, true));
    assert_eq!(report(position), NOTHING, "the same again");
    assert_eq!(report(PlayerEvent::Picture), NOTHING);

    let actions = playback.play(video("b.mkv"), &strings, ms(0));
    assert_eq!(told(&actions), ["no film"]);
    let actions = playback.opened(Ok(Box::new(film(2))), &strings, ms(0));
    let second = "a.mkv (Films) Playing at 5000 of None awake true";
    assert_eq!(told(&actions), [second]);
    assert_eq!(told(&playback.close(ms(0))), ["no film"]);
    assert_eq!(told(&playback.tick(false, ms(450))), NOTHING);
}

#[test]
fn the_computer_stays_awake_only_while_playing() {
    let mut playback = playing_film(keyed(1));
    let mut report = |state| told(&playback.on_player(PlayerEvent::State(state), ms(0)));
    // Waiting for data and seeking are part of playing.
    assert_eq!(report(PlayerState::Buffering), NOTHING);
    assert_eq!(report(PlayerState::Seeking), NOTHING);
    let pause = told(&playback.toggle(ms(0)));
    assert_eq!(pause, told_of("Paused", 5000, false));
    let resume = told(&playback.toggle(ms(0)));
    assert_eq!(resume, told_of("Playing", 5000, true));

    let ends = [
        PlayerState::Ended,
        PlayerState::Error(PlaybackError::InvalidData),
        PlayerState::Error(PlaybackError::Failed),
    ];
    for end in ends {
        let mut playback = playing_film(keyed(1));
        let actions = playback.on_player(PlayerEvent::State(end), ms(0));
        assert_eq!(told(&actions), ["no film"], "{end:?}");
    }
    let mut playback = playing_film(keyed(1));
    assert_eq!(told(&playback.quit(ms(0))), ["no film"]);

    // A film that is paused while it opens is open and paused.
    let mut playback = Playback::new(SLIDE);
    play(&mut playback, "a.mkv", 0);
    assert_eq!(told(&playback.toggle(ms(0))), NOTHING);
    let actions = playback.opened(Ok(Box::new(keyed(1))), &Strings::english(), ms(0));
    assert_eq!(told(&actions), told_of("Paused", 5000, false));
}
