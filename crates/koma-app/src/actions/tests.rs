use std::time::Duration;

use koma_core::{
    Card, CardKind, ItemId, ItemState, Progress, ScanNow, SourceId, SourceNow, SourceState,
    SourcesNow, VPath,
};
use koma_ui::add_files::ADD_FILES_SHEET;
use koma_ui::confirm::{CONFIRM_SHEET, ConfirmKind};
use koma_ui::data::{
    FilesData, FolderData, FolderListing, LibraryData, ScanSummary, SettingsData, SourceKind,
    SourceTile, TitleData,
};
use koma_ui::focus::Scope;
use koma_ui::library::SCAN_NODE;
use koma_ui::nav::{Route, Tab};
use koma_ui::notice::NOTICE_SHEET;
use koma_ui::overlay::Timings;
use koma_ui::pages;
use koma_ui::restore::RESTORE_SHEET;
use koma_ui::shell::{Event, Shell};
use koma_ui::strings::Strings;

use super::*;
use crate::new_source::Refused;
use crate::outbox::{Message, PickedFolder, Updates};
use crate::store_thread::{Change, View};

mod titles;

const S1: SourceId = SourceId(1);
const S2: SourceId = SourceId(2);
const TIMINGS: Timings = Timings {
    sheet: Duration::from_millis(260),
    menu: Duration::from_millis(120),
    toast: Duration::from_millis(180),
    toast_stay: Duration::from_secs(4),
    tooltip_delay: Duration::from_millis(500),
};
const PAGE_TIMINGS: pages::Timings = pages::Timings {
    nav: Duration::from_millis(240),
    tab: Duration::from_millis(300),
};

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

fn s(secs: u64) -> Duration {
    Duration::from_secs(secs)
}

fn strings() -> Strings {
    Strings::english()
}

fn shell() -> Shell {
    let mut shell = Shell::new(TIMINGS, PAGE_TIMINGS);
    shell.open_tab(Tab::Home, Duration::ZERO);
    shell
}

fn files_data(visit: u64, sources: &[(SourceId, &str)], favs: &[VPath]) -> FilesData {
    FilesData {
        visit,
        sources: sources
            .iter()
            .map(|&(id, name)| SourceTile {
                id,
                kind: SourceKind::Local,
                name: name.to_owned(),
                items: 3,
            })
            .collect(),
        favourites: favs.to_vec(),
    }
}

fn states_now(revision: u64, entries: &[(SourceId, SourceState)]) -> SourcesNow {
    SourcesNow {
        revision,
        sources: entries
            .iter()
            .map(|&(id, state)| SourceNow {
                id,
                state,
                scan: ScanNow::No,
                hourly: false,
            })
            .collect(),
    }
}

fn library_data(visit: u64, sources: &[(SourceId, &str)]) -> LibraryData {
    LibraryData {
        visit,
        films: 2,
        episodes: 4,
        others: 1,
        review: 1,
        updated: None,
        sources: sources
            .iter()
            .map(|&(id, name)| SourceTile {
                id,
                kind: SourceKind::Local,
                name: name.to_owned(),
                items: 3,
            })
            .collect(),
        folders: Vec::new(),
    }
}

fn summary(
    source: SourceId,
    available: bool,
    complete: bool,
    added: usize,
    returned: usize,
    missing: usize,
) -> ScanSummary {
    ScanSummary {
        source,
        available,
        complete,
        added,
        returned,
        missing,
    }
}

#[test]
fn folder_route_round_trips_root_and_colons() {
    let root = folder_route(S1, None);
    assert_eq!(root, "1");
    assert_eq!(parse_folder_route(&root), Some((S1, None)));

    let sub = VPath::new(S2, "Shows/Title: Part 1").unwrap();
    let encoded = folder_route(S2, Some(&sub));
    assert_eq!(encoded, "2:Shows/Title: Part 1");
    assert_eq!(parse_folder_route(&encoded), Some((S2, Some(sub))));

    assert_eq!(parse_folder_route("bad"), None);
    assert_eq!(parse_folder_route("bad:rel"), None);
    assert_eq!(parse_folder_route("1:"), None);
}

#[test]
fn refresh_gate_runs_leading_and_trailing_once_per_second() {
    let mut gate = RefreshGate::default();
    assert_eq!(gate.next_wake(), None);
    assert!(!gate.due(ms(0)));
    assert!(gate.mark(ms(0)));
    assert_eq!(gate.next_wake(), None);
    assert!(!gate.mark(ms(200)));
    assert!(!gate.mark(ms(900)));
    assert_eq!(gate.next_wake(), Some(ms(1000)));
    assert!(!gate.due(ms(999)));
    assert!(gate.due(ms(1000)));
    assert_eq!(gate.next_wake(), None);
    assert!(!gate.due(ms(2000)));
    assert!(gate.mark(ms(2000)));
}

#[test]
fn action_debug_redacts_names_and_paths() {
    let prompt = ConfirmPrompt::refresh_details(&strings());
    let wish = ListWish {
        visit: 3,
        folder: Some(VPath::new(S1, "Secret/Folder").unwrap()),
    };
    let rendered = format!(
        "{:?}",
        vec![
            Action::RenderFiles(Scope(1)),
            Action::RenderFolder(Scope(2)),
            Action::RenderLibrary,
            Action::RenderSettings,
            Action::RenderAddFiles,
            Action::ShowConfirm(prompt),
            Action::Change(Change::AddSource {
                name: "Secret".to_owned(),
                root: "/secret".to_owned(),
            }),
            Action::Show(View::Files, 7),
            Action::Scan(Some(S1)),
            Action::LookAgain(S2),
            Action::ListFolder { source: S1, wish },
            Action::RefreshDetails,
            Action::PickFolder("Secret title".to_owned()),
            Action::RetryArtwork(ItemId(5)),
        ]
    );
    assert!(!rendered.contains("Secret"), "{rendered}");
    assert!(!rendered.contains("/secret"), "{rendered}");
    for tag in [
        "RenderFiles",
        "RenderFolder",
        "RenderLibrary",
        "RenderSettings",
        "RenderAddFiles",
        "ShowConfirm",
        "Change(..)",
        "Show(7)",
        "Scan(Some(SourceId(1)))",
        "LookAgain(SourceId(2))",
        "ListFolder",
        "RefreshDetails",
        "PickFolder(..)",
        "RetryArtwork(ItemId(5))",
    ] {
        assert!(rendered.contains(tag), "{tag} missing in {rendered}");
    }
}

#[test]
fn notice_waits_for_restore_sheet_and_open_settings_closes_it() {
    let mut app = AppState::new(true);
    let mut shell = shell();
    let texts = strings();

    let restore = shell.open_sheet(RESTORE_SHEET, ms(0));
    let updates = Updates {
        settings: Some(SettingsData {
            offline: false,
            notice_seen: false,
        }),
        ..Updates::default()
    };
    let actions = app.on_updates(updates, &mut shell, ms(10), &texts);
    assert!(matches!(actions.as_slice(), [Action::RenderSettings]));
    assert_eq!(shell.overlays().top_sheet(), Some(restore));

    // Closing the restore sheet opens the notice.
    let _ = shell.close_sheet(restore, ms(20));
    assert!(
        app.on_event(
            Event::SheetClosed(RESTORE_SHEET.to_owned()),
            &mut shell,
            ms(20),
            &strings()
        )
        .is_empty()
    );
    assert!(shell.overlays().top_sheet().is_some());

    // Open Settings (index 0) marks notice seen and pushes Settings.
    let actions = app.on_notice_acted(0, &mut shell, ms(30));
    assert!(matches!(
        actions.as_slice(),
        [
            Action::Change(Change::NoticeSeen),
            Action::Show(View::Settings, _),
            Action::RenderSettings,
        ]
    ));
    assert_eq!(
        shell.pages().unwrap().views().last().unwrap().route,
        Route::Settings
    );

    // Offline switch emits RenderSettings + Change(OfflineMode) with no extra calls.
    let actions = app.on_offline_toggled(true);
    assert!(matches!(
        actions.as_slice(),
        [
            Action::RenderSettings,
            Action::Change(Change::OfflineMode(true)),
        ]
    ));
    assert!(app.render_settings().offline);
}

#[test]
fn notice_close_paths_all_record_notice_seen() {
    let texts = strings();
    let settings = Updates {
        settings: Some(SettingsData {
            offline: false,
            notice_seen: false,
        }),
        ..Updates::default()
    };

    // Closing an unseen notice externally (via event and via poll_sheets) also records NoticeSeen.
    let mut app = AppState::new(true);
    let mut shell = self::shell();
    let _ = app.on_updates(settings, &mut shell, ms(0), &texts);
    let actions = app.on_event(
        Event::SheetClosed(NOTICE_SHEET.to_owned()),
        &mut shell,
        ms(10),
        &strings(),
    );
    assert!(matches!(
        actions.as_slice(),
        [Action::Change(Change::NoticeSeen)]
    ));

    let mut app = AppState::new(true);
    let mut shell = self::shell();
    let _ = app.on_updates(
        Updates {
            settings: Some(SettingsData {
                offline: false,
                notice_seen: false,
            }),
            ..Updates::default()
        },
        &mut shell,
        ms(0),
        &texts,
    );
    let scope = shell.overlays().top_sheet().unwrap();
    let _ = shell.close_sheet(scope, ms(10));
    let actions = app.on_event(Event::Back, &mut shell, ms(20), &strings());
    assert!(matches!(
        actions.as_slice(),
        [Action::Change(Change::NoticeSeen)]
    ));

    // Closing notice via OK (index 1) stays on the current page.
    let mut app = AppState::new(true);
    let mut shell = self::shell();
    let _ = app.on_updates(
        Updates {
            settings: Some(SettingsData {
                offline: false,
                notice_seen: false,
            }),
            ..Updates::default()
        },
        &mut shell,
        ms(0),
        &texts,
    );
    let actions = app.on_notice_acted(1, &mut shell, ms(10));
    assert!(matches!(
        actions.as_slice(),
        [Action::Change(Change::NoticeSeen)]
    ));
    assert_eq!(
        shell.pages().unwrap().views().last().unwrap().route,
        Route::Tab(Tab::Home)
    );
}

#[test]
fn add_files_flow_handles_pick_cancel_invalid_and_submit() {
    let mut app = AppState::new(true);
    let mut shell = shell();
    let texts = strings();

    let actions = app.on_event(Event::AddFiles, &mut shell, ms(0), &strings());
    assert!(matches!(actions.as_slice(), [Action::RenderAddFiles]));
    // Already open: no duplicate render.
    assert!(
        app.on_event(Event::AddFiles, &mut shell, ms(5), &strings())
            .is_empty()
    );

    let actions = app.on_add_files_choose(&texts);
    assert!(matches!(
        actions.as_slice(),
        [Action::RenderAddFiles, Action::PickFolder(_)]
    ));
    // Duplicate choose while picking is ignored.
    assert!(app.on_add_files_choose(&texts).is_empty());

    // Cancelled picker clears busy flag.
    let actions = app.on_updates(
        Updates {
            picked: Some(PickedFolder::Cancelled),
            ..Updates::default()
        },
        &mut shell,
        ms(10),
        &texts,
    );
    assert!(matches!(actions.as_slice(), [Action::RenderAddFiles]));
    assert!(!app.render_add_files().picking);

    // Chosen folder advances to name step; empty name rejected; valid name submits.
    let _ = app.on_updates(
        Updates {
            picked: Some(PickedFolder::Chosen {
                path: "/data/Films".to_owned(),
                default_name: "Films".to_owned(),
            }),
            ..Updates::default()
        },
        &mut shell,
        ms(20),
        &texts,
    );
    let _ = app.on_add_files_name("   ".to_owned());
    let actions = app.on_add_files_acted(1, &mut shell, ms(30));
    assert!(matches!(actions.as_slice(), [Action::RenderAddFiles]));
    assert!(app.render_add_files().invalid_name);

    let _ = app.on_add_files_name("Movies".to_owned());
    let actions = app.on_add_files_acted(1, &mut shell, ms(40));
    assert!(matches!(
        actions.as_slice(),
        [
            Action::Change(Change::AddSource { .. }),
            Action::Show(View::Files, _),
        ]
    ));

    // Cancel closes the sheet; external close resets it.
    let _ = app.on_event(Event::AddFiles, &mut shell, ms(50), &strings());
    assert!(app.on_add_files_acted(0, &mut shell, ms(60)).is_empty());
    let _ = app.on_event(Event::AddFiles, &mut shell, ms(70), &strings());
    assert!(
        app.on_event(
            Event::SheetClosed(ADD_FILES_SHEET.to_owned()),
            &mut shell,
            ms(80),
            &strings()
        )
        .is_empty()
    );
}

#[test]
fn files_and_folder_seeding_relist_and_covered_tick() {
    let mut app = AppState::new(true);
    let mut shell = shell();
    let texts = strings();

    shell.open_tab(Tab::Files, ms(0));
    let actions = app.on_event(Event::PageChanged, &mut shell, ms(0), &strings());
    assert!(matches!(
        actions.as_slice(),
        [Action::Show(View::Files, 1), Action::RenderFiles(_)]
    ));
    let files_scope = shell.pages().unwrap().current();
    assert!(
        app.on_event(Event::PageChanged, &mut shell, ms(1), &strings())
            .is_empty()
    );

    let fav = VPath::new(S1, "Action").unwrap();
    let _ = app.on_updates(
        Updates {
            files: Some(files_data(1, &[(S1, "NAS")], std::slice::from_ref(&fav))),
            sources: Some(states_now(1, &[(S1, SourceState::Away)])),
            ..Updates::default()
        },
        &mut shell,
        ms(10),
        &texts,
    );
    let (view, _) = app.files_page_mut().show(&texts, None);
    assert_eq!(view.sources[0].name, "NAS");
    assert!(view.sources[0].away);

    // Open source root -> seeded with last_files ("NAS") and last_states (Away).
    let actions = app.on_files_chosen(files_scope, "sources/0", &mut shell, ms(20), &texts);
    let folder_scope = shell.pages().unwrap().current();
    assert!(matches!(
        actions.as_slice(),
        [
            Action::Show(View::Folder { source, folder: None }, 2),
            Action::RenderFolder(scope),
        ] if *source == S1 && *scope == folder_scope
    ));
    let (folder_view, _) = app
        .folder_page_mut(folder_scope)
        .unwrap()
        .show(&texts, None);
    assert_eq!(folder_view.name, "NAS");
    assert!(folder_view.note.is_some_and(|n| n.actions));

    // Try again emits LookAgain and schedules 3s timer.
    let actions = app.on_files_chosen(folder_scope, "try-again", &mut shell, ms(25), &texts);
    assert!(matches!(actions.as_slice(), [Action::LookAgain(S1)]));
    assert_eq!(app.next_wake(), Some(ms(3025)));

    // Away -> Connected re-lists keeping the SAME visit (2).
    let actions = app.on_updates(
        Updates {
            sources: Some(states_now(2, &[(S1, SourceState::Connected)])),
            folder: Some(FolderData {
                visit: 2,
                folders: Vec::new(),
                titles: Vec::new(),
                videos: Vec::new(),
            }),
            listing: Some(FolderListing {
                visit: 2,
                folders: vec![fav],
            }),
            ..Updates::default()
        },
        &mut shell,
        ms(30),
        &texts,
    );
    assert!(actions.iter().any(|action| matches!(
        action,
        Action::ListFolder { source, wish } if *source == S1 && wish.visit == 2 && wish.folder.is_none()
    )));
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, Action::RenderFolder(s) if *s == folder_scope))
    );
}

fn open_connected_folder(app: &mut AppState, shell: &mut Shell, texts: &Strings) -> Scope {
    shell.open_tab(Tab::Files, ms(0));
    let _ = app.on_event(Event::PageChanged, shell, ms(0), &strings());
    let files_scope = shell.pages().unwrap().current();
    let fav = VPath::new(S1, "Action").unwrap();
    let _ = app.on_updates(
        Updates {
            files: Some(files_data(1, &[(S1, "NAS")], std::slice::from_ref(&fav))),
            sources: Some(states_now(1, &[(S1, SourceState::Away)])),
            ..Updates::default()
        },
        shell,
        ms(10),
        texts,
    );
    let _ = app.files_page_mut().show(texts, None);
    let _ = app.on_files_chosen(files_scope, "sources/0", shell, ms(20), texts);
    let folder_scope = shell.pages().unwrap().current();
    let _ = app.folder_page_mut(folder_scope).unwrap().show(texts, None);
    let _ = app.on_files_chosen(folder_scope, "try-again", shell, ms(25), texts);
    let _ = app.on_updates(
        Updates {
            sources: Some(states_now(2, &[(S1, SourceState::Connected)])),
            folder: Some(FolderData {
                visit: 2,
                folders: Vec::new(),
                titles: Vec::new(),
                videos: Vec::new(),
            }),
            listing: Some(FolderListing {
                visit: 2,
                folders: vec![fav],
            }),
            ..Updates::default()
        },
        shell,
        ms(30),
        texts,
    );
    folder_scope
}

#[test]
fn subfolder_favourite_throttle_and_covered_tick() {
    let mut app = AppState::new(true);
    let mut shell = shell();
    let texts = strings();
    let folder_scope = open_connected_folder(&mut app, &mut shell, &texts);

    // Open subfolder and toggle favourite.
    let _ = app
        .folder_page_mut(folder_scope)
        .unwrap()
        .show(&texts, None);
    let actions = app.on_files_chosen(folder_scope, "folders/0", &mut shell, ms(40), &texts);
    let sub_scope = shell.pages().unwrap().current();
    assert!(matches!(
        actions.as_slice(),
        [
            Action::Show(View::Folder { source, folder: Some(_) }, 3),
            Action::RenderFolder(s),
        ] if *source == S1 && *s == sub_scope
    ));
    let _ = app.folder_page_mut(sub_scope).unwrap().show(&texts, None);
    let actions = app.on_files_chosen(sub_scope, "favourite", &mut shell, ms(45), &texts);
    assert!(matches!(
        actions.as_slice(),
        [
            Action::Change(Change::FavouriteFolder {
                favourite: false,
                ..
            }),
            Action::Show(View::Files, 1),
        ]
    ));

    // library_changed throttles with SAME visit (3) and covered page tick still fires.
    let actions = app.on_updates(
        Updates {
            library_changed: true,
            retry: [ItemId(42)].into_iter().collect(),
            ..Updates::default()
        },
        &mut shell,
        ms(100),
        &texts,
    );
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, Action::Show(View::Folder { .. }, 3)))
    );
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, Action::RetryArtwork(ItemId(42))))
    );
    let _ = app.on_updates(
        Updates {
            library_changed: true,
            ..Updates::default()
        },
        &mut shell,
        ms(200),
        &texts,
    );
    assert_eq!(app.next_wake(), Some(ms(1100)));
    // Refresh fires at 1100 ms; folder due timer waits until 3025 ms.
    let actions = app.on_tick(&mut shell, ms(1100), &texts);
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, Action::Show(View::Folder { .. }, 3)))
    );
    assert!(
        !actions
            .iter()
            .any(|a| matches!(a, Action::RenderFolder(scope) if *scope == folder_scope))
    );
    assert_eq!(app.next_wake(), Some(ms(3025)));
    let actions = app.on_tick(&mut shell, s(11), &texts);
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, Action::RenderFolder(scope) if *scope == folder_scope))
    );
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, Action::RenderFolder(scope) if *scope == sub_scope))
    );
}

#[test]
fn staying_connected_or_away_does_not_relist() {
    let mut app = AppState::new(true);
    let mut shell = shell();
    let texts = strings();

    shell.open_tab(Tab::Files, ms(0));
    let _ = app.on_event(Event::PageChanged, &mut shell, ms(0), &strings());
    let files_scope = shell.pages().unwrap().current();
    let _ = app.on_updates(
        Updates {
            files: Some(files_data(1, &[(S1, "NAS")], &[])),
            sources: Some(states_now(1, &[(S1, SourceState::Connected)])),
            ..Updates::default()
        },
        &mut shell,
        ms(10),
        &texts,
    );
    let _ = app.files_page_mut().show(&texts, None);
    let _ = app.on_files_chosen(files_scope, "sources/0", &mut shell, ms(15), &texts);

    for (rev, state, time) in [
        (2, SourceState::Connected, 20),
        (3, SourceState::Away, 25),
        (4, SourceState::Away, 30),
    ] {
        let actions = app.on_updates(
            Updates {
                sources: Some(states_now(rev, &[(S1, state)])),
                ..Updates::default()
            },
            &mut shell,
            ms(time),
            &texts,
        );
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, Action::ListFolder { .. }))
        );
    }
}

#[test]
fn settings_event_and_files_re_show_active() {
    let mut app = AppState::new(true);
    let mut shell = shell();
    let texts = strings();

    shell.open_tab(Tab::Files, ms(0));
    let _ = app.on_event(Event::PageChanged, &mut shell, ms(0), &strings());
    let actions = app.on_updates(
        Updates {
            library_changed: true,
            ..Updates::default()
        },
        &mut shell,
        ms(10),
        &texts,
    );
    assert!(matches!(actions.as_slice(), [Action::Show(View::Files, 1)]));

    let actions = app.on_event(Event::Settings, &mut shell, ms(20), &strings());
    assert!(matches!(
        actions.as_slice(),
        [Action::Show(View::Settings, 2), Action::RenderSettings]
    ));
    assert_eq!(
        shell.pages().unwrap().views().last().unwrap().route,
        Route::Settings
    );
}

#[test]
fn files_add_remove_and_favourite_navigation() {
    let mut app = AppState::new(true);
    let mut shell = shell();
    let texts = strings();

    shell.open_tab(Tab::Files, ms(0));
    let _ = app.on_event(Event::PageChanged, &mut shell, ms(0), &strings());
    let files_scope = shell.pages().unwrap().current();
    let docs = VPath::new(S2, "Docs").unwrap();
    let _ = app.on_updates(
        Updates {
            files: Some(files_data(1, &[(S1, "NAS"), (S2, "Drive")], &[docs])),
            sources: Some(states_now(
                1,
                &[(S1, SourceState::Away), (S2, SourceState::Connected)],
            )),
            ..Updates::default()
        },
        &mut shell,
        ms(10),
        &texts,
    );
    let _ = app.files_page_mut().show(&texts, None);

    // AddFiles button opens sheet; unknown node ignored.
    let actions = app.on_files_chosen(files_scope, "add-files", &mut shell, ms(15), &texts);
    assert!(matches!(actions.as_slice(), [Action::RenderAddFiles]));
    let _ = app.on_add_files_acted(0, &mut shell, ms(16));
    assert!(
        app.on_files_chosen(files_scope, "missing", &mut shell, ms(17), &texts)
            .is_empty()
    );

    // Open S1, confirm/cancel/close/confirm removal pops folder page and refreshes Files.
    let _ = app.on_files_chosen(files_scope, "sources/0", &mut shell, ms(20), &texts);
    let folder_scope = shell.pages().unwrap().current();
    let _ = app
        .folder_page_mut(folder_scope)
        .unwrap()
        .show(&texts, None);
    let actions = app.on_files_chosen(folder_scope, "remove", &mut shell, ms(25), &texts);
    assert!(matches!(
        actions.as_slice(),
        [Action::ShowConfirm(prompt)] if prompt.kind == ConfirmKind::RemoveSource(S1)
    ));
    assert!(app.on_confirm_acted(0, &mut shell, ms(30)).is_empty());
    let _ = app.on_files_chosen(folder_scope, "remove", &mut shell, ms(35), &texts);
    assert!(
        app.on_event(
            Event::SheetClosed(CONFIRM_SHEET.to_owned()),
            &mut shell,
            ms(40),
            &strings()
        )
        .is_empty()
    );
    let _ = app.on_files_chosen(folder_scope, "remove", &mut shell, ms(45), &texts);
    let actions = app.on_confirm_acted(1, &mut shell, ms(50));
    assert!(matches!(
        actions.as_slice(),
        [
            Action::Change(Change::RemoveSource(S1)),
            Action::Show(View::Files, 3),
            Action::RenderFiles(scope),
        ] if *scope == files_scope
    ));
    assert_eq!(shell.pages().unwrap().current(), files_scope);
    shell.advance(ms(500));
    let _ = app.on_event(Event::PageChanged, &mut shell, ms(500), &strings());
    assert!(app.folder_page_mut(folder_scope).is_none());

    // Open favourite folder directly from Files.
    let _ = app.files_page_mut().show(&texts, None);
    let actions = app.on_files_chosen(files_scope, "favourites/0", &mut shell, ms(55), &texts);
    assert!(matches!(
        actions.as_slice(),
        [
            Action::Show(View::Folder { source, folder: Some(_) }, 4),
            Action::RenderFolder(_),
        ] if *source == S2
    ));
}

#[test]
fn scan_done_fallback_and_returning_to_folder_page() {
    let mut app = AppState::new(true);
    let mut shell = shell();
    let texts = strings();

    shell.open_tab(Tab::Files, ms(0));
    let _ = app.on_event(Event::PageChanged, &mut shell, ms(0), &strings());
    let files_scope = shell.pages().unwrap().current();

    let _ = app.on_updates(
        Updates {
            files: Some(files_data(1, &[(S1, "NAS")], &[])),
            sources: Some(states_now(1, &[(S1, SourceState::Connected)])),
            messages: vec![
                Message::ScanDone(summary(S2, true, true, 1, 0, 0)),
                Message::ScanDone(summary(S1, false, false, 0, 0, 0)),
            ],
            ..Updates::default()
        },
        &mut shell,
        ms(0),
        &texts,
    );
    assert_eq!(
        shell.overlays().toast().unwrap().text,
        "NAS cannot be read right now"
    );
    let _ = app.on_updates(
        Updates {
            sources: Some(states_now(2, &[(S1, SourceState::Away)])),
            messages: vec![Message::ScanDone(summary(S1, false, false, 0, 0, 0))],
            ..Updates::default()
        },
        &mut shell,
        ms(5),
        &texts,
    );
    assert_eq!(
        shell.overlays().toast().unwrap().text,
        "NAS does not answer"
    );

    // Returning to a previously opened folder page updates its visit cleanly.
    let _ = app.files_page_mut().show(&texts, None);
    let _ = app.on_files_chosen(files_scope, "sources/0", &mut shell, ms(15), &texts);
    let folder_scope = shell.pages().unwrap().current();
    assert_ne!(folder_scope, files_scope);
    shell.open_page(Route::Library, ms(20));
    let _ = app.on_event(Event::PageChanged, &mut shell, ms(20), &strings());
    // Covered Files tab must not re-render on updates (catches active_scope_of && -> ||).
    let covered = app.on_updates(
        Updates {
            sources: Some(states_now(3, &[(S1, SourceState::Connected)])),
            ..Updates::default()
        },
        &mut shell,
        ms(22),
        &texts,
    );
    assert!(!covered.iter().any(|a| matches!(a, Action::RenderFiles(_))));
    assert!(app.folder_page_mut(folder_scope).is_some());
    shell.pop_page(ms(25));
    let actions = app.on_event(Event::PageChanged, &mut shell, ms(25), &strings());
    assert!(matches!(
        actions.as_slice(),
        [
            Action::Show(View::Folder { source, folder: None }, 4),
            Action::RenderFolder(scope),
        ] if *source == S1 && *scope == folder_scope
    ));
}

#[test]
fn library_page_and_all_message_variants() {
    let mut app = AppState::new(true);
    let mut shell = shell();
    let texts = strings();

    let actions = app.on_event(Event::Library, &mut shell, ms(10), &strings());
    assert!(matches!(
        actions.as_slice(),
        [Action::Show(View::Library, 1), Action::RenderLibrary]
    ));
    assert!(
        app.on_library_chosen("unknown", &mut shell, ms(11), &texts)
            .is_empty()
    );

    let mut lib = library_data(1, &[(S1, "NAS")]);
    lib.folders.push(koma_core::SourceFolder {
        path: VPath::new(S1, "Films").unwrap(),
        included: true,
        favourite: false,
    });
    let _ = app.on_updates(
        Updates {
            files: Some(files_data(1, &[(S1, "NAS")], &[])),
            library: Some(lib),
            ..Updates::default()
        },
        &mut shell,
        ms(12),
        &texts,
    );
    assert!(app.render_library(&texts, None).show_review);
    assert!(
        app.on_library_chosen(SCAN_NODE, &mut shell, ms(13), &texts)
            .is_empty()
    );

    let actions = app.on_updates(
        Updates {
            sources: Some(states_now(3, &[(S1, SourceState::Connected)])),
            library_changed: true,
            ..Updates::default()
        },
        &mut shell,
        ms(14),
        &texts,
    );
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, Action::Show(View::Library, 1)))
    );
    let actions = app.on_library_chosen(SCAN_NODE, &mut shell, ms(15), &texts);
    assert!(matches!(
        actions.as_slice(),
        [Action::Scan(None), Action::RenderLibrary]
    ));
    let actions = app.on_library_chosen("library-folder:1:Films", &mut shell, ms(16), &texts);
    assert!(matches!(
        actions.as_slice(),
        [
            Action::RenderLibrary,
            Action::Change(Change::IncludeFolder {
                included: false,
                ..
            }),
            Action::Show(View::Library, 1),
        ]
    ));
    let actions = app.on_library_chosen("library-refresh", &mut shell, ms(17), &texts);
    assert!(matches!(
        actions.as_slice(),
        [Action::ShowConfirm(prompt)] if prompt.kind == ConfirmKind::RefreshDetails
    ));
    let actions = app.on_confirm_acted(1, &mut shell, ms(18));
    assert!(matches!(actions.as_slice(), [Action::RefreshDetails]));
}

fn check_toasts(cases: Vec<(Message, &str, bool)>) {
    let mut app = AppState::new(true);
    let mut shell = shell();
    let texts = strings();

    let _ = app.on_event(Event::Library, &mut shell, ms(10), &strings());
    let _ = app.on_updates(
        Updates {
            files: Some(files_data(1, &[(S1, "NAS")], &[])),
            library: Some(library_data(1, &[(S1, "NAS")])),
            ..Updates::default()
        },
        &mut shell,
        ms(12),
        &texts,
    );
    for (index, (message, expected, renders_library)) in cases.into_iter().enumerate() {
        let actions = app.on_updates(
            Updates {
                messages: vec![message],
                ..Updates::default()
            },
            &mut shell,
            ms(20 + index as u64),
            &texts,
        );
        assert_eq!(
            actions.iter().any(|a| matches!(a, Action::RenderLibrary)),
            renders_library
        );
        let toast = &shell.overlays().toast().unwrap().text;
        assert!(
            toast.contains(expected),
            "case {index}: expected {expected:?} in {toast:?}"
        );
    }
}

#[test]
fn library_and_source_messages_show_expected_toasts() {
    let texts = strings();
    check_toasts(vec![
        (
            Message::ScanDone(summary(S1, true, true, 1, 0, 0)),
            "1 new file",
            true,
        ),
        (Message::SourceAdded("NAS".to_owned()), "NAS", false),
        (Message::SourceRemoved("NAS".to_owned()), "NAS", false),
        (
            Message::Refreshing(0),
            &texts.format("toast-refreshing", &[("count", 0.into())]),
            false,
        ),
        (
            Message::Refreshing(1),
            &texts.format("toast-refreshing", &[("count", 1.into())]),
            false,
        ),
        (
            Message::Refreshing(4),
            &texts.format("toast-refreshing", &[("count", 4.into())]),
            false,
        ),
        (
            Message::CannotRefresh,
            &texts.text("toast-cannot-refresh"),
            false,
        ),
        (
            Message::LibraryNotSaved,
            &texts.text("toast-library-not-saved"),
            false,
        ),
        (Message::CannotSave, &texts.text("toast-cannot-save"), false),
        (Message::Damaged, &texts.text("toast-damaged"), true),
        (Message::NotWatched(S1), "NAS", false),
        (
            Message::NotWatched(S2),
            &texts.text("toast-not-watched-unnamed"),
            false,
        ),
    ]);
}

#[test]
fn folder_refusal_messages_show_expected_toasts() {
    let texts = strings();
    check_toasts(vec![
        (
            Message::CannotPickFolder,
            &texts.text("toast-cannot-pick-folder"),
            false,
        ),
        (
            Message::FolderRefused(Refused::NotUnicode),
            &texts.text("toast-folder-not-unicode"),
            false,
        ),
        (
            Message::FolderRefused(Refused::WholeSystem),
            &texts.text("toast-folder-whole-system"),
            false,
        ),
        (
            Message::FolderRefused(Refused::InsideSource(S1)),
            "NAS",
            false,
        ),
        (
            Message::FolderRefused(Refused::InsideSource(S2)),
            &texts.text("toast-folder-inside-other"),
            false,
        ),
        (
            Message::FolderRefused(Refused::ContainsSource(S1)),
            "NAS",
            false,
        ),
        (
            Message::FolderRefused(Refused::ContainsSource(S2)),
            &texts.text("toast-folder-contains-other"),
            false,
        ),
        (
            Message::FolderRefused(Refused::NotReadable),
            &texts.text("toast-folder-not-readable"),
            false,
        ),
    ]);
}

#[test]
fn edge_branches_and_bare_shell_paths() {
    let texts = strings();

    // Bare shell with no open tab covers `shell.pages() == None` guards cleanly.
    let mut app = AppState::new(true);
    let mut bare = Shell::new(TIMINGS, PAGE_TIMINGS);
    assert!(
        app.on_event(Event::PageChanged, &mut bare, ms(0), &strings())
            .is_empty()
    );
    assert!(app.on_notice_acted(0, &mut bare, ms(1)).is_empty());
    let _ = app.on_updates(
        Updates {
            files: Some(files_data(0, &[(S1, "NAS")], &[])),
            library_changed: true,
            ..Updates::default()
        },
        &mut bare,
        ms(2),
        &texts,
    );
    let _ = app.on_files_chosen(Scope(0), "sources/0", &mut bare, ms(3), &texts);
    assert!(
        app.on_event(Event::PageChanged, &mut bare, ms(4), &strings())
            .is_empty()
    );
    // Confirm RemoveSource on bare shell covers top_folder_of's None guard.
    let mut app2 = AppState::new(true);
    let mut open = shell();
    open.open_tab(Tab::Files, ms(0));
    let _ = app2.on_event(Event::PageChanged, &mut open, ms(0), &strings());
    let fscope = open.pages().unwrap().current();
    let _ = app2.on_updates(
        Updates {
            files: Some(files_data(1, &[(S1, "NAS")], &[])),
            sources: Some(states_now(1, &[(S1, SourceState::Away)])),
            ..Updates::default()
        },
        &mut open,
        ms(5),
        &texts,
    );
    let _ = app2.files_page_mut().show(&texts, None);
    let _ = app2.on_files_chosen(fscope, "sources/0", &mut open, ms(10), &texts);
    let folder_scope = open.pages().unwrap().current();
    let _ = app2
        .folder_page_mut(folder_scope)
        .unwrap()
        .show(&texts, None);
    let _ = app2.on_files_chosen(folder_scope, "remove", &mut open, ms(15), &texts);
    let _ = app2.on_confirm_acted(1, &mut bare, ms(20));
}

#[test]
fn folder_files_update_stale_state_timeout_and_bad_route() {
    let texts = strings();
    // Folder page receiving updated files + stale state + Away try-again timeout toast.
    let mut app3 = AppState::new(true);
    let mut sh = shell();
    let _ = app3.on_event(Event::PageChanged, &mut sh, ms(0), &strings());
    assert!(
        app3.on_updates(
            Updates {
                library_changed: true,
                ..Updates::default()
            },
            &mut sh,
            ms(1),
            &texts,
        )
        .is_empty()
    );
    sh.open_tab(Tab::Files, ms(5));
    let _ = app3.on_event(Event::PageChanged, &mut sh, ms(5), &strings());
    let fscope = sh.pages().unwrap().current();
    let _ = app3.on_updates(
        Updates {
            files: Some(files_data(2, &[(S1, "NAS")], &[])),
            sources: Some(states_now(2, &[(S1, SourceState::Away)])),
            ..Updates::default()
        },
        &mut sh,
        ms(10),
        &texts,
    );
    let _ = app3.files_page_mut().show(&texts, None);
    let _ = app3.on_files_chosen(fscope, "sources/0", &mut sh, ms(15), &texts);
    let folder_scope = sh.pages().unwrap().current();
    let actions = app3.on_updates(
        Updates {
            files: Some(files_data(2, &[(S1, "NAS 2")], &[])),
            sources: Some(states_now(1, &[(S1, SourceState::Connected)])),
            ..Updates::default()
        },
        &mut sh,
        ms(20),
        &texts,
    );
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, Action::RenderFolder(s) if *s == folder_scope))
    );
    let _ = app3
        .folder_page_mut(folder_scope)
        .unwrap()
        .show(&texts, None);
    let _ = app3.on_files_chosen(folder_scope, "try-again", &mut sh, ms(25), &texts);
    let _ = app3.on_tick(&mut sh, ms(3050), &texts);
    assert!(sh.overlays().toast().is_some());

    // Malformed Route::Folder key returns early cleanly, and library_changed on it skips Show.
    sh.open_page(Route::Folder("bad".to_owned()), ms(3100));
    assert!(
        app3.on_event(Event::PageChanged, &mut sh, ms(3100), &strings())
            .is_empty()
    );
    assert!(
        app3.on_updates(
            Updates {
                library_changed: true,
                ..Updates::default()
            },
            &mut sh,
            ms(3150),
            &texts,
        )
        .is_empty()
    );
}

#[test]
fn remaining_branch_coverage_guards() {
    let texts = strings();

    // Open folder and handle messages before any files/states arrive (659, 662, 722, 768, 819, 847).
    let mut app = AppState::new(true);
    let mut sh = shell();
    let _ = app.on_updates(
        Updates {
            messages: vec![
                Message::NotWatched(S1),
                Message::Damaged,
                Message::ScanDone(summary(S1, true, true, 0, 0, 0)),
            ],
            ..Updates::default()
        },
        &mut sh,
        ms(0),
        &texts,
    );
    sh.open_page(Route::Folder("1".to_owned()), ms(5));
    let _ = app.on_event(Event::PageChanged, &mut sh, ms(5), &strings());
    let folder_scope = sh.pages().unwrap().current();
    let _ = app.on_updates(
        Updates {
            sources: Some(states_now(1, &[(S1, SourceState::Away)])),
            folder: Some(FolderData {
                visit: 99,
                folders: Vec::new(),
                titles: Vec::new(),
                videos: Vec::new(),
            }),
            listing: Some(FolderListing {
                visit: 99,
                folders: Vec::new(),
            }),
            files: Some(files_data(0, &[(S1, "Old")], &[])),
            settings: Some(SettingsData {
                offline: false,
                notice_seen: true,
            }),
            ..Updates::default()
        },
        &mut sh,
        ms(10),
        &texts,
    );
    // Second settings update hits notice.is_none() false branch (287).
    let _ = app.on_updates(
        Updates {
            settings: Some(SettingsData {
                offline: true,
                notice_seen: true,
            }),
            ..Updates::default()
        },
        &mut sh,
        ms(12),
        &texts,
    );
    // Older files update while folder already has files_visit >= 1 (335).
    let _ = app.on_updates(
        Updates {
            files: Some(files_data(2, &[(S1, "New")], &[])),
            ..Updates::default()
        },
        &mut sh,
        ms(13),
        &texts,
    );
    let _ = app.on_updates(
        Updates {
            files: Some(files_data(1, &[(S1, "Older")], &[])),
            ..Updates::default()
        },
        &mut sh,
        ms(14),
        &texts,
    );
    // Double remove and double refresh hit confirm.ask() == false branches (432, 463).
    let _ = app
        .folder_page_mut(folder_scope)
        .unwrap()
        .show(&texts, None);
    let first = app.on_files_chosen(folder_scope, "remove", &mut sh, ms(15), &texts);
    assert!(matches!(first.as_slice(), [Action::ShowConfirm(_)]));
    assert!(
        app.on_files_chosen(folder_scope, "remove", &mut sh, ms(16), &texts)
            .is_empty()
    );
    let _ = app.on_confirm_acted(0, &mut sh, ms(17));
    sh.open_page(Route::Library, ms(20));
    let _ = app.on_event(Event::PageChanged, &mut sh, ms(20), &strings());
    let _ = app.on_library_chosen("library-refresh", &mut sh, ms(21), &texts);
    assert!(
        app.on_library_chosen("library-refresh", &mut sh, ms(22), &texts)
            .is_empty()
    );
}

#[test]
fn confirm_remove_on_bare_shell_skips_pop() {
    let texts = strings();
    let mut app = AppState::new(true);
    let mut open = shell();
    open.open_tab(Tab::Files, ms(0));
    let _ = app.on_event(Event::PageChanged, &mut open, ms(0), &strings());
    let fscope = open.pages().unwrap().current();
    let _ = app.on_updates(
        Updates {
            files: Some(files_data(1, &[(S1, "NAS")], &[])),
            sources: Some(states_now(1, &[(S1, SourceState::Away)])),
            ..Updates::default()
        },
        &mut open,
        ms(5),
        &texts,
    );
    let _ = app.files_page_mut().show(&texts, None);
    let _ = app.on_files_chosen(fscope, "sources/0", &mut open, ms(10), &texts);
    let folder_scope = open.pages().unwrap().current();
    let _ = app
        .folder_page_mut(folder_scope)
        .unwrap()
        .show(&texts, None);
    // Open confirm sheet on a bare shell (pages() == None) so Confirm::acted returns RemoveSource.
    let mut bare = Shell::new(TIMINGS, PAGE_TIMINGS);
    let _ = app.on_files_chosen(folder_scope, "remove", &mut bare, ms(15), &texts);
    let actions = app.on_confirm_acted(1, &mut bare, ms(20));
    assert!(matches!(
        actions.as_slice(),
        [Action::Change(Change::RemoveSource(S1))]
    ));
}

#[test]
fn sheet_closed_arms_and_top_folder_guard_kill_mutants() {
    let texts = strings();
    let mut app = AppState::new(true);
    let mut sh = shell();

    // Closing an unseen/missing NOTICE_SHEET must not emit NoticeSeen (guard -> true).
    assert!(
        app.on_event(
            Event::SheetClosed(NOTICE_SHEET.to_owned()),
            &mut sh,
            ms(0),
            &strings()
        )
        .is_empty()
    );

    // Event::SheetClosed(ADD_FILES_SHEET) clears open/picking state even if overlay stays open.
    let _ = app.on_event(Event::AddFiles, &mut sh, ms(1), &strings());
    let _ = app.on_add_files_choose(&texts);
    assert!(app.on_add_files_choose(&texts).is_empty());
    let _ = app.on_event(
        Event::SheetClosed(ADD_FILES_SHEET.to_owned()),
        &mut sh,
        ms(2),
        &strings(),
    );
    assert!(matches!(
        app.on_event(Event::AddFiles, &mut sh, ms(3), &strings())
            .as_slice(),
        [Action::RenderAddFiles]
    ));

    // Event::SheetClosed(CONFIRM_SHEET) clears confirm state even while overlay stays open.
    sh.open_tab(Tab::Files, ms(5));
    let _ = app.on_event(Event::PageChanged, &mut sh, ms(5), &strings());
    let files_scope = sh.pages().unwrap().current();
    let _ = app.on_updates(
        Updates {
            files: Some(files_data(1, &[(S1, "NAS"), (S2, "USB")], &[])),
            sources: Some(states_now(
                1,
                &[(S1, SourceState::Away), (S2, SourceState::Connected)],
            )),
            ..Updates::default()
        },
        &mut sh,
        ms(10),
        &texts,
    );
    let _ = app.files_page_mut().show(&texts, None);
    let _ = app.on_files_chosen(files_scope, "sources/0", &mut sh, ms(15), &texts);
    let folder_scope = sh.pages().unwrap().current();
    let _ = app
        .folder_page_mut(folder_scope)
        .unwrap()
        .show(&texts, None);
    let _ = app.on_files_chosen(folder_scope, "remove", &mut sh, ms(20), &texts);
    let _ = app.on_event(
        Event::SheetClosed(CONFIRM_SHEET.to_owned()),
        &mut sh,
        ms(21),
        &strings(),
    );
    assert!(matches!(
        app.on_files_chosen(folder_scope, "remove", &mut sh, ms(22), &texts)
            .as_slice(),
        [Action::ShowConfirm(_)]
    ));
    // Push S2 folder on top, then confirm removing S1: S2 must stay on top (top_folder_of).
    sh.open_page(Route::Folder(folder_route(S2, None)), ms(25));
    let _ = app.on_event(Event::PageChanged, &mut sh, ms(25), &strings());
    let top_before = sh.pages().unwrap().current();
    let _ = app.on_confirm_acted(1, &mut sh, ms(30));
    assert_eq!(sh.pages().unwrap().current(), top_before);
}

/// A folder's answer with films of these ids and nothing else.
fn folder_of_films(visit: u64, ids: &[i64]) -> FolderData {
    let titles = ids.iter().map(|&id| TitleData {
        card: Card {
            id: ItemId(id),
            kind: CardKind::Film,
            key: None,
            title: format!("Film {id}"),
            show_title: None,
            year: None,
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
    });
    FolderData {
        visit,
        folders: Vec::new(),
        titles: titles.collect(),
        videos: Vec::new(),
    }
}

#[test]
fn a_folder_answer_goes_to_its_page_and_the_grid_says_which_cards_to_draw() {
    let mut app = AppState::new(true);
    let mut shell = shell();
    let texts = strings();
    shell.open_tab(Tab::Files, ms(0));
    let _ = app.on_event(Event::PageChanged, &mut shell, ms(0), &strings());
    let mut open = |app: &mut AppState, source, now| {
        shell.open_page(Route::Folder(folder_route(source, None)), ms(now));
        let _ = app.on_event(Event::PageChanged, &mut shell, ms(now), &strings());
        shell.pages().unwrap().current()
    };
    // Visits 2 and 3; the lower page is covered by the upper.
    let lower = open(&mut app, S1, 1);
    let upper = open(&mut app, S2, 2);

    let mut answer = |app: &mut AppState, visit| {
        let updates = Updates {
            folder: Some(folder_of_films(visit, &[7, 3])),
            ..Updates::default()
        };
        app.on_updates(updates, &mut shell, ms(10), &texts)
    };
    assert!(answer(&mut app, 99).is_empty());
    let actions = answer(&mut app, 2);
    assert!(matches!(
        actions.as_slice(),
        [
            Action::RenderFolder(scope),
            Action::Want { scope: wanted, requests },
            Action::RaiseVisible(ids),
        ] if *scope == lower && *wanted == lower && requests.is_empty() && ids.is_empty()
    ));
    let shown = |app: &mut AppState, scope| {
        let page = app.folder_page_mut(scope).unwrap();
        let view = page.show(&texts, None).0;
        (view.titles_count, view.title_cells.len())
    };
    assert_eq!(shown(&mut app, lower), (2, 0));
    assert_eq!(shown(&mut app, upper), (0, 0));

    let actions = app.on_folder_titles_visible(lower, 1, 2);
    assert!(matches!(
        actions.as_slice(),
        [
            Action::RenderFolder(scope),
            Action::Want { scope: wanted, requests },
            Action::RaiseVisible(ids),
        ] if *scope == lower && *wanted == lower && requests.is_empty() && *ids == [ItemId(3)]
    ));
    assert_eq!(shown(&mut app, lower), (2, 1));
    assert_eq!(
        app.folder_page_mut(lower).unwrap().visible_titles(),
        [ItemId(3)]
    );
    assert!(app.on_folder_titles_visible(Scope(999), 0, 1).is_empty());
}
