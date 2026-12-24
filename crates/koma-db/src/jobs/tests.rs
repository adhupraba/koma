use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use koma_core::{
    FileId, FileProbe, FileStat, HdrKind, ItemId, ItemKey, ItemKind, JobKind, JobStore, JobTarget,
    LibraryFile, MatchItem, MatchItemKind, MatchState, MediaTime, ProbeInfo, SourceId, StoreError,
    VPath, job_priority,
};
use rusqlite::hooks::{AuthAction, Authorization};
use tempfile::TempDir;

use super::*;
use crate::error::DbFile;

struct Library {
    // Drop databases before temp dir (Windows cannot delete open files).
    databases: Databases,
    _folder: TempDir,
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
            _folder: folder,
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

    fn jobs_count(&self) -> i64 {
        let lib = sqlite::lock(&self.databases.library);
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
    sqlite::lock(&databases.library)
        .authorizer(Some(hook))
        .unwrap();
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

    // Wrong size or modified time does not update.
    assert!(!lib.write(day(1), |batch| batch.set_probe(
        file_id,
        s2,
        &probe(HdrKind::Sdr)
    )));
    assert!(!lib.write(day(1), |batch| batch.set_probe_error(file_id, s2, "bad")));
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

    // Non-positive duration/width/height and empty codec normalize to None.
    let raw = ProbeInfo {
        duration: Some(MediaTime::ZERO),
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

    // Unchanged save_file preserves probe data; changed save_file clears it.
    lib.write(day(3), |batch| batch.save_file(&lib.path("hdr.mkv"), s1));
    assert_eq!(
        lib.databases.file_probe(file_id),
        Ok(Some(FileProbe::Ok(info)))
    );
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
fn move_file_preserves_or_copies_probe_and_transfers_probe_job() {
    let lib = Library::new();
    let s1 = stat(10, day(1));
    let s2 = stat(10, day(2));

    // Case 1: `gone` is already probed; `new` has a probe result and probe job.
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

    // Case 2: `gone` is unprobed; `new` has probe data and a pending probe job.
    let (gone2, _) = lib.add_film("old2.mkv", s1);
    lib.write(day(1), |batch| {
        batch.set_fingerprint(gone2, s1, &[2; 32])?;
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
    let transferred = lib
        .databases
        .next_job(day(2), &[JobKind::Probe], None)
        .unwrap()
        .unwrap();
    assert_eq!(transferred.target, JobTarget::Probe(gone2));
    assert_eq!(transferred.priority, job_priority::VISIBLE);
    lib.write(day(2), |batch| batch.complete_job(transferred.id));

    // Case 3: `gone` already has a probe_error -> keep gone's error, do not overwrite with new's Ok.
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
}

#[test]
fn match_item_and_show_episodes_to_match_cover_all_kinds_and_states() {
    let lib = Library::new();
    let (film_file, film_id) = lib.add_film("film.mkv", stat(10, day(1)));
    let (show_id, ep_s1e2, ep_s1e1, ep_s1e3, ep_abs, ep_chosen, other_id) =
        lib.write(day(1), |batch| {
            let show = batch.add_show(
                &ItemKey::unmatched_show("signal", Some(2020)).unwrap(),
                "Signal",
                Some(2020),
            )?;
            let mk_ep =
                |name: &str, season: Option<u16>, episode: u16| -> Result<ItemId, DbError> {
                    let f = batch.save_file(&lib.path(name), stat(5, day(1)))?;
                    let id = batch.add_item(
                        ItemKind::Episode {
                            show,
                            season,
                            episode,
                        },
                        name,
                        None,
                    )?;
                    batch.add_part(id, f, 1)?;
                    Ok(id)
                };
            let ep_s1e2 = mk_ep("s1e2.mkv", Some(1), 2)?;
            let ep_s1e1 = mk_ep("s1e1.mkv", Some(1), 1)?;
            let ep_s1e3 = mk_ep("s1e3.mkv", Some(1), 3)?;
            let ep_abs = mk_ep("abs5.mkv", None, 5)?;
            let ep_chosen = mk_ep("s1e4.mkv", Some(1), 4)?;
            let other_file = batch.save_file(&lib.path("clip.mkv"), stat(3, day(1)))?;
            let other = batch.add_item(ItemKind::Other, "clip.mkv", None)?;
            batch.add_part(other, other_file, 1)?;
            batch.set_fingerprint(film_file, stat(10, day(1)), &[9; 32])?;
            batch.needs_review(ep_s1e2)?;
            batch.set_match(ep_s1e3, &ItemKey::episode(50, 1, 3), false)?;
            batch.set_match(ep_chosen, &ItemKey::episode(50, 1, 4), true)?;
            Ok((show, ep_s1e2, ep_s1e1, ep_s1e3, ep_abs, ep_chosen, other))
        });

    assert_eq!(lib.databases.match_item(ItemId(999)), Ok(None));

    let film = lib.databases.match_item(film_id).unwrap().unwrap();
    assert_eq!(
        film,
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
        lib.databases.match_item(ep_s1e2).unwrap().unwrap().state,
        MatchState::Review
    );
    assert_eq!(
        lib.databases.match_item(ep_s1e3).unwrap().unwrap().state,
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

    // Excludes season-less, found and chosen episodes; ordered by season, episode, id.
    assert_eq!(
        lib.databases.show_episodes_to_match(show_id),
        Ok(vec![(ep_s1e1, 1, 1), (ep_s1e2, 1, 2)])
    );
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

    // Failing increments attempts and delays until not_before.
    let retry_at = day(1) + Duration::from_mins(1);
    lib.write(day(1), |batch| batch.fail_job(top.id, retry_at));
    assert_eq!(
        lib.databases
            .next_job(day(1) + Duration::from_secs(59), &[JobKind::Match], None)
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
}

#[test]
fn job_queue_triggers_reset_on_change_and_clean_up_on_delete() {
    let lib = Library::new();
    let s1 = stat(10, day(1));
    let s2 = stat(11, day(2));
    let retry_at = day(1) + Duration::from_mins(1);
    let (file_a, _item_a) = lib.add_film("a.mkv", s1);
    let (file_b, item_b) = lib.add_film("b.mkv", s1);

    lib.write(day(1), |batch| {
        batch.enqueue_job(JobTarget::Fingerprint(file_a), job_priority::FINGERPRINT)?;
        batch.enqueue_job(JobTarget::Probe(file_a), job_priority::NORMAL)?;
        batch.enqueue_job(JobTarget::Probe(file_b), job_priority::NORMAL)?;
        batch.enqueue_job(JobTarget::Match(item_b), job_priority::NORMAL)
    });

    // Changing a file's size or modified time resets attempts and not_before on fingerprint/probe jobs.
    let fp = lib
        .databases
        .next_job(day(1), &[JobKind::Fingerprint], None)
        .unwrap()
        .unwrap();
    lib.write(day(1), |batch| batch.fail_job(fp.id, retry_at));
    assert_eq!(
        lib.databases
            .next_job(day(1), &[JobKind::Fingerprint], None),
        Ok(None)
    );
    lib.write(day(2), |batch| batch.save_file(&lib.path("a.mkv"), s2));
    let reset = lib
        .databases
        .next_job(day(1), &[JobKind::Fingerprint], None)
        .unwrap()
        .unwrap();
    assert_eq!(reset.target, JobTarget::Fingerprint(file_a));
    assert_eq!(reset.attempts, 0);
    assert_eq!(reset.not_before, UNIX_EPOCH);

    // Deleting a file removes its fingerprint/probe jobs; deleting an item removes its match job.
    lib.write(day(2), |batch| {
        batch.set_fingerprint(file_a, s2, &[1; 32])?;
        batch.set_fingerprint(file_b, s1, &[2; 32])?;
        batch.file_gone(file_b)
    });
    lib.write(day(40), |batch| batch.listed(lib.source, day(40)));
    lib.databases.clean_up(day(40)).unwrap();
    assert_eq!(
        lib.databases
            .next_job(day(40), &[JobKind::Probe], None)
            .unwrap()
            .unwrap()
            .target,
        JobTarget::Probe(file_a)
    );
    assert_eq!(
        lib.databases.next_job(day(40), &[JobKind::Match], None),
        Ok(None)
    );

    // Completing removes the job.
    lib.write(day(40), |batch| batch.complete_job(reset.id));
    assert_eq!(
        lib.databases
            .next_job(day(40), &[JobKind::Fingerprint], None),
        Ok(None)
    );
}

type StoreCheck = fn(&dyn JobStore, FileId, ItemId) -> Result<(), StoreError>;

#[test]
fn databases_work_through_the_job_store_trait() {
    let lib = Library::new();
    let s1 = stat(10, day(1));
    let (file_id, item_id) = lib.add_film("trait.mkv", s1);
    let store: &dyn JobStore = &lib.databases;

    store
        .write_jobs(day(1), &mut |batch| {
            batch.set_fingerprint(file_id, s1, &[5; 32])?;
            batch.set_probe(file_id, s1, &probe(HdrKind::Hdr10))?;
            batch.enqueue_job(JobTarget::Match(item_id), job_priority::NORMAL)?;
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
    store
        .write_jobs(day(1), &mut |batch| {
            batch.set_probe_error(file_id, s1, "err")?;
            assert_eq!(
                batch.set_match(item_id, &ItemKey::movie(99), false)?,
                Some(item_id)
            );
            batch.fail_job(job.id, day(2))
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
    store
        .write_jobs(day(2), &mut |batch| batch.complete_job(retried.id))
        .unwrap();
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
    assert_eq!(lib.jobs_count(), 0);

    // Read and begin-batch errors map to StoreError.
    let left = Arc::new(AtomicUsize::new(0));
    fail_first(&lib.databases, &left);
    let checks: [StoreCheck; 6] = [
        |s, f, _| s.file(f).map(drop),
        |s, f, _| s.file_probe(f).map(drop),
        |s, _, i| s.match_item(i).map(drop),
        |s, _, i| s.show_episodes_to_match(i).map(drop),
        |s, _, _| s.next_job(day(3), &[JobKind::Match], None).map(drop),
        |s, _, _| s.write_jobs(day(3), &mut |_| Ok(())),
    ];
    for check in checks {
        left.store(1, Ordering::SeqCst);
        assert!(matches!(
            check(store, file_id, item_id),
            Err(StoreError::Failed(_))
        ));
    }
    left.store(0, Ordering::SeqCst);

    assert_eq!(
        to_store_error(DbError::Damaged(DbFile::Library)),
        StoreError::Damaged
    );
}
