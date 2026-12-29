//! The enrichment of one item: its details and pictures, from the files beside it and from the providers
//! (step 11 design §5, ADR-0071).

#[cfg(test)]
mod tests;

use std::mem::discriminant;
use std::time::SystemTime;

use koma_core::{
    CLOCK_TOLERANCE, Details, DetailsItem, DetailsRequest, Interrupt, ItemId, ItemKey,
    ItemMetadata, Job, JobStore, KEEP_DETAILS_FOR, MatchItemKind, MatchState, Picture,
    PictureError, Saved, StoreError, VPath,
};

use crate::beside::{self, Beside, LookError};
use crate::jobs::{
    EnrichServices, PROVIDER_BACKOFF, SourceLookup, StepOutcome, backoff_delay, complete_job, stop,
};

/// The largest picture of the user that is read.
const MAX_PICTURE_BYTES: usize = 32 * 1024 * 1024;
/// How many addresses are tried for one picture.
const MAX_ADDRESSES: usize = 3;
/// After this many runs for a picture alone, a title stays without the pictures that cannot be had.
const PICTURE_TRIES: u32 = 8;

/// What the job of one item works with.
pub(crate) struct Enrichment<'f, 'a> {
    pub(crate) store: &'f dyn JobStore,
    pub(crate) source: SourceLookup<'f, 'a>,
    pub(crate) services: EnrichServices<'f>,
    pub(crate) job: Job,
    pub(crate) now: SystemTime,
    pub(crate) interrupt: &'f Interrupt,
}

/// What a job does with the library when it is through.
struct End {
    /// The details to save and what they came from, when there is something to save.
    save: Option<(ItemMetadata, Saved)>,
    /// The job is done; otherwise it comes back after its backoff.
    done: bool,
    /// It comes back for a picture alone, which counts.
    miss: bool,
    /// The provider gave no answer, so a retry waits at least [`PROVIDER_BACKOFF`].
    provider_away: bool,
}

/// The job could not do anything now.
const WAIT: End = End {
    save: None,
    done: false,
    miss: false,
    provider_away: false,
};

/// What is known about the item whose job runs.
#[allow(clippy::struct_excessive_bools)] // Each is one thing that a run knows or finds out on its own.
struct Progress<'i> {
    item: &'i DetailsItem,
    /// The title has a match, so a provider has details of it.
    matched: bool,
    /// What was saved must not be replaced by what one source alone says.
    keeps: bool,
    /// What a provider said is too old to stay (ADR-0071).
    expired: bool,
    /// The drive could not be read.
    away: bool,
    /// The provider could not be asked.
    provider_away: bool,
    /// The provider answered.
    answered: bool,
    /// A picture could not be had now.
    unavailable: bool,
}

impl<'i> Progress<'i> {
    fn new(item: &'i DetailsItem, now: SystemTime) -> Self {
        let (keeps, expired) = match item.saved {
            Saved::Never | Saved::Empty => (false, false),
            Saved::Files => (true, false),
            Saved::Provider(at) => (is_fresh(at, now), !is_fresh(at, now)),
        };
        Self {
            matched: item.key.as_ref().and_then(ItemKey::tmdb).is_some(),
            item,
            keeps,
            expired,
            away: false,
            provider_away: false,
            answered: false,
            unavailable: false,
        }
    }

    /// Whether a drive that is away can be done without: only for a matched title with nothing that must stay. What the
    /// provider says is then saved without the files.
    fn goes_without_drive(&self) -> bool {
        self.matched && !self.keeps
    }
}

/// Whether what a provider said at `at` may stay (ADR-0071).
fn is_fresh(at: SystemTime, now: SystemTime) -> bool {
    match now.duration_since(at) {
        Ok(age) => age < KEEP_DETAILS_FOR,
        // A clock that was wrong.
        Err(ahead) => ahead.duration() <= CLOCK_TOLERANCE,
    }
}

/// Fetches and saves the details and pictures of `item`.
///
/// # Errors
/// Returns any [`StoreError`] produced while reading or updating the job store.
pub(crate) fn run(work: &Enrichment<'_, '_>, item: ItemId) -> Result<StepOutcome, StoreError> {
    let Some(item) = work.store.details_item(item)? else {
        return complete_job(work.store, work.job, work.now);
    };
    let end = match work.enrich(&item) {
        Ok(end) => end,
        Err(LookError::Away) => WAIT,
        Err(LookError::ProviderAway) => End {
            provider_away: true,
            ..WAIT
        },
        Err(LookError::Interrupted) => return Ok(StepOutcome::Interrupted(work.job.target)),
        Err(LookError::Store(error)) => return Err(error),
    };
    work.settle(&item, &end)
}

impl Enrichment<'_, '_> {
    fn enrich(&self, item: &DetailsItem) -> Result<End, LookError> {
        // A film or show without a match and not kept shows the name of its file.
        let titled = matches!(item.kind, MatchItemKind::Film | MatchItemKind::Show);
        if titled && matches!(item.state, MatchState::None | MatchState::Review) {
            return Ok(End { done: true, ..WAIT });
        }
        let mut progress = Progress::new(item, self.now);
        let stored = self.store.item_metadata(item.id)?.unwrap_or_default();
        let (beside, nfo) = self.files(&mut progress)?;
        let details = self.details(&mut progress, nfo.as_deref())?;
        let (metadata, carried) = self.pictures(&mut progress, &beside, details, &stored)?;
        Ok(self.end(&progress, metadata, carried, &stored))
    }

    /// What to write. `carried` says that a picture stayed from before, and `stored` is what is there now.
    fn end(
        &self,
        progress: &Progress<'_>,
        metadata: ItemMetadata,
        carried: bool,
        stored: &ItemMetadata,
    ) -> End {
        let saved = progress.item.saved;
        let obtained = if progress.matched && progress.answered {
            // With a picture from before, the age of that one counts.
            match saved {
                Saved::Provider(at) if carried => Saved::Provider(at),
                _ => Saved::Provider(self.now),
            }
        } else if metadata == ItemMetadata::default() {
            Saved::Empty
        } else {
            Saved::Files
        };
        let miss = progress.unavailable && progress.answered && self.job.misses < PICTURE_TRIES;
        let done = progress.answered && !progress.away && !miss;
        // A job that comes back does not write the same again.
        let merged = ItemMetadata {
            title: metadata.title.clone().or_else(|| stored.title.clone()),
            year: metadata.year.or(stored.year),
            ..metadata.clone()
        };
        let unchanged = !done
            && !progress.expired
            && discriminant(&saved) == discriminant(&obtained)
            && merged == *stored;
        End {
            save: (!unchanged).then_some((metadata, obtained)),
            done,
            miss,
            provider_away: progress.provider_away,
        }
    }

    /// The files beside the item and the content of its NFO file.
    fn files(&self, progress: &mut Progress) -> Result<(Beside, Option<Vec<u8>>), LookError> {
        let read = beside::look(self.store, self.source, progress.item).and_then(|found| {
            let nfo = match &found.nfo {
                Some(path) => self.read(path, beside::MAX_NFO_BYTES)?,
                None => None,
            };
            Ok((found, nfo))
        });
        match read {
            Err(LookError::Away) if progress.goes_without_drive() => {
                progress.away = true;
                Ok((Beside::default(), None))
            }
            read => read,
        }
    }

    fn read(&self, path: &VPath, limit: usize) -> Result<Option<Vec<u8>>, LookError> {
        beside::read_small(self.source, path, limit, self.interrupt)
    }

    /// What the providers and the NFO file say. Without the providers, when they cannot be asked and either nothing is
    /// there or what is there is too old to stay.
    fn details(
        &self,
        progress: &mut Progress<'_>,
        nfo: Option<&[u8]>,
    ) -> Result<Details, LookError> {
        let item = progress.item;
        let request = |local_only| DetailsRequest {
            kind: item.kind,
            id: item.key.as_ref().and_then(ItemKey::tmdb),
            chosen: item.state == MatchState::Chosen,
            local_only,
            nfo,
        };
        let ask = |local_only| {
            let source = self.services.details;
            let answer = source.details(&request(local_only), self.interrupt);
            answer.map_err(|error| stop(&error))
        };
        // What was never saved, or saved with nothing in it, gets its files. Without the drive there are none to show.
        let bare = matches!(item.saved, Saved::Never | Saved::Empty) && !progress.away;
        match ask(false) {
            Ok(details) => {
                progress.answered = true;
                Ok(details)
            }
            Err(LookError::ProviderAway) if bare || progress.expired => {
                progress.provider_away = true;
                ask(true)
            }
            Err(error) => Err(error),
        }
    }

    /// The details with their pictures in the store, and whether one of them stayed from before.
    fn pictures(
        &self,
        progress: &mut Progress<'_>,
        beside: &Beside,
        details: Details,
        stored: &ItemMetadata,
    ) -> Result<(ItemMetadata, bool), LookError> {
        let (poster, no_poster) =
            self.picture(progress, beside.poster.as_ref(), &details.posters)?;
        let (backdrop, no_backdrop) =
            self.picture(progress, beside.backdrop.as_ref(), &details.backdrops)?;
        let (logo, no_logo) = self.picture(progress, beside.logo.as_ref(), &details.logos)?;
        // A picture that cannot be had now stays, unless what was saved is too old for it to.
        let expired = progress.expired;
        let stays =
            |missing: bool, before: &Option<String>| before.clone().filter(|_| missing && !expired);
        let old_poster = stays(no_poster, &stored.poster_hash);
        let old_backdrop = stays(no_backdrop, &stored.backdrop_hash);
        let old_logo = stays(no_logo, &stored.logo_hash);
        let kept = old_poster.is_some() || old_backdrop.is_some();
        let mut carried = kept || old_logo.is_some();
        let mut metadata = details.metadata;
        // The placeholder stands for the poster, and the colour washes the room behind the backdrop.
        let other = backdrop.as_ref().filter(|_| old_poster.is_none());
        let placeholder = poster.as_ref().or(other);
        let blurhash = placeholder.map(|picture| picture.blurhash.clone());
        metadata.blurhash = blurhash.or_else(|| stored.blurhash.clone().filter(|_| kept));
        let other = poster.as_ref().filter(|_| old_backdrop.is_none());
        let washes = backdrop.as_ref().or(other);
        let wash = washes.map(|picture| picture.wash_rgb);
        metadata.wash_rgb = wash.or(stored.wash_rgb.filter(|_| kept));
        metadata.poster_hash = poster.map(|picture| picture.key).or(old_poster);
        metadata.backdrop_hash = backdrop.map(|picture| picture.key).or(old_backdrop);
        metadata.logo_hash = logo.map(|picture| picture.key).or(old_logo);
        for (credit, address) in metadata.credits.iter_mut().zip(&details.photos) {
            let (photo, missing) = self.picture(progress, None, address.as_slice())?;
            let mut before = stored.credits.iter();
            let same = before.find(|old| old.name == credit.name && old.role == credit.role);
            let old = same.and_then(|old| stays(missing, &old.photo_hash));
            carried |= old.is_some();
            credit.photo_hash = photo.map(|picture| picture.key).or(old);
        }
        Ok((metadata, carried))
    }

    /// The picture from the file of the user, else from the first of the addresses that gives one; and whether one
    /// that there may be could not be had now.
    fn picture(
        &self,
        progress: &mut Progress<'_>,
        file: Option<&VPath>,
        addresses: &[String],
    ) -> Result<(Option<Picture>, bool), LookError> {
        let store = self.services.pictures;
        let mut unavailable = false;
        let mut kept = |answer: Result<Picture, PictureError>| match answer {
            Ok(picture) => Ok(Some(picture)),
            Err(PictureError::Unusable) => Ok(None),
            Err(PictureError::Unavailable) => {
                unavailable = true;
                Ok(None)
            }
            Err(PictureError::Interrupted) => Err(LookError::Interrupted),
        };
        if let Some(path) = file {
            match self.read(path, MAX_PICTURE_BYTES) {
                Ok(Some(bytes)) => {
                    if let Some(picture) = kept(store.keep_file(&bytes))? {
                        return Ok((Some(picture), false));
                    }
                }
                Ok(None) => {}
                Err(LookError::Away) if progress.goes_without_drive() => progress.away = true,
                Err(error) => return Err(error),
            }
        }
        for address in addresses.iter().take(MAX_ADDRESSES) {
            if let Some(picture) = kept(store.keep_url(address, self.interrupt))? {
                return Ok((Some(picture), false));
            }
        }
        progress.unavailable |= unavailable;
        Ok((None, unavailable))
    }

    /// Writes what the job ends with, unless the item changed while it ran: then the job stays as that change left it,
    /// and runs again for what the item is now.
    fn settle(&self, item: &DetailsItem, end: &End) -> Result<StepOutcome, StoreError> {
        let mut delay = backoff_delay(self.job.attempts);
        if end.provider_away {
            delay = delay.max(PROVIDER_BACKOFF);
        }
        let not_before = self.now.checked_add(delay).unwrap_or(self.now);
        let mut done = false;
        self.store.write_jobs(self.now, &mut |batch| {
            if !batch.item_is(item.id, item.key.as_ref(), item.state)? {
                return Ok(());
            }
            if let Some((metadata, saved)) = &end.save {
                batch.save_details(item.id, metadata, *saved)?;
            }
            if end.miss {
                batch.count_miss(self.job.id)?;
            }
            done = end.done;
            if done {
                batch.complete_job(self.job.id)
            } else {
                batch.fail_job(self.job.id, self.job.attempts, not_before)
            }
        })?;
        Ok(if done {
            StepOutcome::Completed(self.job.target)
        } else {
            StepOutcome::Deferred(self.job.target)
        })
    }
}
