//! The thread `koma-jobs` (D22 to D25 of the plan of step 11, pull request 7): it fingerprints and probes files,
//! matches items, fetches their details and pictures, and keeps the caches and the library in order.
#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::mem;
#[cfg(test)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use koma_artwork::store::Pictures;
use koma_core::{
    DetailsSource, Interrupt, ItemId, Job, JobStore, JobTarget, MediaProbe, PictureStore, SourceId,
    SourceState, StoreError, TitleSearch, job_priority,
};
use koma_db::{Databases, DbError};
use koma_ffmpeg::FfmpegProbe;
use koma_library::jobs::{
    EnrichServices, JobServices, StepOutcome, backoff_delay, defer_job, pick_job, run_job,
};
use koma_library::provider_pause::{PROVIDER_PAUSE, ProviderPause};
use koma_metadata::catalogue::Catalogue;
use koma_metadata::fanart::FanartClient;
use koma_metadata::keys::{ApiKeys, BUILT_IN_FANART_PROJECT_KEY, BUILT_IN_TMDB_KEY};
use koma_metadata::tmdb::TmdbClient;
use koma_net::{CacheError, DiskCache, HttpClient, NetClient};

use crate::crash::catch_non_fatal;
use crate::online::Online;
use crate::outbox::Message;
use crate::workers::{Workers, lock};

/// Rest between idle steps, so that the end of playback and any forgotten wake are noticed.
const REST: Duration = Duration::from_secs(30);
/// Longest rest after repeated failures writing the library itself.
const LONGEST_REST: Duration = Duration::from_mins(5);
/// Time from thread start to the first upkeep pass.
const FIRST_UPKEEP: Duration = Duration::from_mins(5);
/// Interval between upkeep passes (monotonic).
const UPKEEP: Duration = Duration::from_hours(24);
/// How many consecutive library write failures trigger [`Message::LibraryNotSaved`].
const TELL_AFTER: u32 = 3;

/// Wall and monotonic clock pair supplied by the caller so tests control time without sleeping.
pub(crate) type Clock<'a> = &'a dyn Fn() -> (Instant, SystemTime);

/// What `koma-jobs` works with. `Workers` keeps it so a thread the system refused can be tried again.
pub struct JobParts {
    /// Reads media streams of a file.
    pub probe: Box<dyn MediaProbe>,
    /// Sends HTTP requests.
    pub http: Box<dyn HttpClient>,
    /// API keys for online metadata providers.
    pub keys: ApiKeys,
    /// Optional disk cache for provider responses.
    pub answers: Option<DiskCache>,
    /// Optional disk cache for stored pictures.
    pub pictures: Option<DiskCache>,
}

impl JobParts {
    /// The parts of the program: FFmpeg, the network client sharing `online`'s switch, built-in keys, and the optional
    /// response and picture caches.
    #[must_use]
    pub fn new(online: &Online, answers: Option<DiskCache>, pictures: Option<DiskCache>) -> Self {
        Self {
            probe: Box::new(FfmpegProbe),
            http: Box::new(NetClient::new(online.flag())),
            keys: ApiKeys::with_built_in(BUILT_IN_TMDB_KEY, BUILT_IN_FANART_PROJECT_KEY),
            answers,
            pictures,
        }
    }
}

/// Items and wishes collected from [`JobInbox`] before a step.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Asked {
    pub missing: BTreeSet<ItemId>,
    pub refresh: bool,
    /// The titles on screen as newly told; none when nothing new was told, which an empty list is not.
    pub visible: Option<Vec<ItemId>>,
}

#[derive(Default)]
struct Slots {
    missing: BTreeSet<ItemId>,
    /// The titles on screen as last told, until taken.
    visible: Option<Vec<ItemId>>,
    refresh: bool,
    news: bool,
    stopped: bool,
}

/// Where other threads leave wishes for `koma-jobs`, and how they stop it.
#[derive(Default)]
pub(crate) struct JobInbox {
    state: Mutex<Slots>,
    news: Condvar,
    interrupt: Interrupt,
    #[cfg(test)]
    asleep: AtomicBool,
}

impl JobInbox {
    /// Notes that a stored picture of `item` is missing. Nothing after [`JobInbox::stop`].
    pub(crate) fn missing(&self, item: ItemId) {
        let mut slots = lock(&self.state);
        if slots.stopped {
            return;
        }
        slots.missing.insert(item);
        slots.news = true;
        drop(slots);
        self.news.notify_one();
    }

    /// Notes which titles are on screen, in place of those noted before: an empty list withdraws a wish that is not
    /// saved yet. While `koma-jobs` runs a job or rests after a failure only the newest wish waits; while it is idle
    /// each wish is saved at once, so titles scrolled past stay raised as well. Nothing after [`JobInbox::stop`].
    pub(crate) fn visible(&self, items: &[ItemId]) {
        let mut slots = lock(&self.state);
        if slots.stopped {
            return;
        }
        slots.visible = Some(items.to_vec());
        slots.news = true;
        drop(slots);
        self.news.notify_one();
    }

    /// Asks for every matched and kept title's details again. Nothing after [`JobInbox::stop`].
    pub(crate) fn refresh(&self) {
        let mut slots = lock(&self.state);
        if slots.stopped {
            return;
        }
        slots.refresh = true;
        slots.news = true;
        drop(slots);
        self.news.notify_one();
    }

    /// Wakes `koma-jobs` for a new check of the queue. Nothing after [`JobInbox::stop`].
    pub(crate) fn wake(&self) {
        let mut slots = lock(&self.state);
        if slots.stopped {
            return;
        }
        slots.news = true;
        drop(slots);
        self.news.notify_one();
    }

    /// Stops the thread and triggers its [`Interrupt`].
    pub(crate) fn stop(&self) {
        let mut slots = lock(&self.state);
        slots.stopped = true;
        self.interrupt.trigger();
        drop(slots);
        self.news.notify_one();
    }

    /// Waits for news or until `rest` has passed. Returns `false` when stopped.
    ///
    /// Clears `news` before returning `true`, so a wake arriving during the step sets it again and is not lost.
    pub(crate) fn wait(&self, rest: Duration) -> bool {
        let mut slots = lock(&self.state);
        if slots.stopped {
            return false;
        }
        if mem::take(&mut slots.news) {
            return true;
        }
        if rest.is_zero() {
            return true;
        }
        let until = Instant::now() + rest;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            #[cfg(test)]
            self.asleep.store(true, Ordering::Release);
            let (guard, _) = self
                .news
                .wait_timeout(slots, left)
                .unwrap_or_else(PoisonError::into_inner);
            slots = guard;
            #[cfg(test)]
            self.asleep.store(false, Ordering::Release);
            if slots.stopped {
                return false;
            }
            if mem::take(&mut slots.news) {
                return true;
            }
        }
    }

    /// Takes the waiting wishes without touching `news`.
    pub(crate) fn take(&self) -> Asked {
        let mut slots = lock(&self.state);
        Asked {
            missing: mem::take(&mut slots.missing),
            refresh: mem::take(&mut slots.refresh),
            visible: slots.visible.take(),
        }
    }

    /// The single interrupt of the thread's life.
    pub(crate) fn interrupt(&self) -> &Interrupt {
        &self.interrupt
    }
}

/// Clients built once per thread lifetime and borrowed by each step.
pub(crate) struct Providers<'a> {
    pub search: &'a dyn TitleSearch,
    pub details: &'a dyn DetailsSource,
    pub pictures: &'a dyn PictureStore,
}

/// State of `koma-jobs` across steps.
pub(crate) struct Jobs<'a> {
    databases: &'a Databases,
    workers: &'a Workers,
    clock: Clock<'a>,
    providers: Option<Providers<'a>>,
    /// Whether requests were allowed in the last step, so coming back online resets waiting jobs once.
    asked: bool,
    /// Items whose stored picture was reported missing, kept until queued.
    missing: BTreeSet<ItemId>,
    /// The titles on screen whose waiting details are to be raised, kept until saved.
    visible: Vec<ItemId>,
    /// Whether a full metadata refresh was requested, kept until handled.
    refresh: bool,
    /// When the provider pause expires, if a provider failed.
    closed_until: Option<Instant>,
    /// Monotonic time of the next upkeep pass.
    upkeep_at: Instant,
    failures: u32,
    quiet_until: Option<Instant>,
    told: bool,
}

impl Jobs<'_> {
    /// Runs one step, catching panics outside a job as a failed library write so the thread cannot spin.
    pub(crate) fn step_caught(&mut self) -> Duration {
        catch_non_fatal(|| self.step()).unwrap_or_else(|_| {
            tracing::warn!("koma-jobs panicked outside a job");
            self.write_failed()
        })
    }

    fn step(&mut self) -> Duration {
        let (now, wall) = (self.clock)();
        if let Some(until) = self.quiet_until
            && until > now
        {
            return until.saturating_duration_since(now);
        }
        let asked = self.workers.jobs.take();
        self.missing.extend(asked.missing);
        self.refresh |= asked.refresh;
        if let Some(visible) = asked.visible {
            self.visible = visible;
        }
        self.work(now, wall)
            .unwrap_or_else(|error| self.store_failed(&error))
    }

    fn work(&mut self, now: Instant, wall: SystemTime) -> Result<Duration, StoreError> {
        if !self.visible.is_empty() {
            self.databases.raise_enrich(&self.visible)?;
            self.visible.clear();
        }
        if !self.missing.is_empty() {
            let missing = &self.missing;
            self.databases.write_jobs(wall, &mut |batch| {
                for &item in missing {
                    batch.enqueue_job(JobTarget::Enrich(item), job_priority::VISIBLE)?;
                }
                Ok(())
            })?;
            self.missing.clear();
        }
        let can_ask = self.can_ask();
        if self.refresh {
            self.handle_refresh(can_ask)?;
        }
        if can_ask && !self.asked {
            let connected: Vec<SourceId> = self
                .workers
                .roots()
                .into_iter()
                .map(|(id, _)| id)
                .filter(|&id| lock(&self.workers.states).state(id, now) == SourceState::Connected)
                .collect();
            for id in connected {
                self.databases.retry_source(id)?;
            }
            self.asked = true;
        } else if !can_ask {
            self.asked = false;
        }
        if now >= self.upkeep_at && self.databases.playing_item().is_none() {
            self.run_upkeep(now, wall);
            return Ok(Duration::ZERO);
        }
        let roots = self.workers.roots();
        let closed = self.closed_until.is_some_and(|until| until > now);
        let pause = self
            .providers
            .as_ref()
            .map(|providers| ProviderPause::new(providers.search, providers.details, closed));
        let online = &self.workers.store().online;
        let enrich = match (self.providers.as_ref(), pause.as_ref()) {
            (Some(providers), Some(pause)) if online.notice_seen() => Some(EnrichServices {
                details: pause,
                pictures: providers.pictures,
            }),
            _ => None,
        };
        let search = pause
            .as_ref()
            .filter(|_| can_ask && !closed)
            .map(|pause| pause as &dyn TitleSearch);
        let source = |id: SourceId| {
            let connected =
                lock(&self.workers.states).state(id, (self.clock)().0) == SourceState::Connected;
            if !connected {
                return None;
            }
            roots
                .iter()
                .find(|(source_id, _)| *source_id == id)
                .map(|(_, root)| root.media())
        };
        let services = JobServices {
            source: &source,
            probe: Some(&*self.workers.parts.probe),
            search,
            enrich,
        };
        let Some(job) = pick_job(self.databases, &services, wall)? else {
            return Ok(REST);
        };
        let interrupt = self.workers.jobs.interrupt();
        let result = catch_non_fatal(|| run_job(self.databases, &services, job, wall, interrupt));
        // Anchor the pause to the same step-start `now` as `wall`, so a failed enrichment wakes right when it ends.
        if pause.as_ref().is_some_and(ProviderPause::has_failed) {
            self.closed_until = Some(now + PROVIDER_PAUSE);
            tracing::warn!("pausing metadata provider");
        }
        self.finish_job(job, wall, result)
    }

    fn can_ask(&self) -> bool {
        self.providers.is_some()
            && self.workers.parts.keys.tmdb().as_str().is_some()
            && self.workers.store().online.may_ask()
    }

    fn handle_refresh(&mut self, can_ask: bool) -> Result<(), StoreError> {
        if !can_ask {
            self.workers
                .outbox
                .put(|updates| updates.messages.push(Message::CannotRefresh));
            self.refresh = false;
            return Ok(());
        }
        if let Some(answers) = &self.workers.parts.answers {
            log_cache_error("answers", "clear", &answers.clear());
        }
        let count = self.databases.queue_all_details()?;
        self.closed_until = None;
        let count = u32::try_from(count).unwrap_or(u32::MAX);
        self.workers
            .outbox
            .put(|updates| updates.messages.push(Message::Refreshing(count)));
        self.refresh = false;
        Ok(())
    }

    fn run_upkeep(&mut self, now: Instant, wall: SystemTime) {
        // Move the next upkeep forward before running so a slow or failing part cannot trigger it again early.
        self.upkeep_at = now + UPKEEP;
        match self.databases.queue_old_details(wall) {
            Ok(()) => {}
            Err(DbError::Damaged(_)) => self.workers.damaged(),
            Err(error) => tracing::warn!(%error, "koma-jobs could not queue old details"),
        }
        let interrupt = self.workers.jobs.interrupt();
        if let Some(answers) = &self.workers.parts.answers {
            log_cache_error("answers", "sweep", &answers.sweep(wall, interrupt));
        }
        if let Some(pictures) = &self.workers.parts.pictures {
            log_cache_error("pictures", "sweep", &pictures.sweep(wall, interrupt));
        }
        self.workers.scans.ask_clean_up();
    }

    fn finish_job(
        &mut self,
        job: Job,
        wall: SystemTime,
        result: thread::Result<Result<StepOutcome, StoreError>>,
    ) -> Result<Duration, StoreError> {
        match result {
            Ok(Ok(StepOutcome::Completed(target))) => {
                self.reset_failures();
                self.report_target(target);
                Ok(Duration::ZERO)
            }
            Ok(Ok(StepOutcome::Deferred(target))) => {
                self.reset_failures();
                if matches!(target, JobTarget::Enrich(_)) {
                    self.report_target(target);
                }
                Ok(Duration::ZERO)
            }
            Ok(Ok(StepOutcome::Idle | StepOutcome::Interrupted(_))) => Ok(REST),
            Ok(Err(StoreError::Damaged)) => {
                self.workers.damaged();
                Ok(REST)
            }
            Ok(Err(error)) => {
                let (kind, target) = job_label(job.target);
                tracing::warn!(kind, target, %error, "a job failed; deferring it");
                self.defer(job, wall)
            }
            Err(_) => {
                let (kind, target) = job_label(job.target);
                tracing::warn!(kind, target, "a job panicked; deferring it");
                self.defer(job, wall)
            }
        }
    }

    fn defer(&mut self, job: Job, wall: SystemTime) -> Result<Duration, StoreError> {
        defer_job(self.databases, job, wall)?;
        self.reset_failures();
        if matches!(job.target, JobTarget::Enrich(_)) {
            self.report_target(job.target);
        }
        Ok(Duration::ZERO)
    }

    fn report_target(&self, target: JobTarget) {
        self.workers.outbox.put(|updates| {
            updates.library_changed = true;
            if let JobTarget::Enrich(item) = target {
                updates.retry.insert(item);
            }
        });
    }

    fn reset_failures(&mut self) {
        self.failures = 0;
        self.quiet_until = None;
    }

    fn store_failed(&mut self, error: &StoreError) -> Duration {
        if *error == StoreError::Damaged {
            self.workers.damaged();
            return REST;
        }
        tracing::warn!(%error, "koma-jobs could not write the library");
        self.write_failed()
    }

    fn write_failed(&mut self) -> Duration {
        self.failures = self.failures.saturating_add(1);
        let rest = backoff_delay(self.failures - 1).min(LONGEST_REST);
        self.quiet_until = Some((self.clock)().0 + rest);
        if self.failures >= TELL_AFTER && !mem::replace(&mut self.told, true) {
            self.workers
                .outbox
                .put(|updates| updates.messages.push(Message::LibraryNotSaved));
        }
        rest
    }
}

fn log_cache_error(cache: &str, op: &str, result: &Result<(), CacheError>) {
    if let Err(CacheError::Io(kind)) = result
        && *kind != ErrorKind::NotFound
    {
        tracing::warn!(cache, op, ?kind, "koma-jobs cache upkeep failed");
    }
}

fn job_label(target: JobTarget) -> (&'static str, i64) {
    match target {
        JobTarget::Fingerprint(id) => ("fingerprint", id.0),
        JobTarget::Probe(id) => ("probe", id.0),
        JobTarget::Match(id) => ("match", id.0),
        JobTarget::Enrich(id) => ("enrich", id.0),
    }
}

/// Builds the provider clients once on this stack and lends [`Jobs`] to `work`.
pub(crate) fn with_jobs(
    databases: &Databases,
    workers: &Workers,
    clock: Clock<'_>,
    work: &mut dyn FnMut(&mut Jobs<'_>),
) {
    let parts = &workers.parts;
    let mut tmdb = TmdbClient::new(&*parts.http, parts.keys.clone());
    let mut fanart = FanartClient::new(&*parts.http, parts.keys.clone());
    if let Some(answers) = &parts.answers {
        tmdb = tmdb.with_cache(answers);
        fanart = fanart.with_cache(answers);
    }
    let catalogue = Catalogue::new(&tmdb, &fanart);
    let pictures = parts
        .pictures
        .as_ref()
        .map(|cache| Pictures::new(&*parts.http, cache));
    let providers = pictures.as_ref().map(|pictures| Providers {
        search: &tmdb,
        details: &catalogue,
        pictures,
    });
    let mut jobs = Jobs {
        databases,
        workers,
        clock,
        providers,
        asked: false,
        missing: BTreeSet::new(),
        visible: Vec::new(),
        refresh: false,
        closed_until: None,
        upkeep_at: clock().0 + FIRST_UPKEEP,
        failures: 0,
        quiet_until: None,
        told: false,
    };
    work(&mut jobs);
}

/// Entry point of `koma-jobs`. Owns both `Arc`s and drops them before returning, so before `ThreadGroup` marks it gone.
#[allow(clippy::needless_pass_by_value)] // Takes ownership so both Arcs drop before the thread exits.
pub(crate) fn run(databases: Arc<Databases>, workers: Arc<Workers>) {
    let clock = || (Instant::now(), SystemTime::now());
    with_jobs(&databases, &workers, &clock, &mut |jobs| {
        let mut rest = Duration::ZERO;
        while workers.jobs.wait(rest) {
            rest = jobs.step_caught();
        }
    });
}

#[cfg(test)]
pub(crate) mod tests;
