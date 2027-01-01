use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use koma_core::{
    CLOCK_TOLERANCE, DetailsItem, FileId, FileProbe, FileStat, HdrKind, ItemId, ItemKey, ItemKind,
    ItemMetadata, Job, JobKind, JobStore, JobTarget, KEEP_DETAILS_FOR, LibraryFile, MatchItem,
    MatchItemKind, MatchState, MediaTime, ProbeInfo, REFRESH_DETAILS_AFTER,
    REFRESH_INCOMPLETE_AFTER, Saved, SourceId, StoreError, VPath, job_priority,
};
use rusqlite::hooks::{AuthAction, Authorization};
use tempfile::TempDir;

use super::*;
use crate::error::DbFile;
use crate::sqlite;

struct Library {
    // Drop databases before temp dir (Windows cannot delete open files).
    databases: Databases,
    folder: TempDir,
    source: SourceId,
}

fn day(number: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs((20_000 + number) * 86_400)
}

fn stat(size: u64, modified: SystemTime) -> FileStat {
    FileStat { size, modified }
}

fn probe(hdr: HdrKind) -> ProbeInfo {
    ProbeInfo {
        duration: MediaTime::from_millis(7_200_000),
        width: Some(3840),
        height: Some(2160),
        video_codec: Some("hevc".to_owned()),
        hdr,
        details_json: Some("{\"audio\":\"flac\"}".to_owned()),
    }
}

impl Library {
    fn new() -> Library {
        let folder = tempfile::tempdir().unwrap();
        let databases = Databases::open(folder.path()).ok().unwrap();
        let source = databases.user().add_source("Films", "/films").unwrap();
        Library {
            databases,
            folder,
            source,
        }
    }

    fn path(&self, name: &str) -> VPath {
        VPath::new(self.source, name).unwrap()
    }

    fn write<T>(
        &self,
        now: SystemTime,
        f: impl FnOnce(&LibraryBatch<'_>) -> Result<T, DbError>,
    ) -> T {
        self.databases.write(now, f).unwrap()
    }

    fn add_film(&self, name: &str, file_stat: FileStat) -> (FileId, ItemId) {
        self.write(day(1), |batch| {
            let file = batch.save_file(&self.path(name), file_stat)?;
            let item = batch.add_item(ItemKind::Film, name, Some(2020))?;
            batch.add_part(item, file, 1)?;
            Ok((file, item))
        })
    }

    fn episodes(&self) -> Vec<ItemId> {
        let library = self.databases.library.lock();
        let sql = "SELECT id FROM items WHERE kind = 'episode' ORDER BY id";
        let ids = all(&library, sql, [], |row| row.get(0)).unwrap();
        ids.into_iter().map(ItemId).collect()
    }

    fn jobs_count(&self) -> i64 {
        let lib = self.databases.library.lock();
        lib.query_one("SELECT count(*) FROM jobs", [], |row| row.get(0))
            .unwrap()
    }
}

fn fail_first(databases: &Databases, left: &Arc<AtomicUsize>) {
    let left = Arc::clone(left);
    let hook = move |context: rusqlite::hooks::AuthContext<'_>| {
        let counts = matches!(
            context.action,
            AuthAction::Select
                | AuthAction::Insert { .. }
                | AuthAction::Update { .. }
                | AuthAction::Delete { .. }
                | AuthAction::Transaction { .. }
        );
        let before = |left: usize| left.checked_sub(usize::from(counts));
        match left.fetch_update(Ordering::SeqCst, Ordering::SeqCst, before) {
            Ok(1) if counts => Authorization::Deny,
            _ => Authorization::Allow,
        }
    };
    databases.library.lock().authorizer(Some(hook)).unwrap();
}

#[test]
fn file_returns_present_gone_and_missing_rows() {
    let lib = Library::new();
    let file_stat = stat(123, day(1) + Duration::from_nanos(456));
    let (file_id, _) = lib.add_film("a.mkv", file_stat);

    assert_eq!(lib.databases.file(FileId(999)), Ok(None));
    assert_eq!(
        lib.databases.file(file_id),
        Ok(Some(LibraryFile {
            id: file_id,
            path: lib.path("a.mkv"),
            stat: file_stat,
            gone: false,
            fingerprinted: false,
        }))
    );

    lib.write(day(2), |batch| {
        batch.set_fingerprint(file_id, file_stat, &[7; 32])?;
        batch.file_gone(file_id)
    });
    let after = lib.databases.file(file_id).unwrap().unwrap();
    assert!(after.gone);
    assert!(after.fingerprinted);
}

#[test]
fn probe_roundtrips_every_hdr_kind_sanitizes_values_and_guards_stat() {
    let lib = Library::new();
    let s1 = stat(100, day(1));
    let s2 = stat(200, day(2));
    let (file_id, _) = lib.add_film("hdr.mkv", s1);

    assert_eq!(lib.databases.file_probe(FileId(999)), Ok(None));
    assert_eq!(lib.databases.file_probe(file_id), Ok(None));

    let s_size = stat(200, day(1));
    let s_time = stat(100, day(2));
    // Wrong size alone or wrong modified time alone does not update.
    for wrong in [s_size, s_time] {
        assert!(!lib.write(day(1), |batch| batch.set_probe(
            file_id,
            wrong,
            &probe(HdrKind::Sdr)
        )));
        assert!(!lib.write(day(1), |batch| batch.set_probe_error(file_id, wrong, "bad")));
    }
    assert_eq!(lib.databases.file_probe(file_id), Ok(None));

    for hdr in [
        HdrKind::Sdr,
        HdrKind::Hdr10,
        HdrKind::Hlg,
        HdrKind::DolbyVision,
    ] {
        let info = probe(hdr);
        assert!(lib.write(day(1), |batch| batch.set_probe(file_id, s1, &info)));
        assert_eq!(
            lib.databases.file_probe(file_id),
            Ok(Some(FileProbe::Ok(info)))
        );
    }

    // Non-positive duration (zero and negative), width/height and empty codec normalize to None.
    for bad_duration in [MediaTime::ZERO, MediaTime::from_nanos(-1)] {
        let raw = ProbeInfo {
            duration: Some(bad_duration),
            width: Some(0),
            height: Some(0),
            video_codec: Some(String::new()),
            hdr: HdrKind::Sdr,
            details_json: None,
        };
        assert!(lib.write(day(1), |batch| batch.set_probe(file_id, s1, &raw)));
        assert_eq!(
            lib.databases.file_probe(file_id),
            Ok(Some(FileProbe::Ok(ProbeInfo {
                duration: None,
                width: None,
                height: None,
                video_codec: None,
                hdr: HdrKind::Sdr,
                details_json: None,
            })))
        );
    }

    // Probe error clears all successful probe columns.
    assert!(lib.write(day(1), |batch| batch.set_probe_error(
        file_id,
        s1,
        "bad container"
    )));
    assert_eq!(
        lib.databases.file_probe(file_id),
        Ok(Some(FileProbe::Failed("bad container".to_owned())))
    );

    // Success clears probe_error.
    let info = probe(HdrKind::Hdr10);
    assert!(lib.write(day(1), |batch| batch.set_probe(file_id, s1, &info)));
    assert_eq!(
        lib.databases.file_probe(file_id),
        Ok(Some(FileProbe::Ok(info.clone())))
    );

    // Gone files reject probe updates.
    lib.write(day(2), |batch| batch.file_gone(file_id));
    assert!(!lib.write(day(2), |batch| batch.set_probe(
        file_id,
        s1,
        &probe(HdrKind::Hlg)
    )));
    assert!(!lib.write(day(2), |batch| batch.set_probe_error(file_id, s1, "gone")));
    assert_eq!(
        lib.databases.file_probe(file_id),
        Ok(Some(FileProbe::Ok(info.clone())))
    );

    // Unchanged save_file preserves probe data; size-only or mtime-only change clears it.
    lib.write(day(3), |batch| batch.save_file(&lib.path("hdr.mkv"), s1));
    assert_eq!(
        lib.databases.file_probe(file_id),
        Ok(Some(FileProbe::Ok(info.clone())))
    );
    lib.write(day(3), |batch| {
        batch.save_file(&lib.path("hdr.mkv"), s_size)
    });
    assert_eq!(lib.databases.file_probe(file_id), Ok(None));
    assert!(lib.write(day(3), |batch| batch.set_probe(file_id, s_size, &info)));
    lib.write(day(3), |batch| batch.save_file(&lib.path("hdr.mkv"), s2));
    assert_eq!(lib.databases.file_probe(file_id), Ok(None));

    // Changing a file that only had probe_error clears probe_error too.
    assert!(lib.write(day(3), |batch| batch.set_probe_error(file_id, s2, "oops")));
    lib.write(day(4), |batch| {
        batch.save_file(&lib.path("hdr.mkv"), stat(201, day(4)))
    });
    assert_eq!(lib.databases.file_probe(file_id), Ok(None));
}

#[test]
fn move_file_preserves_or_copies_probe_and_reconciles_probe_jobs() {
    let lib = Library::new();
    let s1 = stat(10, day(1));
    let s2 = stat(10, day(2));

    // Case 1: `gone` is already probed; `new` has probe data and jobs -> keep gone's data, drop new's jobs.
    let (gone1, _) = lib.add_film("old1.mkv", s1);
    let gone_info = probe(HdrKind::DolbyVision);
    lib.write(day(1), |batch| {
        batch.set_fingerprint(gone1, s1, &[1; 32])?;
        batch.set_probe(gone1, s1, &gone_info)?;
        batch.file_gone(gone1)
    });
    let (new1, _) = lib.add_film("new1.mkv", s2);
    lib.write(day(2), |batch| {
        batch.set_probe(new1, s2, &probe(HdrKind::Sdr))?;
        batch.enqueue_job(JobTarget::Probe(new1), job_priority::NORMAL)?;
        batch.enqueue_job(JobTarget::Fingerprint(new1), job_priority::FINGERPRINT)?;
        batch.set_fingerprint(new1, s2, &[1; 32])
    });
    assert_eq!(
        lib.databases.file_probe(gone1),
        Ok(Some(FileProbe::Ok(gone_info)))
    );
    assert_eq!(lib.jobs_count(), 0);

    // Case 2: `gone` is unprobed with a pending probe job; `new` is probed -> copy probe, drop both jobs.
    let (gone2, _) = lib.add_film("old2.mkv", s1);
    lib.write(day(1), |batch| {
        batch.set_fingerprint(gone2, s1, &[2; 32])?;
        batch.enqueue_job(JobTarget::Probe(gone2), job_priority::NORMAL)?;
        batch.file_gone(gone2)
    });
    let (new2, _) = lib.add_film("new2.mkv", s2);
    let new_info = probe(HdrKind::Hdr10);
    lib.write(day(2), |batch| {
        batch.set_probe(new2, s2, &new_info)?;
        batch.enqueue_job(JobTarget::Probe(new2), job_priority::VISIBLE)?;
        batch.set_fingerprint(new2, s2, &[2; 32])
    });
    assert_eq!(
        lib.databases.file_probe(gone2),
        Ok(Some(FileProbe::Ok(new_info)))
    );
    assert_eq!(lib.jobs_count(), 0);

    // Case 3: `gone` has a probe_error -> keep gone's error, do not overwrite with new's Ok.
    let (gone3, _) = lib.add_film("old3.mkv", s1);
    lib.write(day(1), |batch| {
        batch.set_fingerprint(gone3, s1, &[3; 32])?;
        batch.set_probe_error(gone3, s1, "kept error")?;
        batch.file_gone(gone3)
    });
    let (new3, _) = lib.add_film("new3.mkv", s2);
    lib.write(day(2), |batch| {
        batch.set_probe(new3, s2, &probe(HdrKind::Sdr))?;
        batch.enqueue_job(JobTarget::Probe(new3), job_priority::NORMAL)?;
        batch.set_fingerprint(new3, s2, &[3; 32])
    });
    assert_eq!(
        lib.databases.file_probe(gone3),
        Ok(Some(FileProbe::Failed("kept error".to_owned())))
    );
    assert_eq!(lib.jobs_count(), 0);

    // Case 4: `gone` is unprobed; `new` has a probe_error -> copy error.
    let (gone4, _) = lib.add_film("old4.mkv", s1);
    lib.write(day(1), |batch| {
        batch.set_fingerprint(gone4, s1, &[4; 32])?;
        batch.file_gone(gone4)
    });
    let (new4, _) = lib.add_film("new4.mkv", s2);
    lib.write(day(2), |batch| {
        batch.set_probe_error(new4, s2, "new error")?;
        batch.set_fingerprint(new4, s2, &[4; 32])
    });
    assert_eq!(
        lib.databases.file_probe(gone4),
        Ok(Some(FileProbe::Failed("new error".to_owned())))
    );
}

#[test]
fn move_file_merges_and_preserves_unprobed_job_backoff() {
    let lib = Library::new();
    let s1 = stat(10, day(1));
    let s2 = stat(10, day(2));
    let t1 = day(2) + Duration::from_mins(2);
    let t2 = day(2) + Duration::from_mins(1);

    // Case 5: both unprobed and both have pending probe jobs -> merge max(priority), min(attempts/not_before).
    let (gone5, _) = lib.add_film("old5.mkv", s1);
    lib.write(day(1), |batch| {
        batch.set_fingerprint(gone5, s1, &[5; 32])?;
        batch.enqueue_job(JobTarget::Probe(gone5), job_priority::NORMAL)
    });
    let j5 = lib
        .databases
        .next_job(day(1), &[JobKind::Probe], None)
        .unwrap()
        .unwrap();
    lib.write(day(1), |batch| {
        batch.fail_job(j5.id, 0, t1)?;
        batch.fail_job(j5.id, 1, t1)?;
        batch.file_gone(gone5)
    });
    let (new5, _) = lib.add_film("new5.mkv", s2);
    lib.write(day(2), |batch| {
        batch.enqueue_job(JobTarget::Probe(new5), job_priority::VISIBLE)
    });
    let j5_new = lib
        .databases
        .next_job(day(2), &[JobKind::Probe], None)
        .unwrap()
        .unwrap();
    lib.write(day(2), |batch| {
        batch.fail_job(j5_new.id, 0, t2)?;
        batch.set_fingerprint(new5, s2, &[5; 32])
    });
    assert_eq!(
        lib.databases.next_job(day(2), &[JobKind::Probe], None),
        Ok(None)
    );
    let merged = lib
        .databases
        .next_job(t2, &[JobKind::Probe], None)
        .unwrap()
        .unwrap();
    assert_eq!(merged.target, JobTarget::Probe(gone5));
    assert_eq!(merged.priority, job_priority::VISIBLE);
    assert_eq!(merged.attempts, 1);
    assert_eq!(merged.not_before, t2);
    lib.write(t2, |batch| batch.complete_job(merged.id));

    // Case 6: both unprobed, only `new` has a probe job -> moves to `gone` preserving backoff despite new mtime.
    let (gone6, _) = lib.add_film("old6.mkv", s1);
    lib.write(day(1), |batch| {
        batch.set_fingerprint(gone6, s1, &[6; 32])?;
        batch.file_gone(gone6)
    });
    let (new6, _) = lib.add_film("new6.mkv", s2);
    lib.write(day(2), |batch| {
        batch.enqueue_job(JobTarget::Probe(new6), job_priority::FINGERPRINT)
    });
    let j6 = lib
        .databases
        .next_job(day(2), &[JobKind::Probe], None)
        .unwrap()
        .unwrap();
    lib.write(day(2), |batch| {
        batch.fail_job(j6.id, 0, t1)?;
        batch.set_fingerprint(new6, s2, &[6; 32])
    });
    let moved = lib
        .databases
        .next_job(t1, &[JobKind::Probe], None)
        .unwrap()
        .unwrap();
    assert_eq!(moved.target, JobTarget::Probe(gone6));
    assert_eq!(moved.priority, job_priority::FINGERPRINT);
    assert_eq!(moved.attempts, 1);
    assert_eq!(moved.not_before, t1);
    lib.write(t1, |batch| batch.complete_job(moved.id));

    // Case 7: both unprobed and neither has a probe job -> stays unprobed, no jobs created.
    let (gone7, _) = lib.add_film("old7.mkv", s1);
    lib.write(day(1), |batch| {
        batch.set_fingerprint(gone7, s1, &[7; 32])?;
        batch.file_gone(gone7)
    });
    let (new7, _) = lib.add_film("new7.mkv", s2);
    lib.write(day(2), |batch| batch.set_fingerprint(new7, s2, &[7; 32]));
    assert_eq!(lib.databases.file_probe(gone7), Ok(None));
    assert_eq!(lib.jobs_count(), 0);
}

#[test]
fn move_file_reconcile_propagates_sqlite_errors() {
    let lib = Library::new();
    let s1 = stat(10, day(1));
    let s2 = stat(10, day(2));

    let (gone8, _) = lib.add_film("old8.mkv", s1);
    lib.write(day(1), |batch| {
        batch.set_fingerprint(gone8, s1, &[8; 32])?;
        batch.file_gone(gone8)
    });
    let (new8, _) = lib.add_film("new8.mkv", s2);
    lib.write(day(2), |batch| {
        batch.enqueue_job(JobTarget::Probe(new8), job_priority::NORMAL)
    });
    let (gone9, _) = lib.add_film("old9.mkv", s1);
    lib.write(day(1), |batch| {
        batch.set_fingerprint(gone9, s1, &[9; 32])?;
        batch.enqueue_job(JobTarget::Probe(gone9), job_priority::NORMAL)?;
        batch.file_gone(gone9)
    });
    let (new9, _) = lib.add_film("new9.mkv", s2);
    lib.write(day(2), |batch| {
        batch.set_probe(new9, s2, &probe(HdrKind::Sdr)).map(drop)
    });
    let left = Arc::new(AtomicUsize::new(0));
    fail_first(&lib.databases, &left);
    for (file, hash) in [(new8, [8; 32]), (new9, [9; 32])] {
        let mut succeeded = false;
        for step in 1..200 {
            left.store(step, Ordering::SeqCst);
            let result = lib
                .databases
                .write(day(2), |batch| batch.set_fingerprint(file, s2, &hash));
            left.store(0, Ordering::SeqCst);
            if result.is_ok() {
                succeeded = true;
                break;
            }
        }
        assert!(succeeded);
    }
    assert_eq!(
        lib.databases
            .next_job(day(2), &[JobKind::Probe], None)
            .unwrap()
            .unwrap()
            .target,
        JobTarget::Probe(gone8)
    );
    assert_eq!(
        lib.databases.file_probe(gone9),
        Ok(Some(FileProbe::Ok(probe(HdrKind::Sdr))))
    );
}

fn add_episode(
    batch: &LibraryBatch<'_>,
    lib: &Library,
    show: ItemId,
    name: &str,
    season: Option<u16>,
    episode: u16,
) -> Result<ItemId, DbError> {
    let file = batch.save_file(&lib.path(name), stat(5, day(1)))?;
    let id = batch.add_item(
        ItemKind::Episode {
            show,
            season,
            episode,
        },
        name,
        None,
    )?;
    batch.add_part(id, file, 1)?;
    Ok(id)
}

#[test]
fn match_item_covers_all_kinds_and_states() {
    let lib = Library::new();
    let (film_file, film_id) = lib.add_film("film.mkv", stat(10, day(1)));
    let (show_id, ep_review, ep_found, ep_chosen, ep_abs, other_id) = lib.write(day(1), |batch| {
        let show = batch.add_show(
            &ItemKey::unmatched_show("signal", Some(2020)).unwrap(),
            "Signal",
            Some(2020),
        )?;
        let ep_review = add_episode(batch, &lib, show, "s1e2.mkv", Some(1), 2)?;
        let ep_found = add_episode(batch, &lib, show, "s1e3.mkv", Some(1), 3)?;
        let ep_abs = add_episode(batch, &lib, show, "abs5.mkv", None, 5)?;
        let ep_chosen = add_episode(batch, &lib, show, "s1e4.mkv", Some(1), 4)?;
        let other_file = batch.save_file(&lib.path("clip.mkv"), stat(3, day(1)))?;
        let other = batch.add_item(ItemKind::Other, "clip.mkv", None)?;
        batch.add_part(other, other_file, 1)?;
        batch.set_fingerprint(film_file, stat(10, day(1)), &[9; 32])?;
        batch.needs_review(ep_review)?;
        batch.set_match(ep_found, &ItemKey::episode(50, 1, 3), false)?;
        batch.set_match(ep_chosen, &ItemKey::episode(50, 1, 4), true)?;
        Ok((show, ep_review, ep_found, ep_chosen, ep_abs, other))
    });

    assert_eq!(lib.databases.match_item(ItemId(999)), Ok(None));
    assert_eq!(
        lib.databases.match_item(film_id).unwrap().unwrap(),
        MatchItem {
            id: film_id,
            kind: MatchItemKind::Film,
            title: "film.mkv".to_owned(),
            year: Some(2020),
            key: Some(ItemKey::file(10, &[9; 32])),
            state: MatchState::None,
        }
    );
    assert_eq!(
        lib.databases.match_item(show_id).unwrap().unwrap().kind,
        MatchItemKind::Show
    );
    assert_eq!(
        lib.databases.match_item(ep_review).unwrap().unwrap().state,
        MatchState::Review
    );
    assert_eq!(
        lib.databases.match_item(ep_found).unwrap().unwrap().state,
        MatchState::Found
    );
    assert_eq!(
        lib.databases.match_item(ep_chosen).unwrap().unwrap().state,
        MatchState::Chosen
    );
    assert_eq!(
        lib.databases.match_item(ep_abs).unwrap().unwrap().kind,
        MatchItemKind::Episode {
            show: show_id,
            season: None,
            episode: 5,
        }
    );
    assert_eq!(
        lib.databases.match_item(other_id).unwrap().unwrap().kind,
        MatchItemKind::Other
    );
}

#[test]
fn show_episodes_to_match_orders_and_filters_episodes() {
    let lib = Library::new();
    let (show_id, ep_s0e1, ep_s1e1, ep_s1e1_dup, ep_s1e2) = lib.write(day(1), |batch| {
        let show = batch.add_show(
            &ItemKey::unmatched_show("signal", Some(2020)).unwrap(),
            "Signal",
            Some(2020),
        )?;
        let ep_s0e1 = add_episode(batch, &lib, show, "s0e1.mkv", Some(0), 1)?;
        let ep_s1e2 = add_episode(batch, &lib, show, "s1e2.mkv", Some(1), 2)?;
        let ep_s1e1 = add_episode(batch, &lib, show, "s1e1.mkv", Some(1), 1)?;
        let ep_s1e1_dup = add_episode(batch, &lib, show, "s1e1b.mkv", Some(1), 1)?;
        let ep_found = add_episode(batch, &lib, show, "s1e3.mkv", Some(1), 3)?;
        let _ep_abs = add_episode(batch, &lib, show, "abs5.mkv", None, 5)?;
        let ep_chosen = add_episode(batch, &lib, show, "s1e4.mkv", Some(1), 4)?;
        let ep_zero = batch.save_file(&lib.path("s1e5_zero.mkv"), stat(0, day(1)))?;
        let ep_zero_id = batch.add_item(
            ItemKind::Episode {
                show,
                season: Some(1),
                episode: 5,
            },
            "s1e5_zero.mkv",
            None,
        )?;
        batch.add_part(ep_zero_id, ep_zero, 1)?;
        let gone_file = batch.save_file(&lib.path("s1e6_gone.mkv"), stat(5, day(1)))?;
        let ep_gone_id = batch.add_item(
            ItemKind::Episode {
                show,
                season: Some(1),
                episode: 6,
            },
            "s1e6_gone.mkv",
            None,
        )?;
        batch.add_part(ep_gone_id, gone_file, 1)?;
        batch.file_gone(gone_file)?;
        let other_show = batch.add_show(
            &ItemKey::unmatched_show("other", Some(2021)).unwrap(),
            "Other",
            Some(2021),
        )?;
        let _other_ep = add_episode(batch, &lib, other_show, "o_s1e1.mkv", Some(1), 1)?;
        // Fingerprint the live non-empty episodes so they become eligible; leave s1e2 un-fingerprinted.
        for name in ["s0e1.mkv", "s1e1.mkv", "s1e1b.mkv"] {
            let file = batch.save_file(&lib.path(name), stat(5, day(1)))?;
            batch.set_fingerprint(file, stat(5, day(1)), &[name.as_bytes()[3]; 32])?;
        }
        batch.needs_review(ep_s1e2)?;
        batch.set_match(ep_found, &ItemKey::episode(50, 1, 3), false)?;
        batch.set_match(ep_chosen, &ItemKey::episode(50, 1, 4), true)?;
        Ok((
            show,
            ep_s0e1,
            ep_s1e1,
            ep_s1e1_dup,
            (ep_zero_id, ep_gone_id),
        ))
    });
    let (ep_zero_id, ep_gone_id) = ep_s1e2;

    assert_eq!(
        lib.databases.show_episodes_to_match(show_id),
        Ok(vec![
            (ep_s0e1, 0, 1),
            (ep_s1e1, 1, 1),
            (ep_s1e1_dup, 1, 1),
            (ep_zero_id, 1, 5),
            (ep_gone_id, 1, 6),
        ])
    );

    // Once s1e2 is fingerprinted, it becomes eligible (review state still included).
    let s1e2_file = lib.write(day(1), |batch| {
        let file = batch.save_file(&lib.path("s1e2.mkv"), stat(5, day(1)))?;
        batch.set_fingerprint(file, stat(5, day(1)), &[99; 32])?;
        Ok(file)
    });
    let _ = s1e2_file;
    let after = lib.databases.show_episodes_to_match(show_id).unwrap();
    assert!(after.iter().any(|&(_, season, ep)| (season, ep) == (1, 2)));
}

#[test]
fn item_key_reads_stored_unkeyed_and_missing_items() {
    let lib = Library::new();
    let (file_id, keyed_film) = lib.add_film("keyed.mkv", stat(10, day(1)));
    let (_, unkeyed_film) = lib.add_film("unkeyed.mkv", stat(10, day(1)));
    lib.write(day(1), |batch| {
        batch.set_fingerprint(file_id, stat(10, day(1)), &[1; 32])?;
        assert_eq!(batch.item_key(ItemId(999))?, None);
        assert_eq!(batch.item_key(unkeyed_film)?, None);
        assert_eq!(
            batch.item_key(keyed_film)?,
            Some(ItemKey::file(10, &[1; 32]))
        );
        Ok(())
    });
}

#[test]
fn enqueue_matches_for_file_filters_kinds_states_keys_and_gone() {
    let lib = Library::new();
    let s1 = stat(10, day(1));
    let (film_file, film_keyed) = lib.add_film("film.mkv", s1);
    let (part1_file, part2_file, film_multi) = lib.write(day(1), |batch| {
        let p1 = batch.save_file(&lib.path("m_cd1.mkv"), s1)?;
        let p2 = batch.save_file(&lib.path("m_cd2.mkv"), s1)?;
        let item = batch.add_item(ItemKind::Film, "Multi", Some(2020))?;
        batch.add_part(item, p1, 1)?;
        batch.add_part(item, p2, 2)?;
        Ok((p1, p2, item))
    });
    let (_, film_review) = lib.add_film("review.mkv", s1);
    let (_, film_found) = lib.add_film("found.mkv", s1);
    let (_, film_chosen) = lib.add_film("chosen.mkv", s1);
    let (gone_file, film_gone) = lib.add_film("gone.mkv", s1);
    let (show_none, ep_s1e1, ep_abs, show_rev, ep_rev_show, other_file) =
        lib.write(day(1), |batch| {
            let show = batch.add_show(
                &ItemKey::unmatched_show("beacon", Some(2021)).unwrap(),
                "Beacon",
                Some(2021),
            )?;
            let ep_s1e1 = add_episode(batch, &lib, show, "b_s1e1.mkv", Some(1), 1)?;
            let ep_abs = add_episode(batch, &lib, show, "b_05.mkv", None, 5)?;
            let show_rev = batch.add_show(
                &ItemKey::unmatched_show("fog", Some(2022)).unwrap(),
                "Fog",
                Some(2022),
            )?;
            batch.needs_review(show_rev)?;
            let ep_rev_show = add_episode(batch, &lib, show_rev, "f_s1e1.mkv", Some(1), 1)?;
            let other_file = batch.save_file(&lib.path("clip.mkv"), s1)?;
            let other = batch.add_item(ItemKind::Other, "clip.mkv", None)?;
            batch.add_part(other, other_file, 1)?;
            batch.set_fingerprint(film_file, s1, &[1; 32])?;
            batch.set_fingerprint(part2_file, s1, &[2; 32])?;
            batch.set_fingerprint(gone_file, s1, &[3; 32])?;
            batch.file_gone(gone_file)?;
            batch.needs_review(film_review)?;
            batch.set_match(film_found, &ItemKey::movie(10), false)?;
            batch.set_match(film_chosen, &ItemKey::movie(11), true)?;
            Ok((show, ep_s1e1, ep_abs, show_rev, ep_rev_show, other_file))
        });
    let _ = (part1_file, film_gone, other_file);

    let queued = |lib: &Library| -> Vec<JobTarget> {
        let mut out = Vec::new();
        while let Some(job) = lib
            .databases
            .next_job(day(1), &[JobKind::Match], None)
            .unwrap()
        {
            out.push(job.target);
            lib.write(day(1), |batch| batch.complete_job(job.id));
        }
        out
    };

    lib.write(day(1), |batch| {
        for name in [
            "film.mkv",
            "m_cd2.mkv",
            "review.mkv",
            "found.mkv",
            "chosen.mkv",
            "gone.mkv",
            "missing.mkv",
            "b_s1e1.mkv",
            "b_05.mkv",
            "f_s1e1.mkv",
            "clip.mkv",
        ] {
            batch.enqueue_matches_for_file(&lib.path(name))?;
        }
        Ok(())
    });
    let targets = queued(&lib);
    assert!(targets.contains(&JobTarget::Match(film_keyed)));
    assert!(!targets.contains(&JobTarget::Match(film_multi)));
    assert!(!targets.contains(&JobTarget::Match(film_review)));
    assert!(!targets.contains(&JobTarget::Match(film_found)));
    assert!(!targets.contains(&JobTarget::Match(film_chosen)));
    assert!(!targets.contains(&JobTarget::Match(film_gone)));
    assert!(targets.contains(&JobTarget::Match(show_none)));
    assert!(targets.contains(&JobTarget::Match(ep_s1e1)));
    assert!(!targets.contains(&JobTarget::Match(ep_abs)));
    assert!(!targets.contains(&JobTarget::Match(show_rev)));
    assert!(targets.contains(&JobTarget::Match(ep_rev_show)));

    // Fingerprinting part 1 sets the multi-part film's key so it becomes eligible.
    lib.write(day(1), |batch| {
        batch.set_fingerprint(part1_file, s1, &[4; 32])?;
        batch.enqueue_matches_for_file(&lib.path("m_cd1.mkv"))
    });
    assert_eq!(queued(&lib), vec![JobTarget::Match(film_multi)]);
}

#[test]
fn enqueue_matches_for_file_propagates_sqlite_errors() {
    let lib = Library::new();
    let s1 = stat(10, day(1));
    let (film_file, _) = lib.add_film("film.mkv", s1);
    lib.write(day(1), |batch| {
        let show = batch.add_show(
            &ItemKey::unmatched_show("beacon", Some(2021)).unwrap(),
            "Beacon",
            Some(2021),
        )?;
        let _ = add_episode(batch, &lib, show, "b_s1e1.mkv", Some(1), 1)?;
        batch.set_fingerprint(film_file, s1, &[1; 32]).map(drop)
    });
    let left = Arc::new(AtomicUsize::new(0));
    fail_first(&lib.databases, &left);
    for path in ["film.mkv", "b_s1e1.mkv"] {
        let mut saw_err = false;
        let mut saw_ok = false;
        for step in 1..20 {
            left.store(step, Ordering::SeqCst);
            let res = lib.databases.write(day(1), |batch| {
                batch.enqueue_matches_for_file(&lib.path(path))
            });
            left.store(0, Ordering::SeqCst);
            match res {
                Ok(()) => {
                    saw_ok = true;
                    break;
                }
                Err(_) => saw_err = true,
            }
        }
        assert!(saw_err && saw_ok, "{path}");
    }
}

#[test]
fn job_queue_orders_prioritizes_skips_and_retries() {
    let lib = Library::new();
    let s1 = stat(10, day(1));
    let (file_a, item_a) = lib.add_film("a.mkv", s1);
    let (_file_b, item_b) = lib.add_film("b.mkv", s1);

    lib.write(day(1), |batch| {
        batch.enqueue_job(JobTarget::Match(item_a), job_priority::NORMAL)?;
        batch.enqueue_job(JobTarget::Probe(file_a), job_priority::NORMAL)?;
        batch.enqueue_job(JobTarget::Fingerprint(file_a), job_priority::FINGERPRINT)?;
        // Duplicate enqueue raises priority only; lower priority does not downgrade.
        batch.enqueue_job(JobTarget::Match(item_a), job_priority::VISIBLE)?;
        batch.enqueue_job(JobTarget::Match(item_a), job_priority::NORMAL)?;
        batch.enqueue_job(JobTarget::Match(item_b), job_priority::VISIBLE - 1)?;
        Ok(())
    });

    // Empty kind list returns None.
    assert_eq!(lib.databases.next_job(day(1), &[], None), Ok(None));

    // Highest priority first; skip_item skips only that match job.
    let top = lib
        .databases
        .next_job(day(1), &[JobKind::Match, JobKind::Fingerprint], None)
        .unwrap()
        .unwrap();
    assert_eq!(top.target, JobTarget::Match(item_a));
    assert_eq!(top.priority, job_priority::VISIBLE);
    assert_eq!(top.attempts, 0);

    let skipped = lib
        .databases
        .next_job(day(1), &[JobKind::Match], Some(item_a))
        .unwrap()
        .unwrap();
    assert_eq!(skipped.target, JobTarget::Match(item_b));

    // Equal-priority tie-break selects the older job id first.
    assert_eq!(
        lib.databases
            .next_job(day(1), &[JobKind::Match, JobKind::Probe], Some(item_a))
            .unwrap()
            .unwrap()
            .target,
        JobTarget::Match(item_b)
    );
    // skip_item never skips non-match jobs that share the same numeric id.
    assert_eq!(
        lib.databases
            .next_job(
                day(1),
                &[JobKind::Probe, JobKind::Fingerprint],
                Some(ItemId(file_a.0))
            )
            .unwrap()
            .unwrap()
            .target,
        JobTarget::Fingerprint(file_a)
    );
    assert_eq!(
        lib.databases
            .next_job(day(1), &[JobKind::Probe], Some(ItemId(file_a.0)))
            .unwrap()
            .unwrap()
            .target,
        JobTarget::Probe(file_a)
    );

    // Failing increments attempts and delays until the exact millisecond of not_before.
    let retry_at = day(1) + Duration::from_mins(1);
    lib.write(day(1), |batch| {
        batch.fail_job(top.id, top.attempts, retry_at)
    });
    assert_eq!(
        lib.databases
            .next_job(retry_at - Duration::from_millis(1), &[JobKind::Match], None)
            .unwrap()
            .unwrap()
            .target,
        JobTarget::Match(item_b)
    );
    let retried = lib
        .databases
        .next_job(retry_at, &[JobKind::Match], None)
        .unwrap()
        .unwrap();
    assert_eq!(retried.target, JobTarget::Match(item_a));
    assert_eq!(retried.attempts, 1);
    assert_eq!(retried.priority, job_priority::VISIBLE);
    assert_eq!(retried.not_before, retry_at);

    // Re-enqueueing does not reset backoff.
    lib.write(day(1), |batch| {
        batch.enqueue_job(JobTarget::Match(item_a), job_priority::VISIBLE)
    });
    assert_eq!(
        lib.databases
            .next_job(day(1), &[JobKind::Match], Some(item_b)),
        Ok(None)
    );

    // Negative not_before in the database clamps to UNIX_EPOCH instead of flipping future.
    lib.databases
        .library
        .lock()
        .execute(
            "UPDATE jobs SET not_before = -60000 WHERE id = ?1",
            [top.id.0],
        )
        .unwrap();
    let clamped = lib
        .databases
        .next_job(day(1), &[JobKind::Match], None)
        .unwrap()
        .unwrap();
    assert_eq!(clamped.not_before, UNIX_EPOCH);
}

#[test]
fn the_next_job_is_found_by_its_order() {
    let lib = Library::new();
    let library = lib.databases.library.lock();
    let sql = format!("EXPLAIN QUERY PLAN {NEXT_JOB}");
    let mut statement = library.prepare(&sql).unwrap();
    // The plan is made before the values are known.
    let values = vec![0; statement.parameter_count()];
    let steps = statement
        .query_map(rusqlite::params_from_iter(values), |row| {
            row.get::<_, String>(3)
        })
        .unwrap();
    let plan: String = steps.map(|step| step.unwrap() + "\n").collect();
    assert!(plan.contains("jobs_order"), "{plan}");
    // Without it every ready job is read and sorted to give one.
    assert!(!plan.contains("TEMP B-TREE"), "{plan}");
}

#[test]
fn job_queue_orders_equal_priority_by_id_and_filters_kinds() {
    let lib = Library::new();
    let s1 = stat(10, day(1));
    let (file_a, item_a) = lib.add_film("a.mkv", s1);
    let (file_b, _) = lib.add_film("b.mkv", s1);
    lib.write(day(1), |batch| {
        batch.enqueue_job(JobTarget::Probe(file_b), job_priority::NORMAL)?;
        batch.enqueue_job(JobTarget::Probe(file_a), job_priority::NORMAL)?;
        batch.enqueue_job(JobTarget::Match(item_a), job_priority::VISIBLE)
    });
    // Asking only for Probe ignores higher-priority Match and picks earlier id.
    let first = lib
        .databases
        .next_job(day(1), &[JobKind::Probe], None)
        .unwrap()
        .unwrap();
    assert_eq!(first.target, JobTarget::Probe(file_b));
    lib.write(day(1), |batch| batch.complete_job(first.id));
    let second = lib
        .databases
        .next_job(day(1), &[JobKind::Probe], None)
        .unwrap()
        .unwrap();
    assert_eq!(second.target, JobTarget::Probe(file_a));
}

#[test]
fn job_queue_triggers_reset_on_change_and_clean_up_on_delete() {
    let lib = Library::new();
    let s1 = stat(10, day(1));
    let s_size = stat(11, day(1));
    let s_time = stat(11, day(2));
    let retry_at = day(1) + Duration::from_mins(1);
    let (file_a, item_a) = lib.add_film("a.mkv", s1);

    lib.write(day(1), |batch| {
        batch.enqueue_job(JobTarget::Fingerprint(file_a), job_priority::FINGERPRINT)?;
        batch.enqueue_job(JobTarget::Probe(file_a), job_priority::NORMAL)?;
        batch.enqueue_job(JobTarget::Match(item_a), job_priority::NORMAL)
    });

    // Fail fingerprint, probe and match jobs sharing numeric id 1.
    let to_fail: Vec<_> = [JobKind::Fingerprint, JobKind::Probe, JobKind::Match]
        .into_iter()
        .map(|kind| {
            lib.databases
                .next_job(day(1), &[kind], None)
                .unwrap()
                .unwrap()
                .id
        })
        .collect();
    lib.write(day(1), |batch| {
        for job_id in to_fail {
            batch.fail_job(job_id, 0, retry_at)?;
        }
        Ok(())
    });

    // Unchanged save_file preserves backoff.
    lib.write(day(1), |batch| batch.save_file(&lib.path("a.mkv"), s1));
    assert_eq!(
        lib.databases
            .next_job(day(1), &[JobKind::Fingerprint], None),
        Ok(None)
    );

    // Size-only change resets fingerprint and probe, leaving match on same numeric id backed off.
    lib.write(day(1), |batch| batch.save_file(&lib.path("a.mkv"), s_size));
    let fp = lib
        .databases
        .next_job(day(1), &[JobKind::Fingerprint], None)
        .unwrap()
        .unwrap();
    let pr = lib
        .databases
        .next_job(day(1), &[JobKind::Probe], None)
        .unwrap()
        .unwrap();
    assert_eq!(
        (fp.target, fp.attempts, fp.not_before),
        (JobTarget::Fingerprint(file_a), 0, UNIX_EPOCH)
    );
    assert_eq!(
        (pr.target, pr.attempts, pr.not_before),
        (JobTarget::Probe(file_a), 0, UNIX_EPOCH)
    );
    assert_eq!(
        lib.databases.next_job(day(1), &[JobKind::Match], None),
        Ok(None)
    );

    // Modification-time-only change also resets fingerprint/probe backoff.
    lib.write(day(1), |batch| batch.fail_job(fp.id, fp.attempts, retry_at));
    lib.write(day(2), |batch| batch.save_file(&lib.path("a.mkv"), s_time));
    let reset = lib
        .databases
        .next_job(day(1), &[JobKind::Fingerprint], None)
        .unwrap()
        .unwrap();
    assert_eq!(
        (reset.target, reset.attempts, reset.not_before),
        (JobTarget::Fingerprint(file_a), 0, UNIX_EPOCH)
    );
    lib.write(day(40), |batch| batch.complete_job(reset.id));
    assert_eq!(
        lib.databases
            .next_job(day(40), &[JobKind::Fingerprint], None),
        Ok(None)
    );
}

#[test]
fn job_queue_delete_triggers_remove_only_matching_kind() {
    let lib = Library::new();
    let s1 = stat(10, day(1));
    let (file_a, item_a) = lib.add_film("a.mkv", s1);
    lib.write(day(1), |batch| {
        batch.enqueue_job(JobTarget::Fingerprint(file_a), job_priority::FINGERPRINT)?;
        batch.enqueue_job(JobTarget::Probe(file_a), job_priority::NORMAL)?;
        batch.enqueue_job(JobTarget::Match(item_a), job_priority::NORMAL)
    });
    assert_eq!(file_a.0, item_a.0);

    // Deleting the file removes its fingerprint and probe jobs, leaving the match job with the same numeric id.
    lib.databases
        .library
        .lock()
        .execute("DELETE FROM item_files WHERE file = ?1", [file_a.0])
        .unwrap();
    lib.databases
        .library
        .lock()
        .execute("DELETE FROM files WHERE id = ?1", [file_a.0])
        .unwrap();
    assert_eq!(
        lib.databases
            .next_job(day(1), &[JobKind::Fingerprint, JobKind::Probe], None),
        Ok(None)
    );
    assert_eq!(
        lib.databases
            .next_job(day(1), &[JobKind::Match], None)
            .unwrap()
            .unwrap()
            .target,
        JobTarget::Match(item_a)
    );

    // Deleting the item removes its match job without touching file jobs on the same numeric id.
    lib.write(day(1), |batch| {
        batch.enqueue_job(JobTarget::Probe(file_a), job_priority::NORMAL)
    });
    lib.databases
        .library
        .lock()
        .execute("DELETE FROM items WHERE id = ?1", [item_a.0])
        .unwrap();
    assert_eq!(
        lib.databases.next_job(day(1), &[JobKind::Match], None),
        Ok(None)
    );
    assert_eq!(
        lib.databases
            .next_job(day(1), &[JobKind::Probe], None)
            .unwrap()
            .unwrap()
            .target,
        JobTarget::Probe(file_a)
    );
}

type StoreCheck = fn(&dyn JobStore, FileId, ItemId) -> Result<(), StoreError>;

/// Every read of the store, and a batch that fails to begin.
const STORE_CHECKS: [StoreCheck; 9] = [
    |s, _, i| s.details_item(i).map(drop),
    |s, _, i| s.folder_is_shared(i, SourceId(1), None, false).map(drop),
    |s, _, i| {
        s.write_jobs(day(3), &mut |batch| {
            batch.save_details(i, &ItemMetadata::default(), Saved::Never)
        })
    },
    |s, f, _| s.file(f).map(drop),
    |s, f, _| s.file_probe(f).map(drop),
    |s, _, i| s.match_item(i).map(drop),
    |s, _, i| s.show_episodes_to_match(i).map(drop),
    |s, _, _| s.next_job(day(3), &[JobKind::Match], None).map(drop),
    |s, _, _| s.write_jobs(day(3), &mut |_| Ok(())),
];

/// The part of the next test that is about the details of its item.
fn saves_and_reads_details(lib: &Library, item: ItemId) {
    let store: &dyn JobStore = &lib.databases;
    store
        .write_jobs(day(2), &mut |batch| {
            let key = ItemKey::movie(99);
            assert!(batch.item_is(item, Some(&key), MatchState::Found)?);
            batch.save_details(item, &ItemMetadata::default(), Saved::Provider(day(2)))
        })
        .unwrap();
    let details = store.details_item(item).unwrap().unwrap();
    assert_eq!(details.saved, Saved::Provider(day(2)));
    assert!(store.item_metadata(item).unwrap().is_some());
    assert_eq!(store.item_metadata(ItemId(999)).unwrap(), None);
    // The job's own two calls: another state is another item, and a run for a picture is counted.
    let job = || store.next_job(day(2), &[JobKind::Enrich], None).unwrap();
    let waiting = job().unwrap();
    store
        .write_jobs(day(2), &mut |batch| {
            assert!(!batch.item_is(item, Some(&ItemKey::movie(99)), MatchState::Chosen)?);
            batch.count_miss(waiting.id)
        })
        .unwrap();
    assert_eq!(job().unwrap().misses, waiting.misses + 1);
    assert!(
        !store
            .folder_is_shared(item, lib.source, None, false)
            .unwrap()
    );
}

#[test]
fn databases_work_through_the_job_store_trait() {
    let lib = Library::new();
    let s1 = stat(10, day(1));
    let (file_id, item_id) = lib.add_film("trait.mkv", s1);
    let store: &dyn JobStore = &lib.databases;

    store
        .write_jobs(day(1), &mut |batch| {
            batch.set_fingerprint(file_id, s1, &[5; 32])?;
            assert_eq!(batch.item_key(item_id)?, Some(ItemKey::file(10, &[5; 32])));
            batch.enqueue_matches_for_file(&lib.path("trait.mkv"))?;
            batch.set_probe(file_id, s1, &probe(HdrKind::Hdr10))?;
            batch.needs_review(item_id)?;
            Ok(())
        })
        .unwrap();

    assert!(store.file(file_id).unwrap().unwrap().fingerprinted);
    assert_eq!(
        store.file_probe(file_id).unwrap(),
        Some(FileProbe::Ok(probe(HdrKind::Hdr10)))
    );
    assert_eq!(
        store.match_item(item_id).unwrap().unwrap().state,
        MatchState::Review
    );
    assert_eq!(store.show_episodes_to_match(item_id).unwrap(), vec![]);
    let job = store
        .next_job(day(1), &[JobKind::Match], None)
        .unwrap()
        .unwrap();
    assert_eq!(job.priority, job_priority::NORMAL);
    store
        .write_jobs(day(1), &mut |batch| {
            batch.enqueue_job(JobTarget::Match(item_id), job_priority::VISIBLE)?;
            batch.set_probe_error(file_id, s1, "err")?;
            assert_eq!(
                batch.set_match(item_id, &ItemKey::movie(99), false)?,
                Some(item_id)
            );
            batch.fail_job(job.id, job.attempts, day(1) + LONGEST_WAIT)
        })
        .unwrap();
    assert_eq!(
        store.file_probe(file_id).unwrap(),
        Some(FileProbe::Failed("err".to_owned()))
    );
    assert_eq!(
        store.match_item(item_id).unwrap().unwrap().state,
        MatchState::Found
    );
    assert_eq!(
        store.next_job(day(1), &[JobKind::Match], None).unwrap(),
        None
    );
    let retried = store
        .next_job(day(2), &[JobKind::Match], None)
        .unwrap()
        .unwrap();
    assert_eq!(retried.attempts, 1);
    assert_eq!(retried.priority, job_priority::VISIBLE);
    store
        .write_jobs(day(2), &mut |batch| batch.complete_job(retried.id))
        .unwrap();
    saves_and_reads_details(&lib, item_id);
    assert_eq!(
        store.next_job(day(2), &[JobKind::Match], None).unwrap(),
        None
    );

    // Closure error rolls back.
    let err = store
        .write_jobs(day(2), &mut |batch| {
            batch.enqueue_job(JobTarget::Probe(file_id), job_priority::VISIBLE)?;
            Err(StoreError::Failed("abort".to_owned()))
        })
        .unwrap_err();
    assert_eq!(err, StoreError::Failed("abort".to_owned()));
    // Only the details of the matched film wait.
    assert_eq!(lib.jobs_count(), 1);

    // Read and begin-batch errors map to StoreError.
    let left = Arc::new(AtomicUsize::new(0));
    fail_first(&lib.databases, &left);
    for check in STORE_CHECKS {
        left.store(1, Ordering::SeqCst);
        assert!(matches!(
            check(store, file_id, item_id),
            Err(StoreError::Failed(_))
        ));
    }
    left.store(0, Ordering::SeqCst);
    // What is stored about an item is read on the reading connection.
    let deny = |_: rusqlite::hooks::AuthContext<'_>| Authorization::Deny;
    sqlite::lock(&lib.databases.reader)
        .connection
        .authorizer(Some(deny))
        .unwrap();
    assert!(matches!(
        store.item_metadata(item_id),
        Err(StoreError::Failed(_))
    ));

    assert_eq!(
        to_store_error(DbError::Damaged(DbFile::Library)),
        StoreError::Damaged
    );
}

/// The enrichment jobs, as `(target, priority, attempts, not_before)`, by target.
fn detail_jobs(lib: &Library) -> Vec<(i64, i64, i64, i64)> {
    let library = lib.databases.library.lock();
    let sql = "SELECT target, priority, attempts, not_before FROM jobs WHERE kind = 'enrich' ORDER BY target";
    all(&library, sql, [], |row| {
        <(i64, i64, i64, i64)>::try_from(row)
    })
    .unwrap()
}

/// The items that wait for their details.
fn queued(lib: &Library) -> Vec<ItemId> {
    let jobs = detail_jobs(lib).into_iter();
    jobs.map(|job| ItemId(job.0)).collect()
}

fn forget_jobs(lib: &Library) {
    let library = lib.databases.library.lock();
    library.execute("DELETE FROM jobs", []).unwrap();
}

fn matched(lib: &Library, item: ItemId, key: &ItemKey, by_user: bool) {
    lib.write(day(1), |batch| batch.set_match(item, key, by_user));
}

fn item_of(lib: &Library, file: FileId) -> ItemId {
    let library = lib.databases.library.lock();
    let sql = "SELECT item FROM item_files WHERE file = ?1";
    ItemId(library.query_one(sql, [file.0], |row| row.get(0)).unwrap())
}

fn fingerprinted(lib: &Library, file: FileId, content: u8) {
    let stat = stat(content.into(), day(1));
    assert!(lib.write(day(1), |batch| {
        batch.set_fingerprint(file, stat, &[content; 32])
    }));
}

fn add_episode_item(
    batch: &LibraryBatch<'_>,
    show: ItemId,
    episode: u16,
) -> Result<ItemId, DbError> {
    let kind = ItemKind::Episode {
        show,
        season: Some(1),
        episode,
    };
    batch.add_item(kind, "Pilot", None)
}

fn add_show(lib: &Library, name: &str) -> ItemId {
    let key = ItemKey::unmatched_show(name, None).unwrap();
    lib.write(day(1), |batch| batch.add_show(&key, name, None))
}

/// An episode with a file of its own, fingerprinted with `content`.
fn add_numbered(
    lib: &Library,
    show: ItemId,
    season: Option<u16>,
    episode: u16,
    content: u8,
) -> (FileId, ItemId) {
    let added = lib.write(day(1), |batch| {
        let file = batch.save_file(
            &lib.path(&format!("{content}.mkv")),
            stat(content.into(), day(1)),
        )?;
        let kind = ItemKind::Episode {
            show,
            season,
            episode,
        };
        let item = batch.add_item(kind, "Pilot", None)?;
        batch.add_part(item, file, 1)?;
        Ok((file, item))
    });
    fingerprinted(lib, added.0, content);
    added
}

#[test]
fn a_match_queues_the_details() {
    let lib = Library::new();
    let (_, film) = lib.add_film("a", stat(1, day(1)));
    assert_eq!(queued(&lib), []);
    matched(&lib, film, &ItemKey::movie(7), false);
    assert_eq!(detail_jobs(&lib), [(film.0, -10, 0, 0)]);
    let show = add_show(&lib, "bloom");
    assert_eq!(queued(&lib), [film]);
    matched(&lib, show, &ItemKey::show(7), true);
    assert_eq!(queued(&lib), [film, show]);
    // Also for an item that has its match from the start, which no call makes today.
    let sql = "INSERT INTO items (kind, title, sort_title, added, state) VALUES ('film', 'b', 'b', 0, 'chosen')
        RETURNING id";
    let library = lib.databases.library.lock();
    let born = ItemId(library.query_one(sql, [], |row| row.get(0)).unwrap());
    drop(library);
    assert_eq!(queued(&lib), [film, show, born]);
}

#[test]
fn a_new_title_starts_a_job_that_was_left_behind_anew() {
    let lib = Library::new();
    let library = lib.databases.library.lock();
    let sql = "INSERT INTO jobs (kind, target, priority, attempts, misses, not_before)
            VALUES ('enrich', 500, -10, 4, 3, 5000);
        INSERT INTO items (id, kind, title, sort_title, added, state)
            VALUES (500, 'film', 'a', 'a', 0, 'chosen');";
    library.execute_batch(sql).unwrap();
    drop(library);
    assert_eq!(detail_jobs(&lib), [(500, -10, 0, 0)]);
    assert_eq!(enrich_job(&lib, day(1)).misses, 0);
}

#[test]
fn a_first_key_queues_the_details_of_a_kept_title() {
    let lib = Library::new();
    let (copy, film) = lib.add_film("a", stat(1, day(1)));
    lib.write(day(1), |batch| batch.keep_name(film));
    forget_jobs(&lib);
    fingerprinted(&lib, copy, 1);
    assert_eq!(queued(&lib), [film]);
}

#[test]
fn an_episode_sent_to_review_keeps_the_wait_of_its_job() {
    let lib = Library::new();
    let show = add_show(&lib, "bloom");
    let (_, episode) = add_numbered(&lib, show, Some(1), 1, 1);
    let library = lib.databases.library.lock();
    let sql = "UPDATE jobs SET attempts = 4, not_before = 5000 WHERE kind = 'enrich'";
    library.execute(sql, []).unwrap();
    drop(library);
    lib.write(day(1), |batch| batch.needs_review(episode));
    assert_eq!(detail_jobs(&lib), [(episode.0, -10, 4, 5000)]);
}

#[test]
fn another_match_queues_them_again() {
    let lib = Library::new();
    let (_, film) = lib.add_film("a", stat(1, day(1)));
    matched(&lib, film, &ItemKey::movie(7), false);
    forget_jobs(&lib);
    matched(&lib, film, &ItemKey::movie(8), true);
    assert_eq!(queued(&lib), [film]);
    // Also when both are chosen.
    forget_jobs(&lib);
    matched(&lib, film, &ItemKey::movie(9), true);
    assert_eq!(queued(&lib), [film]);
}

#[test]
fn keeping_the_name_queues_them() {
    let lib = Library::new();
    let (video, film) = lib.add_film("a", stat(1, day(1)));
    fingerprinted(&lib, video, 1);
    lib.write(day(1), |batch| batch.needs_review(film));
    assert_eq!(queued(&lib), []);
    // Without a match the key stays, and only the state says that the user keeps the video's details.
    lib.write(day(1), |batch| batch.keep_name(film));
    assert_eq!(queued(&lib), [film]);
    // The same for a film that was never sent to review.
    let (_, fresh) = lib.add_film("b", stat(2, day(1)));
    lib.write(day(1), |batch| batch.keep_name(fresh));
    assert_eq!(queued(&lib), [film, fresh]);
    forget_jobs(&lib);
    // A match that is taken back changes the key.
    matched(&lib, film, &ItemKey::movie(7), true);
    forget_jobs(&lib);
    lib.write(day(1), |batch| batch.keep_name(film));
    assert_eq!(queued(&lib), [film]);
    let show = add_show(&lib, "bloom");
    lib.write(day(1), |batch| batch.keep_name(show));
    assert_eq!(queued(&lib), [film, show]);
}

#[test]
fn a_film_without_a_match_queues_nothing() {
    let lib = Library::new();
    let (video, film) = lib.add_film("a", stat(1, day(1)));
    assert_eq!(queued(&lib), []);
    fingerprinted(&lib, video, 1);
    assert_eq!(queued(&lib), []);
    lib.write(day(1), |batch| batch.needs_review(film));
    assert_eq!(queued(&lib), []);
    // New content under the name of a chosen film takes the match back.
    matched(&lib, film, &ItemKey::movie(7), true);
    forget_jobs(&lib);
    lib.write(day(2), |batch| {
        batch.save_file(&lib.path("a"), stat(2, day(2)))
    });
    assert!(lib.write(day(2), |batch| {
        batch.set_fingerprint(video, stat(2, day(2)), &[2; 32])
    }));
    let new = item_of(&lib, video);
    assert_ne!(new, film);
    assert_eq!(queued(&lib), []);
}

#[test]
fn every_new_episode_queues_its_details() {
    let lib = Library::new();
    let shows = ["none", "review", "found", "chosen"].map(|name| add_show(&lib, name));
    lib.write(day(1), |batch| batch.needs_review(shows[1]));
    matched(&lib, shows[2], &ItemKey::show(2), false);
    matched(&lib, shows[3], &ItemKey::show(3), true);
    forget_jobs(&lib);
    let mut episodes = Vec::new();
    for (content, show) in (1..).zip(shows) {
        episodes.push(add_numbered(&lib, show, Some(1), 1, content).1);
    }
    episodes.push(add_numbered(&lib, shows[0], None, 2, 9).1);
    lib.write(day(1), |batch| {
        let other = batch.add_item(ItemKind::Other, "clip", None)?;
        episodes.push(other);
        Ok(())
    });
    assert_eq!(queued(&lib), episodes);
    assert!(detail_jobs(&lib).iter().all(|job| job.1 == -10));
}

#[test]
fn an_episode_that_is_split_off_queues_its_details() {
    // By a match of the show that is taken back: the second version is new, without a match.
    let lib = Library::new();
    let show = add_show(&lib, "bloom");
    matched(&lib, show, &ItemKey::show(7), false);
    let (_, first) = add_numbered(&lib, show, Some(1), 1, 1);
    let (_, second) = add_numbered(&lib, show, Some(1), 1, 2);
    let key = ItemKey::episode(7, 1, 1);
    matched(&lib, first, &key, false);
    matched(&lib, second, &key, false);
    forget_jobs(&lib);
    lib.write(day(1), |batch| batch.keep_name(show));
    let episodes = lib.episodes();
    assert_eq!(episodes.len(), 2);
    let mut expected = episodes.clone();
    expected.insert(0, show);
    expected.sort_by_key(|item| item.0);
    assert_eq!(queued(&lib), expected);

    // By a choice: new content under one of the two versions of a chosen episode.
    let lib = Library::new();
    let show = add_show(&lib, "bloom");
    let (_, first) = add_numbered(&lib, show, Some(1), 1, 1);
    let (file, second) = add_numbered(&lib, show, Some(1), 1, 2);
    matched(&lib, first, &key, true);
    matched(&lib, second, &key, true);
    forget_jobs(&lib);
    lib.write(day(2), |batch| {
        batch.save_file(&lib.path("2.mkv"), stat(3, day(2)))
    });
    assert!(lib.write(day(2), |batch| {
        batch.set_fingerprint(file, stat(3, day(2)), &[3; 32])
    }));
    let new = item_of(&lib, file);
    assert_ne!(new, first);
    assert!(queued(&lib).contains(&new));
}

#[test]
fn episodes_of_a_show_that_is_taken_back_queue_theirs() {
    let lib = Library::new();
    let show = add_show(&lib, "bloom");
    matched(&lib, show, &ItemKey::show(7), false);
    let (_, first) = add_numbered(&lib, show, Some(1), 1, 1);
    let (_, second) = add_numbered(&lib, show, Some(1), 2, 2);
    matched(&lib, first, &ItemKey::episode(7, 1, 1), false);
    matched(&lib, second, &ItemKey::episode(7, 1, 2), false);
    forget_jobs(&lib);
    lib.write(day(1), |batch| batch.keep_name(show));
    assert_eq!(queued(&lib), [show, first, second]);
}

#[test]
fn details_wait_behind_matches() {
    let lib = Library::new();
    let (_, film) = lib.add_film("a", stat(1, day(1)));
    matched(&lib, film, &ItemKey::movie(7), false);
    let priority = detail_jobs(&lib)[0].1;
    assert!(priority < i64::from(job_priority::NORMAL));
}

#[test]
fn choosing_what_was_found_queues_nothing() {
    let lib = Library::new();
    let (_, film) = lib.add_film("a", stat(1, day(1)));
    let (_, other) = lib.add_film("b", stat(2, day(1)));
    matched(&lib, film, &ItemKey::movie(7), false);
    matched(&lib, other, &ItemKey::movie(8), true);
    forget_jobs(&lib);
    matched(&lib, film, &ItemKey::movie(7), true);
    matched(&lib, film, &ItemKey::movie(7), true);
    matched(&lib, other, &ItemKey::movie(8), true);
    assert_eq!(queued(&lib), []);
}

#[test]
fn a_waiting_job_starts_anew_with_another_match() {
    let lib = Library::new();
    let (_, film) = lib.add_film("a", stat(1, day(1)));
    matched(&lib, film, &ItemKey::movie(7), false);
    let wait = |lib: &Library| {
        let library = lib.databases.library.lock();
        let sql =
            "UPDATE jobs SET attempts = 4, misses = 3, not_before = 5000 WHERE kind = 'enrich'";
        library.execute(sql, []).unwrap();
    };
    let misses = |lib: &Library| enrich_job(lib, day(2)).misses;
    wait(&lib);
    matched(&lib, film, &ItemKey::movie(7), true);
    assert_eq!(detail_jobs(&lib), [(film.0, -10, 4, 5000)]);
    assert_eq!(misses(&lib), 3);
    matched(&lib, film, &ItemKey::movie(8), true);
    assert_eq!(detail_jobs(&lib), [(film.0, -10, 0, 0)]);
    assert_eq!(misses(&lib), 0);
}

fn enrich_job(lib: &Library, now: SystemTime) -> Job {
    let job = lib.databases.next_job(now, &[JobKind::Enrich], None);
    job.unwrap().unwrap()
}

#[test]
fn a_job_counts_the_runs_that_come_back_for_a_picture() {
    let lib = Library::new();
    matched_film(&lib, "a", 7);
    let job = enrich_job(&lib, day(2));
    assert_eq!((job.attempts, job.misses), (0, 0));
    lib.write(day(2), |batch| batch.count_miss(job.id));
    lib.write(day(2), |batch| batch.count_miss(job.id));
    let job = enrich_job(&lib, day(2));
    assert_eq!((job.attempts, job.misses), (0, 2));
}

#[test]
fn what_saved_details_came_from_is_read_back() {
    let lib = Library::new();
    let film = matched_film(&lib, "a", 7);
    assert_eq!(details_item(&lib, film).saved, Saved::Never);
    for saved in [
        Saved::Empty,
        Saved::Files,
        Saved::Provider(day(3)),
        Saved::Never,
    ] {
        lib.write(day(4), |batch| batch.save_details(film, &complete(), saved));
        assert_eq!(details_item(&lib, film).saved, saved);
    }
}

const DAY: Duration = Duration::from_hours(24);
const SECOND: Duration = Duration::from_secs(1);

/// A film with a match, one file each, with the items in the order of `names`.
fn matched_film(lib: &Library, name: &str, id: u64) -> ItemId {
    let (_, film) = lib.add_film(name, stat(id, day(1)));
    matched(lib, film, &ItemKey::movie(id), false);
    film
}

/// Saves details that a provider answered at `at`.
fn save(lib: &Library, item: ItemId, metadata: &ItemMetadata, at: SystemTime) {
    let saved = Saved::Provider(at);
    lib.write(at, |batch| batch.save_details(item, metadata, saved));
}

/// Details that lack nothing that would bring them back early.
fn complete() -> ItemMetadata {
    ItemMetadata {
        overview: Some("An overview.".to_owned()),
        poster_hash: Some("poster".to_owned()),
        backdrop_hash: Some("backdrop".to_owned()),
        released: Some("1994-03-01".to_owned()),
        ..ItemMetadata::default()
    }
}

/// The items that `queue_old_details` queues at `now`.
fn old_at(lib: &Library, now: SystemTime) -> Vec<ItemId> {
    forget_jobs(lib);
    lib.databases.queue_old_details(now).unwrap();
    assert!(
        detail_jobs(lib)
            .iter()
            .all(|job| job.1 == i64::from(job_priority::DETAILS))
    );
    queued(lib)
}

fn details_item(lib: &Library, item: ItemId) -> DetailsItem {
    lib.databases.details_item(item).unwrap().unwrap()
}

fn paths(lib: &Library, item: ItemId) -> Vec<String> {
    let files = details_item(lib, item).files;
    files.iter().map(|file| file.path().to_owned()).collect()
}

/// Makes `file` the given version and part of `item`.
fn place(lib: &Library, file: FileId, item: ItemId, version: i64, part: i64) {
    let library = lib.databases.library.lock();
    let sql =
        "INSERT OR REPLACE INTO item_files (item, file, version, part) VALUES (?1, ?2, ?3, ?4)";
    library
        .execute(sql, [item.0, file.0, version, part])
        .unwrap();
}

fn file_at(lib: &Library, path: &str) -> FileId {
    lib.write(day(1), |batch| {
        batch.save_file(&lib.path(path), stat(1, day(1)))
    })
}

fn gone(lib: &Library, file: FileId) {
    lib.write(day(1), |batch| batch.file_gone(file));
}

#[test]
fn enrich_jobs_are_read_only_when_wanted() {
    let lib = Library::new();
    let film = matched_film(&lib, "a", 7);
    let others = [JobKind::Fingerprint, JobKind::Probe, JobKind::Match];
    assert_eq!(lib.databases.next_job(day(1), &others, None), Ok(None));
    let job = lib
        .databases
        .next_job(day(1), &[JobKind::Enrich], Some(film))
        .unwrap()
        .unwrap();
    assert_eq!(job.target, JobTarget::Enrich(film));
    // The triggers write the same priority as the constant.
    assert_eq!(job.priority, job_priority::DETAILS);
    lib.write(day(1), |batch| {
        batch.enqueue_job(JobTarget::Enrich(film), job_priority::VISIBLE)
    });
    let raised = lib.databases.next_job(day(1), &[JobKind::Enrich], None);
    let raised = raised.unwrap().unwrap();
    assert_eq!(
        (raised.id, raised.priority),
        (job.id, job_priority::VISIBLE)
    );
}

#[test]
fn an_item_gives_its_files_in_order() {
    let lib = Library::new();
    let (first, film) = lib.add_film("m.mkv", stat(1, day(1)));
    // By version, then part, then path, whatever the order of their ids.
    let rest = [
        ("a.mkv", 2, 2),
        ("z.mkv", 2, 1),
        ("y.mkv", 1, 2),
        ("b.mkv", 3, 1),
    ];
    for (path, version, part) in rest {
        place(&lib, file_at(&lib, path), film, version, part);
    }
    place(&lib, first, film, 1, 1);
    assert_eq!(
        paths(&lib, film),
        ["m.mkv", "y.mkv", "z.mkv", "a.mkv", "b.mkv"]
    );
    let item = details_item(&lib, film);
    assert_eq!(
        (item.id, item.kind, item.key, item.state, item.saved),
        (
            film,
            MatchItemKind::Film,
            None,
            MatchState::None,
            Saved::Never
        )
    );
    assert_eq!(lib.databases.details_item(ItemId(999)), Ok(None));
}

#[test]
fn a_show_gives_the_files_of_its_episodes() {
    let lib = Library::new();
    let show = add_show(&lib, "bloom");
    let numbers = [(Some(1), 3), (Some(2), 1), (None, 7)];
    let mut episodes = Vec::new();
    for (content, (season, number)) in (1..).zip(numbers) {
        episodes.push(add_numbered(&lib, show, season, number, content).1);
    }
    // All are version 1, part 1, so the path decides.
    for (path, episode) in [("c.mkv", episodes[2]), ("b.mkv", episodes[0])] {
        place(&lib, file_at(&lib, path), episode, 2, 1);
    }
    assert_eq!(
        paths(&lib, show),
        ["1.mkv", "2.mkv", "3.mkv", "b.mkv", "c.mkv"]
    );
    assert_eq!(details_item(&lib, show).kind, MatchItemKind::Show);
    let episode = details_item(&lib, episodes[1]);
    assert_eq!(
        episode.kind,
        MatchItemKind::Episode {
            show,
            season: Some(2),
            episode: 1
        }
    );
    assert_eq!(paths(&lib, episodes[1]), ["2.mkv"]);
    let other = lib.write(day(1), |batch| {
        batch.add_item(ItemKind::Other, "clip", None)
    });
    let item = details_item(&lib, other);
    assert_eq!((item.kind, item.files), (MatchItemKind::Other, Vec::new()));
}

#[test]
fn missing_files_are_left_out() {
    let lib = Library::new();
    let (first, film) = lib.add_film("a.mkv", stat(1, day(1)));
    place(&lib, file_at(&lib, "b.mkv"), film, 2, 1);
    gone(&lib, first);
    assert_eq!(paths(&lib, film), ["b.mkv"]);
}

#[test]
fn a_double_episode_gives_its_file_once() {
    let lib = Library::new();
    let show = add_show(&lib, "bloom");
    let (file, _) = add_numbered(&lib, show, Some(1), 1, 1);
    let (_, second) = add_numbered(&lib, show, Some(1), 2, 2);
    place(&lib, file, second, 2, 1);
    assert_eq!(paths(&lib, show), ["1.mkv", "2.mkv"]);
}

#[test]
fn details_are_saved_with_their_time() {
    let lib = Library::new();
    let film = matched_film(&lib, "a", 7);
    save(&lib, film, &complete(), day(5));
    assert_eq!(details_item(&lib, film).saved, Saved::Provider(day(5)));
    let stored = lib.databases.item_details(film).unwrap().unwrap().metadata;
    assert_eq!(stored.overview.as_deref(), Some("An overview."));
    save(&lib, film, &complete(), day(9));
    assert_eq!(details_item(&lib, film).saved, Saved::Provider(day(9)));
    // A title without a match has details too.
    let (_, kept) = lib.add_film("b", stat(2, day(1)));
    save(&lib, kept, &complete(), day(5));
    assert_eq!(details_item(&lib, kept).saved, Saved::Provider(day(5)));
    save(&lib, ItemId(999), &complete(), day(5));
}

#[test]
fn an_item_is_what_it_was_read_as() {
    let lib = Library::new();
    let film = matched_film(&lib, "a", 7);
    let (_, bare) = lib.add_film("b", stat(2, day(1)));
    let is = |item, key: Option<ItemKey>, state| {
        lib.write(day(5), |batch| batch.item_is(item, key.as_ref(), state))
    };
    let seven = Some(ItemKey::movie(7));
    assert!(is(film, seven.clone(), MatchState::Found));
    assert!(!is(film, Some(ItemKey::movie(8)), MatchState::Found));
    assert!(!is(film, None, MatchState::Found));
    assert!(!is(film, seven.clone(), MatchState::Chosen));
    assert!(is(bare, None, MatchState::None));
    assert!(!is(bare, seven, MatchState::None));
    assert!(!is(bare, None, MatchState::Review));
    assert!(!is(ItemId(999), None, MatchState::None));
}

#[test]
fn forgotten_details_have_no_time() {
    let lib = Library::new();
    let film = matched_film(&lib, "a", 7);
    save(&lib, film, &complete(), day(5));
    matched(&lib, film, &ItemKey::movie(8), false);
    assert_eq!(details_item(&lib, film).saved, Saved::Never);
    save(&lib, film, &complete(), day(5));
    lib.write(day(6), |batch| batch.keep_name(film));
    assert_eq!(details_item(&lib, film).saved, Saved::Never);
}

#[test]
fn a_new_key_makes_saved_details_old() {
    let lib = Library::new();
    // A kept film that gets a match; details of its files are not those of the match.
    let (copy, film) = lib.add_film("a", stat(1, day(1)));
    lib.write(day(1), |batch| batch.keep_name(film));
    save(&lib, film, &complete(), day(5));
    // The first fingerprint gives it a key.
    fingerprinted(&lib, copy, 1);
    assert_eq!(details_item(&lib, film).saved, Saved::Never);
    save(&lib, film, &complete(), day(5));
    matched(&lib, film, &ItemKey::movie(7), true);
    assert_eq!(details_item(&lib, film).saved, Saved::Never);
    // The same match again changes nothing.
    save(&lib, film, &complete(), day(5));
    matched(&lib, film, &ItemKey::movie(7), true);
    assert_eq!(details_item(&lib, film).saved, Saved::Provider(day(5)));
    // An episode of a show in review has the details of its file, until its show is matched.
    let show = add_show(&lib, "bloom");
    let (_, episode) = add_numbered(&lib, show, Some(1), 1, 2);
    save(&lib, episode, &complete(), day(5));
    matched(&lib, episode, &ItemKey::episode(50, 1, 1), false);
    assert_eq!(details_item(&lib, episode).saved, Saved::Never);
}

#[test]
fn old_details_are_queued_and_new_ones_are_not() {
    let lib = Library::new();
    let now = day(1000);
    let ages = [
        REFRESH_DETAILS_AFTER + SECOND,
        DAY,
        KEEP_DETAILS_FOR,
        REFRESH_DETAILS_AFTER,
        REFRESH_DETAILS_AFTER.checked_sub(SECOND).unwrap(),
    ];
    let mut films = Vec::new();
    for (id, age) in (1..).zip(ages) {
        let film = matched_film(&lib, &id.to_string(), id);
        save(&lib, film, &complete(), now - age);
        films.push(film);
    }
    assert_eq!(old_at(&lib, now), [films[0], films[2]]);
}

#[test]
fn a_title_that_was_never_saved_and_lost_its_job_is_queued() {
    let lib = Library::new();
    let now = day(1000);
    let matched_one = matched_film(&lib, "a", 7);
    let (_, kept) = lib.add_film("b", stat(2, day(1)));
    lib.write(day(1), |batch| batch.keep_name(kept));
    // Neither looked at, nor sure: these get nothing.
    let (_, unsure) = lib.add_film("c", stat(3, day(1)));
    lib.write(day(1), |batch| batch.needs_review(unsure));
    lib.add_film("d", stat(4, day(1)));
    assert_eq!(old_at(&lib, now), [matched_one, kept]);
    // Once saved, a kept title has nothing that gets old.
    save(&lib, kept, &complete(), now);
    assert_eq!(old_at(&lib, now), [matched_one]);
}

#[test]
fn incomplete_details_are_queued_after_a_week() {
    let lib = Library::new();
    let now = day(1000);
    let old = now - REFRESH_INCOMPLETE_AFTER - SECOND;
    let without = |change: fn(&mut ItemMetadata)| {
        let mut metadata = complete();
        change(&mut metadata);
        metadata
    };
    let no_overview = without(|m| m.overview = None);
    let no_poster = without(|m| m.poster_hash = None);
    let no_still = without(|m| m.backdrop_hash = None);
    let films = [
        (no_overview.clone(), old),
        (no_poster.clone(), old),
        // A film needs no backdrop.
        (no_still.clone(), old),
        (complete(), old),
        (no_overview.clone(), now - REFRESH_INCOMPLETE_AFTER),
        (no_overview.clone(), now - REFRESH_INCOMPLETE_AFTER + SECOND),
        (
            ItemMetadata {
                released: None,
                ..complete()
            },
            old,
        ),
    ];
    let mut queued_films = Vec::new();
    for (id, (metadata, at)) in (1..).zip(films) {
        let film = matched_film(&lib, &id.to_string(), id);
        save(&lib, film, &metadata, at);
        queued_films.push(film);
    }
    let show = add_show(&lib, "bloom");
    matched(&lib, show, &ItemKey::show(50), false);
    save(&lib, show, &no_still, old);
    let mut episodes = Vec::new();
    for (content, metadata) in (101..).zip([no_still.clone(), no_poster.clone()]) {
        let number = u16::from(content);
        let (_, episode) = add_numbered(&lib, show, Some(1), number, content);
        matched(&lib, episode, &ItemKey::episode(50, 1, number), false);
        save(&lib, episode, &metadata, old);
        episodes.push(episode);
    }
    // An episode needs its still and no poster.
    assert_eq!(
        old_at(&lib, now),
        [queued_films[0], queued_films[1], episodes[0]]
    );
}

#[test]
fn a_recent_or_coming_release_is_queued_after_a_week() {
    let lib = Library::new();
    let now = day(1000);
    let today = {
        let library = lib.databases.library.lock();
        let sql = "SELECT date(?1, 'unixepoch')";
        let seconds = now.duration_since(UNIX_EPOCH).unwrap().as_secs();
        library
            .query_one(sql, [seconds.cast_signed()], |row| row.get::<_, String>(0))
            .unwrap()
    };
    assert_eq!(today, "2027-07-01");
    let released = ["2027-06-01", "2027-06-02", "2027-05-31", "2028-01-01"];
    let mut films = Vec::new();
    for (id, date) in (1..).zip(released) {
        let film = matched_film(&lib, &id.to_string(), id);
        let metadata = ItemMetadata {
            released: Some(date.to_owned()),
            ..complete()
        };
        save(
            &lib,
            film,
            &metadata,
            now - REFRESH_INCOMPLETE_AFTER - SECOND,
        );
        films.push(film);
    }
    let fresh = matched_film(&lib, "fresh", 9);
    let metadata = ItemMetadata {
        released: Some("2028-01-01".to_owned()),
        ..complete()
    };
    save(&lib, fresh, &metadata, now - DAY);
    assert_eq!(old_at(&lib, now), [films[1], films[3]]);
}

#[test]
fn details_from_the_future_are_queued() {
    let lib = Library::new();
    let now = day(1000);
    let ahead = [CLOCK_TOLERANCE + SECOND, CLOCK_TOLERANCE, SECOND];
    let mut films = Vec::new();
    for (id, ahead) in (1..).zip(ahead) {
        let film = matched_film(&lib, &id.to_string(), id);
        save(&lib, film, &complete(), now + ahead);
        films.push(film);
    }
    assert_eq!(old_at(&lib, now), [films[0]]);
}

#[test]
fn a_kept_title_is_never_queued_by_its_age() {
    let lib = Library::new();
    let now = day(1000);
    let (video, film) = lib.add_film("a", stat(1, day(1)));
    fingerprinted(&lib, video, 1);
    lib.write(day(1), |batch| batch.keep_name(film));
    save(
        &lib,
        film,
        &ItemMetadata::default(),
        now - KEEP_DETAILS_FOR - DAY,
    );
    assert_eq!(old_at(&lib, now), []);
}

#[test]
fn a_waiting_refresh_keeps_its_backoff() {
    let lib = Library::new();
    let now = day(1000);
    let film = matched_film(&lib, "a", 7);
    save(&lib, film, &complete(), now - KEEP_DETAILS_FOR);
    let library = lib.databases.library.lock();
    let sql = "UPDATE jobs SET attempts = 4, not_before = 5000, priority = 100";
    library.execute(sql, []).unwrap();
    drop(library);
    lib.databases.queue_old_details(now).unwrap();
    assert_eq!(detail_jobs(&lib), [(film.0, 100, 4, 5000)]);
}

#[test]
fn every_matched_and_kept_title_is_queued() {
    let lib = Library::new();
    let film = |name| lib.add_film(name, stat(10, day(1))).1;
    let [unmatched, found, review, chosen, kept] = [
        "unmatched.mkv",
        "found.mkv",
        "review.mkv",
        "chosen.mkv",
        "kept.mkv",
    ]
    .map(film);
    matched(&lib, found, &ItemKey::movie(7), false);
    matched(&lib, chosen, &ItemKey::movie(3), true);
    lib.write(day(1), |batch| {
        batch.needs_review(review)?;
        batch.keep_name(kept)
    });
    // A title whose file is missing is one still.
    gone(&lib, file_at(&lib, "found.mkv"));
    forget_jobs(&lib);
    assert_eq!(lib.databases.queue_all_details(), Ok(3));
    let queued = detail_jobs(&lib);
    let details = i64::from(job_priority::DETAILS);
    assert_eq!(
        queued,
        [found, chosen, kept].map(|item| (item.0, details, 0, 0))
    );
    assert!(!queued.iter().any(|job| job.0 == unmatched.0));
    // A title that waits already is counted too.
    assert_eq!(lib.databases.queue_all_details(), Ok(3));
}

#[test]
fn a_refresh_resets_waits_and_misses_and_keeps_the_details() {
    let lib = Library::new();
    let (_, item) = lib.add_film("a.mkv", stat(10, day(1)));
    matched(&lib, item, &ItemKey::movie(7), false);
    lib.write(day(2), |batch| {
        batch.save_details(item, &ItemMetadata::default(), Saved::Provider(day(2)))?;
        batch.enqueue_job(JobTarget::Enrich(item), job_priority::VISIBLE)
    });
    let next = |now| {
        lib.databases
            .next_job(now, &[JobKind::Enrich], None)
            .unwrap()
    };
    let job = next(day(2)).unwrap();
    lib.write(day(2), |batch| {
        batch.count_miss(job.id)?;
        batch.count_miss(job.id)?;
        batch.fail_job(job.id, 0, day(2) + LONGEST_WAIT)
    });
    assert_eq!(next(day(2)), None);

    assert_eq!(lib.databases.queue_all_details(), Ok(1));
    let waiting = next(day(2)).unwrap();
    assert_eq!(
        (waiting.attempts, waiting.misses, waiting.not_before),
        (0, 0, UNIX_EPOCH)
    );
    assert_eq!(waiting.priority, job_priority::VISIBLE);
    let details = lib.databases.details_item(item).unwrap().unwrap();
    assert_eq!(details.saved, Saved::Provider(day(2)));
}

/// Every job, as `(kind, target, priority, attempts, not_before, misses)`, by kind and target.
fn every_job(lib: &Library) -> Vec<(String, i64, i64, i64, i64, i64)> {
    let library = lib.databases.library.lock();
    let sql = "SELECT kind, target, priority, attempts, not_before, misses FROM jobs
        ORDER BY kind, target";
    all(&library, sql, [], |row| {
        <(String, i64, i64, i64, i64, i64)>::try_from(row)
    })
    .unwrap()
}

#[test]
fn raise_enrich_raises_only_the_waiting_details_of_the_named_items() {
    let lib = Library::new();
    let film = |name| lib.add_film(name, stat(10, day(1))).1;
    let [low, normal, higher, other, idle] = [
        "low.mkv",
        "normal.mkv",
        "higher.mkv",
        "other.mkv",
        "idle.mkv",
    ]
    .map(film);
    forget_jobs(&lib);
    // A job that waits after a failure keeps its wait when it is raised.
    lib.write(day(1), |batch| {
        batch.enqueue_job(JobTarget::Enrich(normal), job_priority::NORMAL)
    });
    let job = lib
        .databases
        .next_job(day(1), &[JobKind::Enrich], None)
        .unwrap()
        .unwrap();
    lib.write(day(1), |batch| {
        batch.count_miss(job.id)?;
        batch.fail_job(job.id, 0, day(2))?;
        batch.enqueue_job(JobTarget::Enrich(other), job_priority::DETAILS)?;
        batch.enqueue_job(JobTarget::Enrich(higher), 200)?;
        batch.enqueue_job(JobTarget::Enrich(low), job_priority::DETAILS)?;
        batch.enqueue_job(JobTarget::Match(low), job_priority::NORMAL)?;
        batch.enqueue_job(JobTarget::Probe(FileId(normal.0)), job_priority::NORMAL)
    });
    let mut expected = every_job(&lib);
    for row in &mut expected {
        if row.0 == "enrich" && [low.0, normal.0].contains(&row.1) {
            row.2 = i64::from(job_priority::VISIBLE);
        }
    }

    let waiting = (
        "enrich".to_owned(),
        normal.0,
        i64::from(job_priority::NORMAL),
    );
    let backoff = every_job(&lib)
        .into_iter()
        .find(|row| (row.0.clone(), row.1, row.2) == waiting)
        .map(|row| (row.3, row.4, row.5));
    assert_eq!(backoff, Some((1, millis(day(2)), 1)));

    let named = [normal, ItemId(999), idle, higher, low];
    assert_eq!(lib.databases.raise_enrich(&named), Ok(()));

    assert_eq!(every_job(&lib), expected);
}

#[test]
fn raise_enrich_takes_no_item_and_more_items_than_a_statement_has_parameters() {
    let lib = Library::new();
    let (_, item) = lib.add_film("a.mkv", stat(10, day(1)));
    forget_jobs(&lib);
    lib.write(day(1), |batch| {
        batch.enqueue_job(JobTarget::Enrich(item), job_priority::DETAILS)
    });

    assert_eq!(lib.databases.raise_enrich(&[]), Ok(()));
    let details = i64::from(job_priority::DETAILS);
    assert_eq!(detail_jobs(&lib), [(item.0, details, 0, 0)]);

    let many: Vec<_> = (1..=40_000).rev().map(ItemId).collect();
    assert_eq!(lib.databases.raise_enrich(&many), Ok(()));
    let visible = i64::from(job_priority::VISIBLE);
    assert_eq!(detail_jobs(&lib), [(item.0, visible, 0, 0)]);
}

#[test]
fn a_repeated_raise_writes_nothing() {
    let lib = Library::new();
    let (_, item) = lib.add_film("a.mkv", stat(10, day(1)));
    forget_jobs(&lib);
    lib.write(day(1), |batch| {
        batch.enqueue_job(JobTarget::Enrich(item), job_priority::DETAILS)
    });
    let path = lib.folder.path().join("library.db");
    let reader = rusqlite::Connection::open(path).unwrap();
    // Changes when another connection commits a write.
    let version = || {
        reader
            .query_row("PRAGMA data_version", [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    let before = version();
    assert_eq!(lib.databases.raise_enrich(&[item]), Ok(()));
    let raised = version();
    assert_ne!(raised, before);

    assert_eq!(lib.databases.raise_enrich(&[item]), Ok(()));

    assert_eq!(version(), raised);
}

#[test]
fn raise_enrich_reports_a_queue_that_cannot_be_written() {
    let lib = Library::new();
    let left = Arc::new(AtomicUsize::new(0));
    fail_first(&lib.databases, &left);
    left.store(1, Ordering::SeqCst);
    assert!(matches!(
        lib.databases.raise_enrich(&[ItemId(1)]),
        Err(DbError::Sqlite { .. })
    ));
}

fn shared(lib: &Library, item: ItemId, folder: Option<&str>) -> bool {
    let folder = folder.map(|folder| lib.path(folder));
    lib.databases
        .folder_is_shared(item, lib.source, folder.as_ref(), false)
        .unwrap()
}

/// Whether an episode of another show lies in the folder.
fn shared_by_shows(lib: &Library, item: ItemId, folder: &str) -> bool {
    let folder = lib.path(folder);
    lib.databases
        .folder_is_shared(item, lib.source, Some(&folder), true)
        .unwrap()
}

#[test]
fn only_episodes_of_another_show_count_as_a_show() {
    let lib = Library::new();
    let show = add_show(&lib, "bloom");
    add_numbered(&lib, show, Some(1), 1, 1);
    named_film(&lib, "x/Tide.mkv", "Tide", None);
    assert!(shared(&lib, show, Some("x")));
    assert!(!shared_by_shows(&lib, show, "x"));
    let other = add_show(&lib, "reed");
    lib.write(day(1), |batch| {
        let file = batch.save_file(&lib.path("x/r.mkv"), stat(2, day(1)))?;
        let episode = add_episode_item(batch, other, 1)?;
        batch.add_part(episode, file, 1)
    });
    assert!(shared_by_shows(&lib, show, "x"));
    assert!(!shared_by_shows(&lib, other, "x"));
}

/// A film from a file with this path, whose name says this title and year.
fn named_film(lib: &Library, path: &str, title: &str, year: Option<u16>) -> (FileId, ItemId) {
    lib.write(day(1), |batch| {
        let file = batch.save_file(&lib.path(path), stat(1, day(1)))?;
        let item = batch.add_item(ItemKind::Film, title, year)?;
        batch.add_part(item, file, 1)?;
        Ok((file, item))
    })
}

#[test]
fn two_versions_of_one_film_do_not_share_a_folder() {
    let lib = Library::new();
    let (_, film) = named_film(&lib, "Glass/a.mkv", "Glass", Some(1994));
    let (_, version) = named_film(&lib, "Glass/b.mkv", "Glass", Some(1994));
    let (_, unknown) = named_film(&lib, "Tide/a.mkv", "Tide", None);
    named_film(&lib, "Tide/b.mkv", "Tide", None);
    assert!(!shared(&lib, film, Some("Glass")));
    assert!(!shared(&lib, version, Some("Glass")));
    assert!(!shared(&lib, unknown, Some("Tide")));
    // Another year or another title is another film, and so is another kind of video.
    named_film(&lib, "Glass/c.mkv", "Glass", Some(2004));
    assert!(shared(&lib, film, Some("Glass")));
    named_film(&lib, "Tide/c.mkv", "Ebb", None);
    assert!(shared(&lib, unknown, Some("Tide")));
    let (_, third) = named_film(&lib, "Reed/a.mkv", "Reed", Some(2001));
    lib.write(day(1), |batch| {
        let video = batch.save_file(&lib.path("Reed/clip.mkv"), stat(1, day(1)))?;
        let item = batch.add_item(ItemKind::Other, "Reed", Some(2001))?;
        batch.add_part(item, video, 1)
    });
    assert!(shared(&lib, third, Some("Reed")));
}

#[test]
fn a_folder_with_another_title_below_it_is_shared() {
    let lib = Library::new();
    let show = add_show(&lib, "bloom");
    let add = |path: &str, number| {
        lib.write(day(1), |batch| {
            let file = batch.save_file(&lib.path(path), stat(1, day(1)))?;
            let episode = add_episode_item(batch, show, number)?;
            batch.add_part(episode, file, 1)?;
            Ok(episode)
        })
    };
    add("Bloom/Season 1/1.mkv", 1);
    add("Bloom/2.mkv", 2);
    // The episodes of a show belong to it.
    assert!(!shared(&lib, show, Some("Bloom")));
    let (_, film) = named_film(&lib, "Bloom/Extra Film/film.mkv", "Film", Some(2001));
    assert!(shared(&lib, show, Some("Bloom")));
    assert!(!shared(&lib, film, Some("Bloom/Extra Film")));
    // An episode in the folder of a film is another title.
    assert!(shared(&lib, film, Some("Bloom")));
}

#[test]
fn details_of_files_that_cannot_be_read_are_an_error() {
    let lib = Library::new();
    let (_, film) = lib.add_film("a.mkv", stat(1, day(1)));
    // The files are read after the item.
    let left = Arc::new(AtomicUsize::new(0));
    fail_first(&lib.databases, &left);
    left.store(2, Ordering::SeqCst);
    assert!(lib.databases.details_item(film).is_err());
    left.store(0, Ordering::SeqCst);
    let sql = "UPDATE files SET path = '../a.mkv'";
    lib.databases.library.lock().execute(sql, []).unwrap();
    assert!(matches!(
        lib.databases.details_item(film),
        Err(DbError::UnknownValue(DbFile::Library))
    ));
}

#[test]
fn the_root_of_a_source_is_shared_by_two_titles() {
    let lib = Library::new();
    let (_, film) = named_film(&lib, "a.mkv", "A", None);
    assert!(!shared(&lib, film, None));
    let other = lib.databases.user().add_source("More", "/more").unwrap();
    lib.write(day(1), |batch| {
        let path = VPath::new(other, "b.mkv").unwrap();
        let video = batch.save_file(&path, stat(1, day(1)))?;
        let item = batch.add_item(ItemKind::Film, "B", None)?;
        batch.add_part(item, video, 1)
    });
    // Another source is no part of this one.
    assert!(!shared(&lib, film, None));
    // A name after every letter still lies below the root.
    named_film(&lib, "\u{10fffd}/c.mkv", "C", None);
    assert!(shared(&lib, film, None));
}

#[test]
fn a_folder_with_a_similar_name_does_not_count() {
    let lib = Library::new();
    let (_, film) = named_film(&lib, "Glass/a.mkv", "A", None);
    for path in ["Glasses/b.mkv", "Glass0/c.mkv", "Glass.mkv", "Glas/d.mkv"] {
        named_film(&lib, path, path, None);
    }
    assert!(!shared(&lib, film, Some("Glass")));
    named_film(&lib, "Glass/~/e.mkv", "E", None);
    assert!(shared(&lib, film, Some("Glass")));
}

#[test]
fn files_that_are_gone_do_not_share() {
    let lib = Library::new();
    let (_, film) = named_film(&lib, "a.mkv", "A", None);
    let (video, _) = named_film(&lib, "b.mkv", "B", None);
    assert!(shared(&lib, film, None));
    gone(&lib, video);
    assert!(!shared(&lib, film, None));
}

#[test]
fn a_time_written_by_a_fast_clock_does_not_block() {
    let lib = Library::new();
    let (_, item) = lib.add_film("a.mkv", stat(10, day(1)));
    let job = lib
        .databases
        .next_job(day(1), &[JobKind::Match], None)
        .unwrap()
        .unwrap_or_else(|| {
            lib.write(day(1), |batch| {
                batch.enqueue_job(JobTarget::Match(item), job_priority::NORMAL)
            });
            lib.databases
                .next_job(day(1), &[JobKind::Match], None)
                .unwrap()
                .unwrap()
        });
    let at_limit = day(1) + LONGEST_WAIT;
    lib.write(day(1), |batch| batch.fail_job(job.id, 0, at_limit));
    assert_eq!(
        lib.databases.next_job(day(1), &[JobKind::Match], None),
        Ok(None)
    );
    let past_limit = at_limit + Duration::from_millis(1);
    lib.write(day(1), |batch| batch.fail_job(job.id, 1, past_limit));
    let picked = lib
        .databases
        .next_job(day(1), &[JobKind::Match], None)
        .unwrap()
        .unwrap();
    assert_eq!(picked.id, job.id);
    assert_eq!(picked.not_before, past_limit);
}

fn add_source_jobs(lib: &Library, source: SourceId, show_name: &str) -> [JobTarget; 7] {
    let s1 = stat(10, day(1));
    let mut targets = [JobTarget::Match(ItemId(0)); 7];
    lib.write(day(1), |batch| {
        let film_path = VPath::new(source, "film.mkv").unwrap();
        let film_file = batch.save_file(&film_path, s1)?;
        let movie = batch.add_item(ItemKind::Film, "Film", None)?;
        batch.add_part(movie, film_file, 1)?;
        let ep_path = VPath::new(source, "show/ep1.mkv").unwrap();
        let ep_file = batch.save_file(&ep_path, s1)?;
        let show = batch.add_show(
            &ItemKey::unmatched_show(show_name, Some(2021)).unwrap(),
            "Beacon",
            Some(2021),
        )?;
        let ep = batch.add_item(
            ItemKind::Episode {
                show,
                season: Some(1),
                episode: 1,
            },
            "Beacon",
            Some(2021),
        )?;
        batch.add_part(ep, ep_file, 1)?;
        targets = [
            JobTarget::Fingerprint(film_file),
            JobTarget::Probe(film_file),
            JobTarget::Match(movie),
            JobTarget::Match(show),
            JobTarget::Enrich(movie),
            JobTarget::Enrich(show),
            JobTarget::Enrich(ep),
        ];
        for target in targets {
            batch.enqueue_job(target, job_priority::NORMAL)?;
        }
        Ok(())
    });
    targets
}

#[test]
fn retry_source_wakes_every_kind() {
    let lib = Library::new();
    let user = lib.databases.user();
    let source_a = user.add_source("A", "/a").unwrap();
    let source_b = user.add_source("B", "/b").unwrap();
    let later = day(1) + LONGEST_WAIT;
    let targets_a = add_source_jobs(&lib, source_a, "beacon-a");
    let targets_b = add_source_jobs(&lib, source_b, "beacon-b");
    let [_, _, _, _, enrich_movie_a, enrich_show_a, enrich_ep_a] = targets_a;
    let all_kinds = [
        JobKind::Fingerprint,
        JobKind::Probe,
        JobKind::Match,
        JobKind::Enrich,
    ];
    let (mut only_attempts, mut only_wait) = (None, None);
    while let Some(job) = lib.databases.next_job(day(1), &all_kinds, None).unwrap() {
        lib.write(day(1), |batch| {
            if job.target == enrich_ep_a {
                batch.count_miss(job.id)?;
                batch.count_miss(job.id)?;
            }
            if job.target == enrich_movie_a {
                only_attempts = Some(job.id);
            }
            if job.target == enrich_show_a {
                only_wait = Some(job.id);
            }
            batch.fail_job(job.id, job.attempts, later)
        });
    }
    // `enrich_movie_a` has only `attempts > 0`; `enrich_show_a` has only `not_before > 0`.
    {
        let conn = lib.databases.library.lock();
        conn.execute(
            "UPDATE jobs SET not_before = 0 WHERE id = ?1",
            [only_attempts.unwrap().0],
        )
        .unwrap();
        conn.execute(
            "UPDATE jobs SET attempts = 0 WHERE id = ?1",
            [only_wait.unwrap().0],
        )
        .unwrap();
    }
    assert_eq!(
        lib.databases
            .next_job(day(1), &all_kinds, None)
            .unwrap()
            .map(|j| j.target),
        Some(enrich_movie_a)
    );

    lib.databases.retry_source(source_a).unwrap();
    let mut woke = Vec::new();
    let mut ep_a_misses = None;
    while let Some(job) = lib.databases.next_job(day(1), &all_kinds, None).unwrap() {
        assert_eq!(job.attempts, 0);
        assert_eq!(job.not_before, UNIX_EPOCH);
        if job.target == enrich_ep_a {
            ep_a_misses = Some(job.misses);
        }
        woke.push(job.target);
        lib.write(day(1), |batch| batch.complete_job(job.id));
    }
    for expected in targets_a {
        assert!(woke.contains(&expected), "missing {expected:?} in {woke:?}");
    }
    assert_eq!(ep_a_misses, Some(2));
    for untouched in targets_b {
        assert!(!woke.contains(&untouched), "unexpected {untouched:?}");
    }
    let mut still_waiting = Vec::new();
    while let Some(job) = lib.databases.next_job(later, &all_kinds, None).unwrap() {
        assert_eq!(job.attempts, 1);
        still_waiting.push(job.target);
        lib.write(later, |batch| batch.complete_job(job.id));
    }
    for expected in targets_b {
        assert!(still_waiting.contains(&expected), "missing {expected:?}");
    }
}

#[test]
fn playing_item_is_reported_through_job_traits() {
    let lib = Library::new();
    let item = lib.write(day(1), |batch| batch.add_item(ItemKind::Film, "Film", None));
    assert_eq!(lib.databases.set_playing(Some(item)), Ok(None));
    assert_eq!(JobStore::playing_item(&lib.databases), Some(item));
    JobStore::write_jobs(&lib.databases, day(1), &mut |batch| {
        assert_eq!(batch.playing_item(), Some(item));
        Ok(())
    })
    .unwrap();
    assert_eq!(lib.databases.set_playing(None), Ok(None));
    assert_eq!(JobStore::playing_item(&lib.databases), None);
}
