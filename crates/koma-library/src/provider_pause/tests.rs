use std::sync::Mutex;

use koma_core::fakes::FakeDetails;
use koma_core::{Details, ItemMetadata, MatchItemKind, SearchCandidate, TmdbId};

use super::*;

/// A title search that notes what it is asked and answers as told.
struct Catalog {
    answer: Result<Vec<SearchCandidate>, SearchError>,
    asked: Mutex<Vec<(String, Option<u16>, SearchKind)>>,
}

impl Catalog {
    fn new(answer: Result<Vec<SearchCandidate>, SearchError>) -> Catalog {
        Catalog {
            answer,
            asked: Mutex::new(Vec::new()),
        }
    }

    fn asked(&self) -> Vec<(String, Option<u16>, SearchKind)> {
        self.asked.lock().unwrap().clone()
    }
}

impl TitleSearch for Catalog {
    fn search(
        &self,
        title: &str,
        year: Option<u16>,
        kind: SearchKind,
        _: &Interrupt,
    ) -> Result<Vec<SearchCandidate>, SearchError> {
        let asked = (title.to_owned(), year, kind);
        self.asked.lock().unwrap().push(asked);
        self.answer.clone()
    }
}

/// What the three ways of asking give, without what they found.
type Ask = fn(&ProviderPause<'_>, &Interrupt) -> Result<(), SearchError>;

const SEARCH: Ask = |pause, interrupt| {
    let found = pause.search("Glass Harbour", Some(2007), SearchKind::Show, interrupt);
    found.map(drop)
};
const HINT: Ask = |pause, interrupt| {
    pause
        .hint(b"<movie/>", SearchKind::Film, interrupt)
        .map(drop)
};
const DETAILS: Ask =
    |pause, interrupt| pause.details(&request(Some(7), false), interrupt).map(drop);
const ALL: [Ask; 3] = [SEARCH, HINT, DETAILS];

fn request(id: Option<u64>, local_only: bool) -> DetailsRequest<'static> {
    DetailsRequest {
        kind: MatchItemKind::Film,
        id: id.map(TmdbId::Movie),
        chosen: true,
        local_only,
        nfo: None,
    }
}

fn titled(title: &str) -> Details {
    Details {
        metadata: ItemMetadata {
            title: Some(title.to_owned()),
            ..ItemMetadata::default()
        },
        ..Details::default()
    }
}

/// How often the two providers were asked.
fn calls(catalog: &Catalog, details: &FakeDetails) -> usize {
    catalog.asked().len() + details.hints_asked().len() + details.requests().len()
}

#[test]
fn an_answer_passes_on_and_closes_nothing() {
    let catalog = Catalog::new(Ok(Vec::new()));
    let details = FakeDetails::new().with_details(
        MatchItemKind::Film,
        Some(TmdbId::Movie(7)),
        titled("Seven"),
    );
    let pause = ProviderPause::new(&catalog, &details, false);
    let interrupt = Interrupt::new();
    for ask in ALL {
        assert_eq!(ask(&pause, &interrupt), Ok(()));
    }
    let answer = pause.details(&request(Some(7), false), &interrupt);
    assert_eq!(answer, Ok(titled("Seven")));
    let asked = ("Glass Harbour".to_owned(), Some(2007), SearchKind::Show);
    assert_eq!(catalog.asked(), [asked]);
    assert_eq!(
        details.hints_asked(),
        [(b"<movie/>".to_vec(), SearchKind::Film)]
    );
    assert!(!pause.has_failed());
}

#[test]
fn a_failure_closes_it() {
    for error in [
        SearchError::RateLimited,
        SearchError::Failed("500".to_owned()),
    ] {
        for first in ALL {
            let catalog = Catalog::new(Err(error.clone()));
            let details = FakeDetails::new().with_error(error.clone());
            let pause = ProviderPause::new(&catalog, &details, false);
            let interrupt = Interrupt::new();
            assert!(!pause.has_failed());
            assert_eq!(first(&pause, &interrupt), Err(error.clone()));
            assert!(pause.has_failed());
            assert_eq!(calls(&catalog, &details), 1);
            for ask in ALL {
                assert_eq!(ask(&pause, &interrupt), Err(SearchError::Unavailable));
            }
            assert_eq!(calls(&catalog, &details), 1);
        }
    }
}

#[test]
fn offline_and_no_key_cause_no_pause() {
    // Offline and a missing key give Unavailable; the interrupt is passed on and gives Interrupted.
    let stopped = Interrupt::new();
    stopped.trigger();
    let catalog = Catalog::new(Err(SearchError::Unavailable));
    let details = FakeDetails::new().with_error(SearchError::Unavailable);
    let pause = ProviderPause::new(&catalog, &details, false);
    for ask in ALL.into_iter().chain(ALL) {
        assert_eq!(
            ask(&pause, &Interrupt::new()),
            Err(SearchError::Unavailable)
        );
    }
    assert_eq!(calls(&catalog, &details), 6);
    assert_eq!(HINT(&pause, &stopped), Err(SearchError::Interrupted));
    assert_eq!(DETAILS(&pause, &stopped), Err(SearchError::Interrupted));
    let interrupted = Catalog::new(Err(SearchError::Interrupted));
    let pause = ProviderPause::new(&interrupted, &details, false);
    for _ in 0..2 {
        assert_eq!(
            SEARCH(&pause, &Interrupt::new()),
            Err(SearchError::Interrupted)
        );
    }
    assert_eq!(interrupted.asked().len(), 2);
    assert!(!pause.has_failed());
}

#[test]
fn local_details_pass_while_it_is_closed() {
    let catalog = Catalog::new(Ok(Vec::new()));
    // A request that asks no provider is answered by what is set for no id.
    let details = FakeDetails::new().with_details(MatchItemKind::Film, None, titled("From files"));
    let pause = ProviderPause::new(&catalog, &details, true);
    for local in [request(None, false), request(Some(7), true)] {
        let answer = pause.details(&local, &Interrupt::new());
        assert_eq!(answer, Ok(titled("From files")));
    }
    assert_eq!(details.requests().len(), 2);
    assert!(!pause.has_failed());
}

#[test]
fn closed_it_asks_nothing() {
    let catalog = Catalog::new(Ok(Vec::new()));
    let details = FakeDetails::new();
    let pause = ProviderPause::new(&catalog, &details, true);
    for ask in ALL {
        assert_eq!(
            ask(&pause, &Interrupt::new()),
            Err(SearchError::Unavailable)
        );
    }
    assert_eq!(calls(&catalog, &details), 0);
    // Only a failure of its own counts, or a pause would never end.
    assert!(!pause.has_failed());
}
