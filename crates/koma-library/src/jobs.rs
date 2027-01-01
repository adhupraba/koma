//! Background library job runner and workers for fingerprinting, probing and matching (ADR-0019, ADR-0027,
//! ADR-0028, ADR-0031, ADR-0062).

#[cfg(test)]
pub(crate) mod tests;

use std::collections::HashSet;
use std::time::{Duration, SystemTime};

use koma_core::{
    DetailsSource, FileId, FileStat, Interrupt, ItemId, ItemKey, Job, JobId, JobKind, JobStore,
    JobTarget, JobWrite, LONGEST_WAIT, LibraryFile, MatchItemKind, MatchState, MediaProbe,
    MediaSource, NfoHint, PictureStore, ProbeError, SearchError, SearchKind, SourceError, SourceId,
    StoreError, TitleSearch, job_priority,
};

use crate::beside::{self, LookError};
use crate::enrich::{self, Enrichment};
use crate::fingerprint;
use crate::name::{Episodes, ParsedName};
use crate::score::{self, Candidate, Decision, Kind};

/// Initial retry delay after a job's first failure.
pub const INITIAL_BACKOFF: Duration = Duration::from_secs(5);

/// How long an enrichment waits at least when the provider gave no answer.
pub const PROVIDER_BACKOFF: Duration = Duration::from_mins(5);

/// Computes the exponential backoff delay after `prior_attempts` failed attempts, capped at [`LONGEST_WAIT`].
#[must_use]
pub fn backoff_delay(prior_attempts: u32) -> Duration {
    1u64.checked_shl(prior_attempts)
        .and_then(|mult| INITIAL_BACKOFF.as_secs().checked_mul(mult))
        .map_or(LONGEST_WAIT, |secs| {
            Duration::from_secs(secs).min(LONGEST_WAIT)
        })
}

/// How the jobs get to a source; `None` for one that is not there.
pub(crate) type SourceLookup<'f, 'a> = &'f dyn Fn(SourceId) -> Option<&'a dyn MediaSource>;

/// Trait adapters supplied to the job runner.
pub struct JobServices<'a> {
    /// Looks up the [`MediaSource`] for a [`SourceId`], returning `None` when the source is unavailable.
    pub source: &'a dyn Fn(SourceId) -> Option<&'a dyn MediaSource>,
    /// Optional media probe adapter; when `None`, probe jobs remain queued.
    pub probe: Option<&'a dyn MediaProbe>,
    /// Optional title search adapter; when `None`, match jobs remain queued.
    pub search: Option<&'a dyn TitleSearch>,
    /// What the enrichment needs. Without it, enrichment jobs stay queued and matching ignores NFO files.
    pub enrich: Option<EnrichServices<'a>>,
}

/// The adapters of the enrichment.
#[derive(Clone, Copy)]
pub struct EnrichServices<'a> {
    /// Says what NFO files and providers know about an item.
    pub details: &'a dyn DetailsSource,
    /// Keeps the pictures.
    pub pictures: &'a dyn PictureStore,
}

/// Outcome of attempting one job via [`run_next_job`] or [`run_job`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepOutcome {
    /// No eligible job was ready to run (or the runner was interrupted before picking one).
    Idle,
    /// The job finished (or was no longer needed) and was removed from the queue.
    Completed(JobTarget),
    /// The job failed transiently and was rescheduled with exponential backoff.
    Deferred(JobTarget),
    /// The job stopped because `interrupt` was triggered; it remains ready in the queue.
    Interrupted(JobTarget),
}

/// Summary of a bounded [`run_ready_jobs`] pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RunReport {
    /// Number of jobs completed and removed from the queue.
    pub completed: usize,
    /// Number of jobs deferred with backoff.
    pub deferred: usize,
    /// Whether execution stopped because `interrupt` was triggered.
    pub interrupted: bool,
}

/// The job that is next with these services.
///
/// # Errors
/// Returns any [`StoreError`] produced while reading the job store.
pub fn pick_job(
    store: &dyn JobStore,
    services: &JobServices<'_>,
    now: SystemTime,
) -> Result<Option<Job>, StoreError> {
    let playing = store.playing_item();
    let mut kinds = Vec::with_capacity(4);
    if playing.is_none() {
        kinds.push(JobKind::Fingerprint);
        if services.probe.is_some() {
            kinds.push(JobKind::Probe);
        }
        // It decodes pictures and uses the network, and playback comes first.
        if services.enrich.is_some() {
            kinds.push(JobKind::Enrich);
        }
    }
    if services.search.is_some() {
        kinds.push(JobKind::Match);
    }
    if kinds.is_empty() {
        return Ok(None);
    }
    store.next_job(now, &kinds, playing)
}

/// Runs `job` with these services.
///
/// # Errors
/// Returns any [`StoreError`] produced while reading or updating the job store.
pub fn run_job(
    store: &dyn JobStore,
    services: &JobServices<'_>,
    job: Job,
    now: SystemTime,
    interrupt: &Interrupt,
) -> Result<StepOutcome, StoreError> {
    if interrupt.is_triggered() {
        return Ok(StepOutcome::Interrupted(job.target));
    }
    let playing = store.playing_item();
    match job.target {
        JobTarget::Fingerprint(file_id) => {
            if playing.is_some() {
                return Ok(StepOutcome::Idle);
            }
            run_fingerprint(store, services.source, job, file_id, now, interrupt)
        }
        JobTarget::Probe(file_id) => match services.probe {
            Some(probe) if playing.is_none() => {
                run_probe(store, services.source, probe, job, file_id, now, interrupt)
            }
            _ => Ok(StepOutcome::Idle),
        },
        JobTarget::Match(item_id) => match services.search {
            Some(search) if playing != Some(item_id) => run_match(
                store,
                &Matcher {
                    source: services.source,
                    search,
                    enrich: services.enrich,
                },
                job,
                item_id,
                now,
                interrupt,
            ),
            _ => Ok(StepOutcome::Idle),
        },
        JobTarget::Enrich(item_id) => match services.enrich {
            Some(enrich_services) if playing.is_none() => {
                let work = Enrichment {
                    store,
                    source: services.source,
                    services: enrich_services,
                    job,
                    now,
                    interrupt,
                };
                enrich::run(&work, item_id)
            }
            _ => Ok(StepOutcome::Idle),
        },
    }
}

/// Picks and runs at most one ready job according to `services`.
///
/// # Errors
/// Returns any [`StoreError`] produced while reading or updating the job store.
pub fn run_next_job(
    store: &dyn JobStore,
    services: &JobServices<'_>,
    now: SystemTime,
    interrupt: &Interrupt,
) -> Result<StepOutcome, StoreError> {
    if interrupt.is_triggered() {
        return Ok(StepOutcome::Idle);
    }
    let Some(job) = pick_job(store, services, now)? else {
        return Ok(StepOutcome::Idle);
    };
    run_job(store, services, job, now, interrupt)
}

/// Runs up to `max_jobs` ready jobs, stopping early when idle or interrupted.
///
/// # Errors
/// Returns any [`StoreError`] produced while reading or updating the job store.
pub fn run_ready_jobs(
    store: &dyn JobStore,
    services: &JobServices<'_>,
    now: SystemTime,
    max_jobs: usize,
    interrupt: &Interrupt,
) -> Result<RunReport, StoreError> {
    let mut report = RunReport::default();
    for _ in 0..max_jobs {
        if interrupt.is_triggered() {
            report.interrupted = true;
            break;
        }
        match run_next_job(store, services, now, interrupt)? {
            StepOutcome::Idle => break,
            StepOutcome::Completed(_) => report.completed += 1,
            StepOutcome::Deferred(_) => report.deferred += 1,
            StepOutcome::Interrupted(_) => {
                report.interrupted = true;
                break;
            }
        }
    }
    Ok(report)
}

/// Gives `file` its fingerprint now, outside the queue. True when it has one afterwards.
///
/// The id of the file and those of its items can be others then: a renamed or moved file takes the row it had before
/// ([`JobWrite::set_fingerprint`], ADR-0062). Read the file again by its path.
///
/// Nothing is written while something plays, or when the file changed since it was listed. A queued job for the file
/// stays and completes itself later, because the file then needs none.
///
/// # Errors
/// Returns any [`StoreError`] produced while updating the job store.
pub fn fingerprint_now(
    store: &dyn JobStore,
    media: &dyn MediaSource,
    file: &LibraryFile,
    now: SystemTime,
    interrupt: &Interrupt,
) -> Result<bool, StoreError> {
    if file.fingerprinted {
        return Ok(true);
    }
    if !needs_fingerprint(file) {
        return Ok(false);
    }
    write_fingerprint(store, media, file, None, now, interrupt)
        .map(|written| written == Written::Tried(true))
}

/// How reading and storing a fingerprint went.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Written {
    Interrupted,
    /// The file could not be read.
    Unreadable,
    /// Something plays, so nothing was written.
    Held,
    /// Whether it was stored: not when the file changed since it was listed.
    Tried(bool),
}

/// Reads the fingerprint of `file` and stores it, asks for the matches that it allows and completes `job`.
fn write_fingerprint(
    store: &dyn JobStore,
    media: &dyn MediaSource,
    file: &LibraryFile,
    job: Option<JobId>,
    now: SystemTime,
    interrupt: &Interrupt,
) -> Result<Written, StoreError> {
    let mut stream = match media.open(&file.path, interrupt.clone()) {
        Ok(stream) => stream,
        Err(SourceError::Interrupted) => return Ok(Written::Interrupted),
        Err(_) => return Ok(Written::Unreadable),
    };
    let hash = match fingerprint::compute(&mut *stream, file.stat.size) {
        Ok(Some(hash)) => hash,
        Err(SourceError::Interrupted) => return Ok(Written::Interrupted),
        Ok(None) | Err(_) => return Ok(Written::Unreadable),
    };
    let mut written = Written::Tried(false);
    store.write_jobs(now, &mut |batch| {
        if batch.playing_item().is_some() {
            written = Written::Held;
            return Ok(());
        }
        if batch.set_fingerprint(file.id, file.stat, &hash)? {
            written = Written::Tried(true);
            batch.enqueue_matches_for_file(&file.path)?;
            if let Some(job) = job {
                batch.complete_job(job)?;
            }
        }
        Ok(())
    })?;
    Ok(written)
}

fn run_fingerprint<'a>(
    store: &dyn JobStore,
    source_lookup: &dyn Fn(SourceId) -> Option<&'a dyn MediaSource>,
    job: Job,
    file_id: FileId,
    now: SystemTime,
    interrupt: &Interrupt,
) -> Result<StepOutcome, StoreError> {
    let Some(file) = store.file(file_id)? else {
        return complete_job(store, job, now);
    };
    if !needs_fingerprint(&file) {
        return complete_job(store, job, now);
    }
    let Some(media) = source_lookup(file.path.source()) else {
        return defer_job(store, job, now);
    };
    let applied = match write_fingerprint(store, media, &file, Some(job.id), now, interrupt)? {
        Written::Interrupted => return Ok(StepOutcome::Interrupted(job.target)),
        Written::Unreadable => return defer_job(store, job, now),
        Written::Held => return Ok(StepOutcome::Deferred(job.target)),
        Written::Tried(applied) => applied,
    };
    finish_file_write(store, job, file_id, file.stat, now, applied, |current| {
        Ok(needs_fingerprint(current))
    })
}

fn needs_fingerprint(file: &LibraryFile) -> bool {
    !file.gone && !file.fingerprinted && file.stat.size > 0
}

fn run_probe<'a>(
    store: &dyn JobStore,
    source_lookup: &dyn Fn(SourceId) -> Option<&'a dyn MediaSource>,
    probe: &dyn MediaProbe,
    job: Job,
    file_id: FileId,
    now: SystemTime,
    interrupt: &Interrupt,
) -> Result<StepOutcome, StoreError> {
    let Some(file) = store.file(file_id)? else {
        return complete_job(store, job, now);
    };
    if file.gone || store.file_probe(file_id)?.is_some() {
        return complete_job(store, job, now);
    }
    let Some(media) = source_lookup(file.path.source()) else {
        return defer_job(store, job, now);
    };
    let mut applied = false;
    match probe.probe(media, &file.path, interrupt) {
        Ok(info) => {
            store.write_jobs(now, &mut |batch| {
                applied = batch.set_probe(file.id, file.stat, &info)?;
                if applied {
                    batch.complete_job(job.id)?;
                }
                Ok(())
            })?;
        }
        Err(ProbeError::Source(SourceError::Interrupted)) => {
            return Ok(StepOutcome::Interrupted(job.target));
        }
        Err(ProbeError::Unreadable(reason)) => {
            store.write_jobs(now, &mut |batch| {
                applied = batch.set_probe_error(file.id, file.stat, &reason)?;
                if applied {
                    batch.complete_job(job.id)?;
                }
                Ok(())
            })?;
        }
        Err(_) => return defer_job(store, job, now),
    }
    finish_file_write(store, job, file_id, file.stat, now, applied, |current| {
        Ok(!current.gone && store.file_probe(file_id)?.is_none())
    })
}

/// What matching asks.
struct Matcher<'f, 'a> {
    source: SourceLookup<'f, 'a>,
    search: &'f dyn TitleSearch,
    enrich: Option<EnrichServices<'f>>,
}

fn run_match(
    store: &dyn JobStore,
    matcher: &Matcher<'_, '_>,
    job: Job,
    item_id: ItemId,
    now: SystemTime,
    interrupt: &Interrupt,
) -> Result<StepOutcome, StoreError> {
    let Some(item) = store.match_item(item_id)? else {
        return complete_job(store, job, now);
    };
    if matches!(item.state, MatchState::Found | MatchState::Chosen) {
        return complete_job(store, job, now);
    }
    let search_kind = match item.kind {
        MatchItemKind::Other => return complete_job(store, job, now),
        MatchItemKind::Episode {
            show,
            season,
            episode,
        } => return match_episode(store, job, item.id, show, season, episode, now),
        MatchItemKind::Film => SearchKind::Film,
        MatchItemKind::Show => SearchKind::Show,
    };
    let hint = matcher.enrich.map_or_else(
        || Ok(NfoHint::default()),
        |enrich| {
            let source = matcher.source;
            nfo_hint(
                store,
                source,
                enrich.details,
                item.id,
                search_kind,
                interrupt,
            )
        },
    );
    let hint = match hint {
        Ok(hint) => hint,
        Err(LookError::Away | LookError::ProviderAway) => return defer_job(store, job, now),
        Err(LookError::Interrupted) => return Ok(StepOutcome::Interrupted(job.target)),
        Err(LookError::Store(error)) => return Err(error),
    };
    let is_show = search_kind == SearchKind::Show;
    if let Some(key) = &hint.key {
        return accept(store, job, item.id, is_show, key, now);
    }
    // The title in the NFO file first, then the one in the name of the file. A file without a year means the item's.
    let own = (item.title, item.year);
    let from_nfo = hint.title.map(|title| (title, hint.year.or(item.year)));
    let from_nfo = from_nfo.filter(|name| *name != own);
    for (title, year) in from_nfo.into_iter().chain([own]) {
        match search_title(matcher.search, &title, year, search_kind, interrupt) {
            Ok(Some(key)) => {
                return accept(store, job, item.id, is_show, &key, now);
            }
            Ok(None) => {}
            Err(SearchError::Interrupted) => return Ok(StepOutcome::Interrupted(job.target)),
            Err(_) => return defer_job(store, job, now),
        }
    }
    store.write_jobs(now, &mut |batch| {
        batch.needs_review(item.id)?;
        batch.complete_job(job.id)
    })?;
    Ok(StepOutcome::Completed(job.target))
}

/// What the NFO file beside `item` says about its match. A file or folder that cannot be read says nothing. A source that
/// is not there is [`LookError::Away`], and a provider that cannot be asked is [`LookError::ProviderAway`]: the match
/// has to wait.
fn nfo_hint(
    store: &dyn JobStore,
    source: SourceLookup<'_, '_>,
    details: &dyn DetailsSource,
    item: ItemId,
    kind: SearchKind,
    interrupt: &Interrupt,
) -> Result<NfoHint, LookError> {
    let Some(item) = store.details_item(item)? else {
        return Ok(NfoHint::default());
    };
    let Some(path) = beside::look(store, source, &item)?.nfo else {
        return Ok(NfoHint::default());
    };
    let Some(nfo) = beside::read_small(source, &path, beside::MAX_NFO_BYTES, interrupt)? else {
        return Ok(NfoHint::default());
    };
    details
        .hint(&nfo, kind, interrupt)
        .map_err(|error| stop(&error))
}

/// What a provider that failed means for a job: stop, or wait.
pub(crate) fn stop(error: &SearchError) -> LookError {
    match error {
        SearchError::Interrupted => LookError::Interrupted,
        _ => LookError::ProviderAway,
    }
}

/// The key of the result of a search for `title` that is good enough to take without asking.
fn search_title(
    search: &dyn TitleSearch,
    title: &str,
    year: Option<u16>,
    kind: SearchKind,
    interrupt: &Interrupt,
) -> Result<Option<ItemKey>, SearchError> {
    let candidates = search.search(title, year, kind, interrupt)?;
    let mut seen_keys = HashSet::new();
    let deduped: Vec<_> = candidates
        .into_iter()
        .filter(|candidate| seen_keys.insert(candidate.key.clone()))
        .collect();
    let score_candidates: Vec<Candidate> = deduped
        .iter()
        .map(|candidate| Candidate {
            title: candidate.title.clone(),
            original_title: candidate.original_title.clone(),
            year: candidate.year,
            kind: match candidate.kind {
                SearchKind::Film => Kind::Film,
                SearchKind::Show => Kind::Show,
            },
        })
        .collect();
    let parsed = ParsedName {
        title: title.to_owned(),
        year,
        episodes: (kind == SearchKind::Show).then_some(Episodes {
            season: None,
            first: 1,
            last: 1,
        }),
        ..ParsedName::default()
    };
    Ok(match score::decide(&parsed, &score_candidates) {
        Decision::Accepted(index) => Some(deduped[index].key.clone()),
        Decision::NeedsReview => None,
    })
}

/// Applies a match write inside one transaction, holding it back untouched when `item` plays and rolling back (then
/// deferring) if the playing item's key changed or the playing item disappeared (for example by merging a copy).
///
/// `apply` only runs `set_match` (`merge` / `join_copy`), which leaves a `None` key untouched unless it merges or
/// deletes the playing row. Comparing `batch.item_key(id)? != before` therefore catches any drop of a playing item that
/// already had a key, and if `playing` had `None`, `merge` only fires when `key` matches another row's non-null key.
fn write_match(
    store: &dyn JobStore,
    job: Job,
    item: ItemId,
    now: SystemTime,
    mut apply: impl FnMut(&dyn JobWrite, Option<ItemId>) -> Result<(), StoreError>,
) -> Result<StepOutcome, StoreError> {
    let mut held = false;
    let mut rollback = false;
    let result = store.write_jobs(now, &mut |batch| {
        let playing = batch.playing_item();
        if playing == Some(item) {
            held = true;
            return Ok(());
        }
        let before = match playing {
            Some(id) => Some((id, batch.item_key(id)?)),
            None => None,
        };
        apply(batch, playing)?;
        if let Some((id, before)) = before
            && batch.item_key(id)? != before
        {
            rollback = true;
            return Err(StoreError::Failed("playing item changed".to_owned()));
        }
        batch.complete_job(job.id)
    });
    if rollback {
        return defer_job(store, job, now);
    }
    result?;
    if held {
        return Ok(StepOutcome::Deferred(job.target));
    }
    Ok(StepOutcome::Completed(job.target))
}

/// Matches `item` with `key`, and the episodes of a show with those of the show it is now.
fn accept(
    store: &dyn JobStore,
    job: Job,
    item: ItemId,
    is_show: bool,
    key: &ItemKey,
    now: SystemTime,
) -> Result<StepOutcome, StoreError> {
    let episodes = if is_show {
        store.show_episodes_to_match(item)?
    } else {
        Vec::new()
    };
    write_match(store, job, item, now, |batch, playing| {
        let matched = batch.set_match(item, key, false)?;
        if is_show
            && let Some(matched_id) = matched
            && let Some(show_id) = batch
                .item_key(matched_id)?
                .and_then(|stored| stored.tmdb_show_id())
        {
            for &(ep_id, season, episode) in &episodes {
                if Some(ep_id) == playing {
                    batch.enqueue_job(JobTarget::Match(ep_id), job_priority::NORMAL)?;
                } else {
                    let ep_key = ItemKey::episode(show_id, season, episode);
                    batch.set_match(ep_id, &ep_key, false)?;
                }
            }
        }
        Ok(())
    })
}

fn match_episode(
    store: &dyn JobStore,
    job: Job,
    item_id: ItemId,
    show: ItemId,
    season: Option<u16>,
    episode: u16,
    now: SystemTime,
) -> Result<StepOutcome, StoreError> {
    let Some(season) = season else {
        return complete_job(store, job, now);
    };
    let parent = store.match_item(show)?;
    if let Some(show_tmdb) = parent
        .as_ref()
        .and_then(|item| item.key.as_ref())
        .and_then(ItemKey::tmdb_show_id)
    {
        let key = ItemKey::episode(show_tmdb, season, episode);
        return write_match(store, job, item_id, now, |batch, _| {
            batch.set_match(item_id, &key, false).map(drop)
        });
    }
    if parent.is_some_and(|item| item.state == MatchState::None) {
        store.write_jobs(now, &mut |batch| {
            batch.enqueue_job(JobTarget::Match(show), job.priority)?;
            batch.complete_job(job.id)
        })?;
        return Ok(StepOutcome::Completed(job.target));
    }
    complete_job(store, job, now)
}

fn finish_file_write(
    store: &dyn JobStore,
    job: Job,
    file_id: FileId,
    original_stat: FileStat,
    now: SystemTime,
    applied: bool,
    still_needed: impl FnOnce(&LibraryFile) -> Result<bool, StoreError>,
) -> Result<StepOutcome, StoreError> {
    if applied {
        return Ok(StepOutcome::Completed(job.target));
    }
    match store.file(file_id)? {
        Some(current) if still_needed(&current)? => {
            // A changed stat already fired `jobs_file_changed` to reset attempts and backoff; preserve that reset.
            if current.stat == original_stat {
                defer_job(store, job, now)
            } else {
                Ok(StepOutcome::Deferred(job.target))
            }
        }
        _ => complete_job(store, job, now),
    }
}

pub(crate) fn complete_job(
    store: &dyn JobStore,
    job: Job,
    now: SystemTime,
) -> Result<StepOutcome, StoreError> {
    store.write_jobs(now, &mut |batch| batch.complete_job(job.id))?;
    Ok(StepOutcome::Completed(job.target))
}

/// Puts a job off with its backoff, also one that has panicked. Only changes the row while `attempts` still matches
/// what `job` was picked with, so a reset in the meantime wins.
///
/// # Errors
/// Returns any [`StoreError`] produced while updating the job store.
pub fn defer_job(
    store: &dyn JobStore,
    job: Job,
    now: SystemTime,
) -> Result<StepOutcome, StoreError> {
    let not_before = now.checked_add(backoff_delay(job.attempts)).unwrap_or(now);
    store.write_jobs(now, &mut |batch| {
        batch.fail_job(job.id, job.attempts, not_before)
    })?;
    Ok(StepOutcome::Deferred(job.target))
}
