use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use koma_core::{ItemId, ScanNow, SourceId, SourceNow, SourceState, SourcesNow, VPath};
use koma_ui::data::{
    FilesData, FolderData, FolderListing, LibraryData, ScanSummary, SettingsData, SourceKind,
    SourceTile, TitleRow, VideoRow,
};

use super::*;

fn sources_snapshot(revision: u64, state: SourceState) -> SourcesNow {
    SourcesNow {
        revision,
        sources: vec![SourceNow {
            id: SourceId(1),
            state,
            scan: ScanNow::No,
            hourly: false,
        }],
    }
}

fn summary(source: u64, added: usize) -> ScanSummary {
    ScanSummary {
        source: SourceId(source),
        available: true,
        added,
        returned: 0,
        missing: 0,
        complete: true,
    }
}

#[test]
fn many_updates_wake_once() {
    let wakes = Arc::new(AtomicUsize::new(0));
    let outbox = Outbox::new({
        let wakes = Arc::clone(&wakes);
        move || {
            wakes.fetch_add(1, Ordering::Relaxed);
        }
    });
    outbox.put(|u| u.library_changed = true);
    outbox.put(|u| {
        u.retry.insert(ItemId(1));
    });
    outbox.put_sources(sources_snapshot(1, SourceState::Connected));
    outbox.put(|u| u.push_message(Message::Damaged));
    assert_eq!(wakes.load(Ordering::Relaxed), 1);

    let taken = outbox.take();
    assert!(taken.library_changed);
    assert!(taken.retry.contains(&ItemId(1)));
    assert_eq!(taken.sources.unwrap().revision, 1);
    assert_eq!(taken.messages, vec![Message::Damaged]);
}

#[test]
fn an_update_during_take_wakes_again() {
    let wakes = Arc::new(AtomicUsize::new(0));
    let outbox = Outbox::new({
        let wakes = Arc::clone(&wakes);
        move || {
            wakes.fetch_add(1, Ordering::Relaxed);
        }
    });
    outbox.put(|u| u.library_changed = true);
    assert_eq!(wakes.load(Ordering::Relaxed), 1);

    let first = outbox.take();
    assert!(first.library_changed);

    outbox.put(|u| {
        u.retry.insert(ItemId(2));
    });
    assert_eq!(wakes.load(Ordering::Relaxed), 2);
    let second = outbox.take();
    assert!(!second.library_changed);
    assert!(second.retry.contains(&ItemId(2)));
}

#[test]
fn the_latest_of_a_kind_wins() {
    let outbox = Outbox::new(|| {});
    let tile = |id: u64, name: &str| SourceTile {
        id: SourceId(id),
        kind: SourceKind::Local,
        name: name.to_owned(),
        items: 1,
    };
    outbox.put(|u| {
        u.files = Some(FilesData {
            visit: 1,
            sources: vec![tile(1, "One")],
            favourites: Vec::new(),
        });
        u.library = Some(LibraryData {
            visit: 1,
            films: 1,
            episodes: 0,
            others: 0,
            review: 0,
            updated: None,
            sources: Vec::new(),
            folders: Vec::new(),
        });
        u.settings = Some(SettingsData {
            offline: false,
            notice_seen: false,
        });
    });
    outbox.put(|u| {
        u.files = Some(FilesData {
            visit: 2,
            sources: vec![tile(2, "Two")],
            favourites: Vec::new(),
        });
        u.library = Some(LibraryData {
            visit: 2,
            films: 5,
            episodes: 0,
            others: 0,
            review: 0,
            updated: None,
            sources: Vec::new(),
            folders: Vec::new(),
        });
        u.settings = Some(SettingsData {
            offline: true,
            notice_seen: true,
        });
    });
    let taken = outbox.take();
    assert_eq!(taken.files.unwrap().visit, 2);
    assert_eq!(taken.library.unwrap().visit, 2);
    assert_eq!(
        taken.settings,
        Some(SettingsData {
            offline: true,
            notice_seen: true,
        })
    );
}

#[test]
fn an_older_snapshot_never_replaces_a_newer_one() {
    let wakes = Arc::new(AtomicUsize::new(0));
    let outbox = Outbox::new({
        let wakes = Arc::clone(&wakes);
        move || {
            wakes.fetch_add(1, Ordering::Relaxed);
        }
    });
    // Newer snapshot still waiting.
    outbox.put_sources(sources_snapshot(5, SourceState::Connected));
    outbox.put_sources(sources_snapshot(4, SourceState::Away));
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    assert_eq!(
        outbox.take().sources,
        Some(sources_snapshot(5, SourceState::Connected))
    );

    // Newer snapshot already taken.
    outbox.put_sources(sources_snapshot(3, SourceState::Empty));
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    assert_eq!(outbox.take().sources, None);

    // Higher revision with different state replaces it.
    outbox.put_sources(sources_snapshot(6, SourceState::Away));
    assert_eq!(wakes.load(Ordering::Relaxed), 2);
    assert_eq!(
        outbox.take().sources,
        Some(sources_snapshot(6, SourceState::Away))
    );
}

#[test]
fn equal_states_wake_nobody() {
    let wakes = Arc::new(AtomicUsize::new(0));
    let outbox = Outbox::new({
        let wakes = Arc::clone(&wakes);
        move || {
            wakes.fetch_add(1, Ordering::Relaxed);
        }
    });
    outbox.put_sources(sources_snapshot(2, SourceState::Connected));
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    let _ = outbox.take();

    // Equal states at a higher revision advance the revision watermark without waking.
    outbox.put_sources(sources_snapshot(3, SourceState::Connected));
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    assert_eq!(outbox.take().sources, None);

    // Revision 2 is now older than the watermark 3 and must be dropped even with different state.
    outbox.put_sources(sources_snapshot(2, SourceState::Away));
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    assert_eq!(outbox.take().sources, None);
}

#[test]
fn both_halves_of_a_folder_arrive() {
    let folder = FolderData {
        visit: 7,
        titles: vec![TitleRow {
            item: ItemId(1),
            title: "Glass".to_owned(),
            year: Some(2020),
        }],
        videos: vec![VideoRow {
            path: VPath::new(SourceId(1), "Glass.mkv").unwrap(),
            item: ItemId(1),
        }],
    };
    let listing = FolderListing {
        visit: 7,
        folders: vec![VPath::new(SourceId(1), "Sub").unwrap()],
    };

    // Order 1: folder then listing, one take.
    let outbox = Outbox::new(|| {});
    outbox.put(|u| u.folder = Some(folder.clone()));
    outbox.put(|u| u.listing = Some(listing.clone()));
    let taken = outbox.take();
    assert_eq!(taken.folder.as_ref(), Some(&folder));
    assert_eq!(taken.listing.as_ref(), Some(&listing));

    // Order 2: listing then folder, two takes.
    outbox.put(|u| u.listing = Some(listing.clone()));
    let first = outbox.take();
    assert_eq!(first.folder, None);
    assert_eq!(first.listing.as_ref(), Some(&listing));
    outbox.put(|u| u.folder = Some(folder.clone()));
    let second = outbox.take();
    assert_eq!(second.folder.as_ref(), Some(&folder));
    assert_eq!(second.listing, None);
}

#[test]
fn nine_messages_keep_the_last_eight() {
    let outbox = Outbox::new(|| {});
    outbox.put(|u| {
        for i in 1..=9 {
            u.push_message(Message::ScanDone(summary(i, i as usize)));
        }
    });
    let taken = outbox.take();
    assert_eq!(taken.messages.len(), MAX_MESSAGES);
    assert_eq!(taken.messages[0], Message::ScanDone(summary(2, 2)));
    assert_eq!(taken.messages[7], Message::ScanDone(summary(9, 9)));

    // Direct pushes also normalize and deduplicate by kind/source.
    outbox.put(|u| {
        u.messages.push(Message::ScanDone(summary(1, 1)));
        u.messages.push(Message::ScanDone(summary(1, 5)));
        u.messages.push(Message::SourceAdded("Alpha".to_owned()));
        u.messages.push(Message::SourceAdded("Alpha".to_owned()));
        u.messages.push(Message::SourceRemoved("Beta".to_owned()));
        u.messages.push(Message::SourceRemoved("Beta".to_owned()));
        u.messages.push(Message::Refreshing(1));
        u.messages.push(Message::Refreshing(4));
        u.messages.push(Message::CannotSave);
        u.messages.push(Message::CannotSave);
        u.messages.push(Message::Damaged);
        u.messages.push(Message::Damaged);
        u.messages.push(Message::NotWatched(SourceId(3)));
        u.messages.push(Message::NotWatched(SourceId(3)));
        u.messages.push(Message::NotWatched(SourceId(4)));
        u.messages.push(Message::SourceAdded("Gamma".to_owned()));
        u.messages.push(Message::SourceRemoved("Delta".to_owned()));
    });
    let messages = outbox.take().messages;
    assert_eq!(messages.len(), MAX_MESSAGES);
    assert_eq!(
        messages,
        vec![
            Message::SourceRemoved("Beta".to_owned()),
            Message::Refreshing(4),
            Message::CannotSave,
            Message::Damaged,
            Message::NotWatched(SourceId(3)),
            Message::NotWatched(SourceId(4)),
            Message::SourceAdded("Gamma".to_owned()),
            Message::SourceRemoved("Delta".to_owned()),
        ]
    );
    // Also exercise `push_message` deduplication directly and Debug redaction.
    let mut updates = Updates::default();
    updates.push_message(Message::SourceAdded("SecretDrive".to_owned()));
    updates.push_message(Message::SourceAdded("SecretDrive".to_owned()));
    updates.push_message(Message::SourceRemoved("SecretOther".to_owned()));
    updates.push_message(Message::ScanDone(summary(1, 2)));
    updates.push_message(Message::Refreshing(3));
    updates.push_message(Message::CannotSave);
    updates.push_message(Message::Damaged);
    updates.push_message(Message::NotWatched(SourceId(9)));
    assert_eq!(updates.messages.len(), 7);
    let shown = format!("{:?}", updates.messages);
    assert!(!shown.to_lowercase().contains("secret"), "{shown}");
    assert!(shown.contains("ScanDone"), "{shown}");
    assert!(shown.contains("Refreshing(3)"), "{shown}");
    assert!(shown.contains("CannotSave"), "{shown}");
    assert!(shown.contains("Damaged"), "{shown}");
    assert!(shown.contains("NotWatched(SourceId(9))"), "{shown}");
}
