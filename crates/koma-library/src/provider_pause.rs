//! Leaving a provider alone after it failed. The pause has no clock: whoever uses it keeps the time.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use koma_core::{
    Details, DetailsRequest, DetailsSource, Interrupt, NfoHint, SearchCandidate, SearchError,
    SearchKind, TitleSearch,
};

use crate::jobs::PROVIDER_BACKOFF;

/// How long the provider is left alone after it failed. It is as long as an enrichment that found no provider waits.
pub const PROVIDER_PAUSE: Duration = PROVIDER_BACKOFF;

/// Passes on to the provider until it fails; after that, or when it starts closed, it answers
/// [`SearchError::Unavailable`] to what would ask the provider. Details that need no provider still pass. A failure is
/// [`SearchError::RateLimited`] or [`SearchError::Failed`]; offline mode, a missing key and an interrupt are none.
pub struct ProviderPause<'a> {
    search: &'a dyn TitleSearch,
    details: &'a dyn DetailsSource,
    closed: AtomicBool,
    failed: AtomicBool,
}

impl<'a> ProviderPause<'a> {
    /// Stands before `search` and `details`; `closed` while an earlier pause lasts.
    #[must_use]
    pub fn new(search: &'a dyn TitleSearch, details: &'a dyn DetailsSource, closed: bool) -> Self {
        Self {
            search,
            details,
            closed: AtomicBool::new(closed),
            failed: AtomicBool::new(false),
        }
    }

    /// Whether the provider failed through this one, so that a new pause begins.
    #[must_use]
    pub fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// Asks the provider, unless it is closed.
    fn ask<T>(&self, call: impl FnOnce() -> Result<T, SearchError>) -> Result<T, SearchError> {
        if self.closed.load(Ordering::Relaxed) {
            return Err(SearchError::Unavailable);
        }
        let answer = call();
        if matches!(
            answer,
            Err(SearchError::RateLimited | SearchError::Failed(_))
        ) {
            self.closed.store(true, Ordering::Relaxed);
            self.failed.store(true, Ordering::Relaxed);
        }
        answer
    }
}

impl TitleSearch for ProviderPause<'_> {
    fn search(
        &self,
        title: &str,
        year: Option<u16>,
        kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<Vec<SearchCandidate>, SearchError> {
        self.ask(|| self.search.search(title, year, kind, interrupt))
    }
}

impl DetailsSource for ProviderPause<'_> {
    fn hint(
        &self,
        nfo: &[u8],
        kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<NfoHint, SearchError> {
        self.ask(|| self.details.hint(nfo, kind, interrupt))
    }

    fn details(
        &self,
        request: &DetailsRequest<'_>,
        interrupt: &Interrupt,
    ) -> Result<Details, SearchError> {
        let call = || self.details.details(request, interrupt);
        if request.local_only || request.id.is_none() {
            return call();
        }
        self.ask(call)
    }
}

#[cfg(test)]
mod tests;
