//! The enrichment of one item: its details and pictures, from the files beside it and from the providers
//! (step 11 design §5, ADR-0071).

#[cfg(test)]
mod tests;

use std::time::SystemTime;

use koma_core::{
    CLOCK_TOLERANCE, Details, DetailsItem, DetailsRequest, Interrupt, ItemId, ItemKey,
    ItemMetadata, Job, JobStore, KEEP_DETAILS_FOR, MatchItemKind, MatchState, Picture,
    PictureError, StoreError, VPath,
};

use crate::beside::{self, Beside, LookError};
use crate::jobs::{EnrichServices, SourceLookup, StepOutcome, backoff_delay, complete_job, stop};

/// The largest picture of the user that is read.
const MAX_PICTURE_BYTES: usize = 32 * 1024 * 1024;
/// How many addresses are tried for one picture.
const MAX_ADDRESSES: usize = 3;
/// After this many failures a title stays without the pictures that cannot be loaded.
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
    /// The details to save, when there are any.
    save: Option<ItemMetadata>,
    /// The job is done; otherwise it comes back after its backoff.
    done: bool,
}

/// The job could not do anything now.
const WAIT: End = End {
    save: None,
    done: false,
};

/// What is known about the item whose job runs.
struct Progress<'i> {
    item: &'i DetailsItem,
    /// Details were saved, and are young enough to keep.
    fresh: bool,
    /// The job has to come back, for a source or a provider that could not be asked.
    again: bool,
    /// The job has to come back for a picture.
    missed: bool,
}

impl Progress<'_> {
    /// Whether a source that is away can be done without: only for a matched title whose details are too old to keep.
    /// What a provider says is then saved without the files.
    fn goes_without_source(&self) -> bool {
        let matched = self.item.key.as_ref().and_then(ItemKey::tmdb).is_some();
        matched && self.item.saved.is_some() && !self.fresh
    }
}

/// Whether details saved at `saved` may stay (ADR-0071).
fn is_fresh(saved: SystemTime, now: SystemTime) -> bool {
    match now.duration_since(saved) {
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
            return Ok(End {
                save: None,
                done: true,
            });
        }
        let mut progress = Progress {
            fresh: item.saved.is_some_and(|saved| is_fresh(saved, self.now)),
            item,
            again: false,
            missed: false,
        };
        let (beside, nfo) = self.files(&mut progress)?;
        let details = self.details(&mut progress, nfo.as_deref())?;
        let metadata = self.pictures(&mut progress, &beside, details)?;
        // What is there is better than the same without a picture.
        // Fresh details were asked of their provider and read their files, or the job would have stopped by now.
        if progress.missed && progress.fresh {
            return Err(LookError::Away);
        }
        Ok(End {
            done: !progress.again && !progress.missed,
            save: Some(metadata),
        })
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
            Err(LookError::Away) if progress.goes_without_source() => {
                progress.again = true;
                Ok((Beside::default(), None))
            }
            read => read,
        }
    }

    fn read(&self, path: &VPath, limit: usize) -> Result<Option<Vec<u8>>, LookError> {
        beside::read_small(self.source, path, limit, self.interrupt)
    }

    /// What the providers and the NFO file say. Without the providers, when they cannot be asked and there is nothing
    /// good to keep.
    fn details(&self, progress: &mut Progress, nfo: Option<&[u8]>) -> Result<Details, LookError> {
        let item = &progress.item;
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
        match ask(false) {
            Err(LookError::Away) if !progress.fresh => {
                progress.again = true;
                ask(true)
            }
            answer => answer,
        }
    }

    /// The details with their pictures in the store.
    fn pictures(
        &self,
        progress: &mut Progress,
        beside: &Beside,
        details: Details,
    ) -> Result<ItemMetadata, LookError> {
        let poster = self.picture(progress, beside.poster.as_ref(), &details.posters)?;
        let backdrop = self.picture(progress, beside.backdrop.as_ref(), &details.backdrops)?;
        let logo = self.picture(progress, beside.logo.as_ref(), &details.logos)?;
        let mut metadata = details.metadata;
        // The placeholder stands for the poster, and the colour washes the room behind the backdrop.
        let placeholder = poster.as_ref().or(backdrop.as_ref());
        metadata.blurhash = placeholder.map(|picture| picture.blurhash.clone());
        let washes = backdrop.as_ref().or(poster.as_ref());
        metadata.wash_rgb = washes.map(|picture| picture.wash_rgb);
        metadata.poster_hash = poster.map(|picture| picture.key);
        metadata.backdrop_hash = backdrop.map(|picture| picture.key);
        metadata.logo_hash = logo.map(|picture| picture.key);
        for (credit, address) in metadata.credits.iter_mut().zip(&details.photos) {
            let photo = self.picture(progress, None, address.as_slice())?;
            credit.photo_hash = photo.map(|picture| picture.key);
        }
        Ok(metadata)
    }

    /// The picture from the file of the user, else from the first of the addresses that gives one.
    fn picture(
        &self,
        progress: &mut Progress,
        file: Option<&VPath>,
        addresses: &[String],
    ) -> Result<Option<Picture>, LookError> {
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
                        return Ok(Some(picture));
                    }
                }
                Ok(None) => {}
                Err(LookError::Away) if progress.goes_without_source() => progress.again = true,
                Err(error) => return Err(error),
            }
        }
        for address in addresses.iter().take(MAX_ADDRESSES) {
            if let Some(picture) = kept(store.keep_url(address, self.interrupt))? {
                return Ok(Some(picture));
            }
        }
        progress.missed |= unavailable && self.job.attempts < PICTURE_TRIES;
        Ok(None)
    }

    /// Writes what the job ends with, unless the item changed while it ran: then the job stays as that change left it,
    /// and runs again for what the item is now.
    fn settle(&self, item: &DetailsItem, end: &End) -> Result<StepOutcome, StoreError> {
        let delay = backoff_delay(self.job.attempts);
        let not_before = self.now.checked_add(delay).unwrap_or(self.now);
        let mut done = false;
        self.store.write_jobs(self.now, &mut |batch| {
            if !batch.item_is(item.id, item.key.as_ref(), item.state)? {
                return Ok(());
            }
            if let Some(metadata) = &end.save {
                batch.save_details(item.id, metadata)?;
            }
            done = end.done;
            if done {
                batch.complete_job(self.job.id)
            } else {
                batch.fail_job(self.job.id, not_before)
            }
        })?;
        Ok(if done {
            StepOutcome::Completed(self.job.target)
        } else {
            StepOutcome::Deferred(self.job.target)
        })
    }
}
