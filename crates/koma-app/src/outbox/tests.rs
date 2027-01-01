use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, Weak, mpsc};
use std::thread;
use std::time::Duration;

use koma_core::{
    Card, CardKind, ItemId, ItemState, Progress, ScanNow, SourceId, SourceNow, SourceState,
    SourcesNow, TitleKind, VPath,
};
use koma_ui::data::{
    FilesData, FolderData, FolderListing, LibraryData, ScanSummary, SettingsData, SourceKind,
    SourceTile, TitleData, TitlesCardsData, TitlesGenresData, TitlesListData, VideoRow,
};

use super::*;

/// An outbox and the number of times it has woken the interface.
fn counting() -> (Outbox, Arc<AtomicUsize>) {
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&wakes);
    let outbox = Outbox::new(move || {
        counted.fetch_add(1, Ordering::Relaxed);
    });
    (outbox, wakes)
}

fn states(revision: u64, state: SourceState) -> SourcesNow {
    SourcesNow {
        revision,
        sources: vec![SourceNow {
            id: SourceId(7),
            state,
            scan: ScanNow::No,
            hourly: false,
        }],
    }
}

fn summary(source: i64, added: usize) -> ScanSummary {
    ScanSummary {
        source: SourceId(source),
        available: true,
        added,
        returned: 0,
        missing: 0,
        complete: true,
    }
}

fn files(visit: u64) -> FilesData {
    FilesData {
        visit,
        sources: vec![SourceTile {
            id: SourceId(7),
            kind: SourceKind::Local,
            name: "Attic".to_owned(),
            items: 5,
        }],
        favourites: Vec::new(),
    }
}

fn folder(visit: u64) -> FolderData {
    FolderData {
        visit,
        folders: Vec::new(),
        titles: vec![TitleData {
            card: Card {
                id: ItemId(7),
                kind: CardKind::Film,
                key: None,
                title: "Glass".to_owned(),
                show_title: None,
                year: Some(2020),
                state: ItemState::default(),
                progress: Progress::Unwatched,
                poster: None,
                backdrop: None,
                blurhash: None,
                wash: None,
                length: None,
                rating_tenths: None,
                genres: Vec::new(),
            },
            placeholder: None,
        }],
        videos: vec![VideoRow {
            path: VPath::new(SourceId(3), "Glass.mkv").unwrap(),
            item: ItemId(7),
        }],
    }
}

fn listing(visit: u64) -> FolderListing {
    FolderListing {
        visit,
        folders: vec![VPath::new(SourceId(3), "Extras").unwrap()],
    }
}

fn library(visit: u64) -> LibraryData {
    LibraryData {
        visit,
        films: 7,
        episodes: 3,
        others: 5,
        review: 0,
        updated: None,
        sources: Vec::new(),
        folders: Vec::new(),
    }
}

fn settings(offline: bool) -> SettingsData {
    SettingsData {
        offline,
        notice_seen: true,
    }
}

fn titles_list(request: u64) -> TitlesListData {
    TitlesListData {
        visit: 4,
        request,
        kind: TitleKind::Film,
        ids: vec![ItemId(7), ItemId(3)],
    }
}

fn titles_genres(request: u64) -> TitlesGenresData {
    TitlesGenresData {
        visit: 4,
        request,
        kind: TitleKind::Show,
        names: vec!["Secret genre".to_owned()],
    }
}

fn titles_cards(request: u64) -> TitlesCardsData {
    TitlesCardsData {
        request,
        kind: TitleKind::Film,
        cards: folder(4).titles,
    }
}

fn say(outbox: &Outbox, message: Message) {
    outbox.put(|u| u.messages.push(message));
}

#[test]
fn many_updates_wake_once() {
    let (outbox, wakes) = counting();
    outbox.put(|u| u.library_changed = true);
    for item in [7, 3, 7] {
        outbox.put(|u| {
            u.retry.insert(ItemId(item));
        });
    }
    outbox.put_sources(states(1, SourceState::Connected));
    say(&outbox, Message::Damaged);
    assert_eq!(wakes.load(Ordering::Relaxed), 1);

    let expected = Updates {
        sources: Some(states(1, SourceState::Connected)),
        library_changed: true,
        retry: BTreeSet::from([ItemId(3), ItemId(7)]),
        messages: vec![Message::Damaged],
        ..Updates::default()
    };
    assert_eq!(outbox.take(), expected);
    assert_eq!(outbox.take(), Updates::default());
}

#[test]
fn an_update_during_take_wakes_again() {
    let (outbox, wakes) = counting();
    // The wake-up gets lost: nobody takes. What comes next wakes nobody.
    outbox.put(|u| u.library_changed = true);
    outbox.put(|u| {
        u.retry.insert(ItemId(5));
    });
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    // A page opens and takes although nothing woke it: all of it arrives.
    let expected = Updates {
        library_changed: true,
        retry: BTreeSet::from([ItemId(5)]),
        ..Updates::default()
    };
    assert_eq!(outbox.take(), expected);

    outbox.put(|u| u.settings = Some(settings(true)));
    assert_eq!(wakes.load(Ordering::Relaxed), 2);
    assert_eq!(outbox.take().settings, Some(settings(true)));

    outbox.put_sources(states(1, SourceState::Away));
    assert_eq!(wakes.load(Ordering::Relaxed), 3);
}

#[test]
fn a_wake_may_call_the_outbox() {
    let slot: Arc<OnceLock<Weak<Outbox>>> = Arc::default();
    let (seen, taken) = mpsc::channel();
    let wakes = Arc::new(AtomicUsize::new(0));
    let outbox = Arc::new(Outbox::new({
        let slot = Arc::clone(&slot);
        let wakes = Arc::clone(&wakes);
        move || {
            // Only the first wake calls back; its own change wakes again.
            if wakes.fetch_add(1, Ordering::Relaxed) == 0 {
                let outbox = slot.get().and_then(Weak::upgrade).unwrap();
                seen.send(outbox.take()).unwrap();
                outbox.put(|u| u.library_changed = true);
            }
        }
    }));
    slot.set(Arc::downgrade(&outbox)).unwrap();

    // On a thread of its own: a wake under the lock would never return.
    let (done, ended) = mpsc::channel();
    let caller = Arc::clone(&outbox);
    thread::spawn(move || {
        caller.put_sources(states(1, SourceState::Away));
        done.send(()).unwrap();
    });
    ended
        .recv_timeout(Duration::from_secs(10))
        .expect("the wake-up deadlocked");

    let first = taken.try_recv().unwrap();
    assert_eq!(first.sources, Some(states(1, SourceState::Away)));
    assert_eq!(wakes.load(Ordering::Relaxed), 2);
    assert!(outbox.take().library_changed);
}

#[test]
fn the_latest_of_a_kind_wins() {
    let (outbox, _) = counting();
    for (revision, visit, offline, state) in [
        (1, 3, false, SourceState::Away),
        (2, 7, true, SourceState::Empty),
    ] {
        outbox.put_sources(states(revision, state));
        outbox.put_listing(listing(visit));
        outbox.put(|u| {
            u.files = Some(files(visit));
            u.folder = Some(folder(visit));
            u.library = Some(library(visit));
            u.settings = Some(settings(offline));
        });
    }
    let expected = Updates {
        sources: Some(states(2, SourceState::Empty)),
        files: Some(files(7)),
        folder: Some(folder(7)),
        listing: Some(listing(7)),
        library: Some(library(7)),
        settings: Some(settings(true)),
        ..Updates::default()
    };
    assert_eq!(outbox.take(), expected);
}

#[test]
fn an_older_snapshot_never_replaces_a_newer_one() {
    let (outbox, wakes) = counting();
    // The newer one still waits.
    outbox.put_sources(states(5, SourceState::Connected));
    outbox.put_sources(states(4, SourceState::Away));
    assert_eq!(
        outbox.take().sources,
        Some(states(5, SourceState::Connected))
    );

    // The newer one was taken already.
    outbox.put_sources(states(3, SourceState::Empty));
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    assert_eq!(outbox.take().sources, None);

    // The same revision is not older.
    outbox.put_sources(states(5, SourceState::Away));
    assert_eq!(wakes.load(Ordering::Relaxed), 2);
    assert_eq!(outbox.take().sources, Some(states(5, SourceState::Away)));
}

#[test]
fn equal_states_wake_nobody() {
    let (outbox, wakes) = counting();
    outbox.put_sources(states(2, SourceState::Connected));
    assert_eq!(
        outbox.take().sources,
        Some(states(2, SourceState::Connected))
    );

    outbox.put_sources(states(5, SourceState::Connected));
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    assert_eq!(outbox.take().sources, None);

    // The equal one still counts as the last: what was made before it is too old.
    outbox.put_sources(states(3, SourceState::Away));
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    assert_eq!(outbox.take().sources, None);

    // The same while one waits.
    outbox.put_sources(states(6, SourceState::Empty));
    outbox.put_sources(states(8, SourceState::Empty));
    outbox.put_sources(states(7, SourceState::Away));
    assert_eq!(wakes.load(Ordering::Relaxed), 2);
    let waiting = outbox.take().sources.unwrap();
    assert_eq!(waiting.sources, states(8, SourceState::Empty).sources);
}

#[test]
fn an_older_visit_never_replaces_a_waiting_listing() {
    let listing_of = |visit, name| FolderListing {
        visit,
        folders: vec![VPath::new(SourceId(3), name).unwrap()],
    };
    let (outbox, wakes) = counting();
    // A higher visit replaces.
    outbox.put_listing(listing_of(7, "Extras"));
    outbox.put_listing(listing_of(8, "Trailers"));
    assert_eq!(outbox.take().listing, Some(listing_of(8, "Trailers")));

    // A lower one is dropped while the higher one waits.
    outbox.put_listing(listing_of(8, "Trailers"));
    outbox.put_listing(listing_of(7, "Extras"));
    assert_eq!(outbox.take().listing, Some(listing_of(8, "Trailers")));

    // The same visit replaces.
    outbox.put_listing(listing_of(8, "Trailers"));
    outbox.put_listing(listing_of(8, "Shorts"));
    assert_eq!(outbox.take().listing, Some(listing_of(8, "Shorts")));

    // Once the higher one was taken, the interface is who drops the lower one.
    outbox.put_listing(listing_of(7, "Extras"));
    assert_eq!(outbox.take().listing, Some(listing_of(7, "Extras")));
    assert_eq!(wakes.load(Ordering::Relaxed), 4);
}

#[test]
fn both_halves_of_a_folder_arrive() {
    /// How one half is put, and what a take gives that has only this half.
    type Half = (fn(&Outbox), fn() -> Updates);
    let library_half: Half = (
        |outbox| outbox.put(|u| u.folder = Some(folder(7))),
        || Updates {
            folder: Some(folder(7)),
            ..Updates::default()
        },
    );
    let disk_half: Half = (
        |outbox| outbox.put_listing(listing(7)),
        || Updates {
            listing: Some(listing(7)),
            ..Updates::default()
        },
    );
    for [first, second] in [[library_half, disk_half], [disk_half, library_half]] {
        let (outbox, _) = counting();
        first.0(&outbox);
        second.0(&outbox);
        let both = Updates {
            folder: Some(folder(7)),
            listing: Some(listing(7)),
            ..Updates::default()
        };
        assert_eq!(outbox.take(), both);

        first.0(&outbox);
        assert_eq!(outbox.take(), first.1());
        second.0(&outbox);
        assert_eq!(outbox.take(), second.1());
    }
}

#[test]
fn nine_messages_keep_the_last_eight() {
    let sources = [7, 3, 5, 9, 1, 8, 2, 6, 4];
    let messages = |skip| -> Vec<Message> {
        sources
            .iter()
            .skip(skip)
            .map(|&id| Message::NotWatched(SourceId(id)))
            .collect()
    };
    let (outbox, _) = counting();
    for message in messages(0) {
        say(&outbox, message);
    }
    assert_eq!(outbox.take().messages, messages(1));

    // Nine in one change are cut the same way.
    outbox.put(|u| u.messages.extend(messages(0)));
    assert_eq!(outbox.take().messages, messages(1));
}

#[test]
fn a_message_replaces_the_older_one_of_its_kind_and_source() {
    let added = |name: &str| Message::SourceAdded(name.to_owned());
    let removed = |name: &str| Message::SourceRemoved(name.to_owned());
    let pairs = [
        (
            Message::ScanDone(summary(7, 3)),
            Message::ScanDone(summary(7, 5)),
        ),
        (added("Attic"), added("Attic")),
        (removed("Attic"), removed("Attic")),
        (Message::Refreshing(7), Message::Refreshing(3)),
        (Message::CannotSave, Message::CannotSave),
        (Message::Damaged, Message::Damaged),
        (
            Message::NotWatched(SourceId(7)),
            Message::NotWatched(SourceId(7)),
        ),
    ];
    for (older, newer) in pairs {
        let (outbox, _) = counting();
        say(&outbox, older);
        say(&outbox, newer.clone());
        assert_eq!(outbox.take().messages, [newer]);
    }

    let others = [
        [
            Message::ScanDone(summary(7, 3)),
            Message::ScanDone(summary(3, 3)),
        ],
        [added("Attic"), added("Cellar")],
        [removed("Attic"), removed("Cellar")],
        [added("Attic"), removed("Attic")],
        [
            Message::NotWatched(SourceId(7)),
            Message::NotWatched(SourceId(3)),
        ],
        [Message::CannotSave, Message::Damaged],
    ];
    for both in others {
        let (outbox, _) = counting();
        outbox.put(|u| u.messages.extend(both.clone()));
        assert_eq!(outbox.take().messages, both);
    }
}

#[test]
fn a_replaced_message_pushes_no_other_out() {
    let (outbox, _) = counting();
    for source in [7, 3, 5, 9, 1, 8, 2, 6] {
        say(&outbox, Message::ScanDone(summary(source, 1)));
    }
    say(&outbox, Message::ScanDone(summary(5, 2)));
    let expected: Vec<Message> = [
        (7, 1),
        (3, 1),
        (9, 1),
        (1, 1),
        (8, 1),
        (2, 1),
        (6, 1),
        (5, 2),
    ]
    .map(|(source, added)| Message::ScanDone(summary(source, added)))
    .into();
    assert_eq!(outbox.take().messages, expected);
}

#[test]
fn picked_folder_debug_is_redacted() {
    let chosen = format!(
        "{:?}",
        PickedFolder::Chosen {
            path: "/secret/Movies".to_owned(),
            default_name: "Movies".to_owned(),
        }
    );
    assert_eq!(chosen, "Chosen(..)");
    assert_eq!(format!("{:?}", PickedFolder::Cancelled), "Cancelled");
}

#[test]
fn no_name_is_shown_for_debugging() {
    let shown = format!(
        "{:?}",
        [
            Message::SourceAdded("Secret".to_owned()),
            Message::SourceRemoved("Secret".to_owned()),
            Message::ScanDone(summary(7, 3)),
            Message::Refreshing(5),
            Message::CannotRefresh,
            Message::LibraryNotSaved,
            Message::CannotSave,
            Message::Damaged,
            Message::NotWatched(SourceId(3)),
            Message::CannotPickFolder,
            Message::FolderRefused(crate::new_source::Refused::WholeSystem),
            Message::FolderRefused(crate::new_source::Refused::InsideSource(SourceId(4))),
        ]
    );
    assert!(!shown.contains("Secret"), "{shown}");
    for part in [
        "SourceAdded",
        "SourceRemoved",
        "added: 3",
        "Refreshing(5)",
        "CannotRefresh",
        "LibraryNotSaved",
        "CannotSave",
        "Damaged",
        "NotWatched(SourceId(3))",
        "CannotPickFolder",
        "FolderRefused(WholeSystem)",
        "FolderRefused(InsideSource(SourceId(4)))",
    ] {
        assert!(shown.contains(part), "{shown}");
    }
}

#[test]
fn a_change_that_panics_leaves_the_outbox_usable() {
    let (outbox, wakes) = counting();
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        outbox.put(|_| panic!("a change that fails"));
    }));
    assert!(panicked.is_err());
    outbox.put(|u| u.library_changed = true);
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    assert!(outbox.take().library_changed);
}

#[test]
fn each_titles_read_has_a_slot_of_its_own_and_the_latest_wins() {
    let (outbox, wakes) = counting();
    for request in [1, 2] {
        outbox.put(|u| u.titles_list = Some(titles_list(request)));
        outbox.put(|u| u.titles_genres = Some(titles_genres(request)));
        outbox.put(|u| u.titles_cards = Some(titles_cards(request)));
    }
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    let expected = Updates {
        titles_list: Some(titles_list(2)),
        titles_genres: Some(titles_genres(2)),
        titles_cards: Some(titles_cards(2)),
        ..Updates::default()
    };
    assert_eq!(outbox.take(), expected);
    assert_eq!(outbox.take(), Updates::default());
    outbox.put(|u| u.titles_list = Some(titles_list(3)));
    assert_eq!(wakes.load(Ordering::Relaxed), 2);
}

#[test]
fn what_waits_for_a_titles_page_is_not_shown_for_debugging() {
    let updates = Updates {
        titles_list: Some(titles_list(1)),
        titles_genres: Some(titles_genres(1)),
        titles_cards: Some(titles_cards(1)),
        ..Updates::default()
    };
    let shown = format!("{updates:?}");
    assert!(
        !shown.contains("Secret") && !shown.contains("Glass"),
        "{shown}"
    );
    assert!(shown.contains("TitlesCardsData"), "{shown}");
}
