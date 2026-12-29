//! Everything that is known about a title, from its NFO file, TMDB and Fanart.tv.
//!
//! An NFO file wins over TMDB field by field, unless it describes another title than the match. Fanart.tv is asked
//! only for the pictures that TMDB lacks.

use std::collections::HashSet;

use koma_core::{
    Credit, CreditRole, Details, DetailsRequest, DetailsSource, Interrupt, ItemKey, ItemMetadata,
    MatchItemKind, NfoHint, SearchError, SearchKind, TmdbId,
};
use koma_net::NetError;

use crate::fanart::FanartClient;
use crate::merge::{lang_prefix, language_rank, merge_episode, merge_film, merge_show, name_key};
use crate::nfo::{NfoDocument, parse_nfo};
use crate::tmdb::{TmdbClient, map_search_error};
use crate::types::{
    ArtworkCandidate, ArtworkKind, EpisodeMetadata, ExternalIds, FilmMetadata, MetadataError,
    PersonCredit, ShowMetadata,
};

/// How many people of each role are kept, in the order in which they are shown.
const SHOWN: [(CreditRole, usize); 5] = [
    (CreditRole::Cast, 15),
    (CreditRole::Director, 2),
    (CreditRole::Writer, 3),
    (CreditRole::Music, 2),
    (CreditRole::Editor, 2),
];

/// Everything that is known about a title, from its NFO file, TMDB and Fanart.tv.
pub struct Catalogue<'a> {
    tmdb: &'a TmdbClient<'a>,
    fanart: &'a FanartClient<'a>,
}

impl<'a> Catalogue<'a> {
    /// Joins what the two clients and NFO files say, in the language of `tmdb`.
    #[must_use]
    pub const fn new(tmdb: &'a TmdbClient<'a>, fanart: &'a FanartClient<'a>) -> Self {
        Self { tmdb, fanart }
    }

    /// The match that the ids of an NFO file give. One that TMDB refuses gives none. An answer that cannot be read
    /// still says that TMDB has the id: it follows a 200.
    fn key_of(
        &self,
        ids: &ExternalIds,
        kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<Option<ItemKey>, SearchError> {
        if let Some(id) = ids.tmdb {
            let (answer, key) = match kind {
                SearchKind::Film => (
                    self.tmdb.fetch_movie(id, interrupt).map(drop),
                    ItemKey::movie(id),
                ),
                SearchKind::Show => (
                    self.tmdb.fetch_show(id, interrupt).map(drop),
                    ItemKey::show(id),
                ),
            };
            let found = match answer {
                Err(MetadataError::InvalidResponse) => Some(key),
                answer => known(answer)?.map(|()| key),
            };
            if found.is_some() {
                return Ok(found);
            }
        }
        self.tmdb
            .find(ids, kind, interrupt)
            .map_err(map_search_error)
    }

    fn film(
        &self,
        request: &DetailsRequest<'_>,
        documents: Vec<NfoDocument>,
        interrupt: &Interrupt,
    ) -> Result<Details, SearchError> {
        let id = match request.id {
            Some(TmdbId::Movie(id)) => Some(id),
            _ => None,
        };
        let asked = id.filter(|_| !request.local_only);
        let provider = match asked {
            Some(id) => known(self.tmdb.fetch_movie(id, interrupt))?,
            None => None,
        };
        let nfo = first_film(documents).filter(|nfo| {
            let ids = provider.as_ref().map(|film| &film.ids);
            id.is_none_or(|id| describes(&nfo.ids, id, ids, request.chosen))
        });
        let fanart = match (asked, &provider) {
            (Some(id), Some(film)) if self.lacks(&film.artwork) => {
                pictures(self.fanart.fetch_movie_artwork(&id.to_string(), interrupt))?
            }
            _ => Vec::new(),
        };
        let film = merge_film(nfo, provider, fanart, self.tmdb.language());
        let metadata = ItemMetadata {
            title: film.title,
            year: film.year,
            imdb: film.ids.imdb,
            tvdb: film.ids.tvdb,
            released: film.released,
            overview: film.overview,
            tagline: film.tagline,
            rating_tenths: film.rating_tenths,
            certification: film.certification,
            runtime_secs: film.runtime_secs,
            genres: film.genres,
            ..ItemMetadata::default()
        };
        Ok(joined(
            metadata,
            &film.credits,
            &film.artwork,
            ArtworkKind::Backdrop,
        ))
    }

    fn show(
        &self,
        request: &DetailsRequest<'_>,
        documents: Vec<NfoDocument>,
        interrupt: &Interrupt,
    ) -> Result<Details, SearchError> {
        let id = match request.id {
            Some(TmdbId::Show(id)) => Some(id),
            _ => None,
        };
        let provider = match id.filter(|_| !request.local_only) {
            Some(id) => known(self.tmdb.fetch_show(id, interrupt))?,
            None => None,
        };
        let nfo = first_show(documents).filter(|nfo| {
            let ids = provider.as_ref().map(|show| &show.ids);
            id.is_none_or(|id| describes(&nfo.ids, id, ids, request.chosen))
        });
        // Fanart.tv knows shows by their id at TheTVDB only.
        let fanart = match &provider {
            Some(show) if self.lacks(&show.artwork) => match show.ids.tvdb {
                Some(tvdb) => pictures(self.fanart.fetch_tv_artwork(tvdb, interrupt))?,
                None => Vec::new(),
            },
            _ => Vec::new(),
        };
        let show = merge_show(nfo, provider, fanart, self.tmdb.language());
        let metadata = ItemMetadata {
            title: show.title,
            year: show.year,
            imdb: show.ids.imdb,
            tvdb: show.ids.tvdb,
            released: show.released,
            overview: show.overview,
            rating_tenths: show.rating_tenths,
            certification: show.certification,
            genres: show.genres,
            ..ItemMetadata::default()
        };
        Ok(joined(
            metadata,
            &show.credits,
            &show.artwork,
            ArtworkKind::Backdrop,
        ))
    }

    /// An episode, whose `season` and `number` are those in the name of its file.
    fn episode(
        &self,
        request: &DetailsRequest<'_>,
        documents: Vec<NfoDocument>,
        season: Option<u16>,
        number: u16,
        interrupt: &Interrupt,
    ) -> Result<Details, SearchError> {
        let provider = match request.id {
            // The numbers of the match count here, which the user may have chosen.
            Some(TmdbId::Episode {
                show,
                season,
                episode,
            }) if !request.local_only => known(self.tmdb.fetch_season(show, season, interrupt))?
                .and_then(|episodes| {
                    episodes
                        .into_iter()
                        .find(|found| found.episode == Some(episode))
                }),
            _ => None,
        };
        // Nothing shows the guests of an episode, so they are dropped before they can take the place of the crew.
        let nfo = own_episode(documents, season, number).map(|mut nfo| {
            nfo.credits.retain(|credit| credit.role != CreditRole::Cast);
            nfo
        });
        let episode = merge_episode(nfo, provider, self.tmdb.language());
        let metadata = ItemMetadata {
            title: episode.title,
            year: episode.year,
            imdb: episode.ids.imdb,
            tvdb: episode.ids.tvdb,
            released: episode.released,
            overview: episode.overview,
            rating_tenths: episode.rating_tenths,
            runtime_secs: episode.runtime_secs,
            ..ItemMetadata::default()
        };
        Ok(joined(
            metadata,
            &episode.credits,
            &episode.artwork,
            ArtworkKind::Still,
        ))
    }

    /// Whether a poster, a backdrop or a logo in the wanted language is missing.
    fn lacks(&self, artwork: &[ArtworkCandidate]) -> bool {
        let wanted = lang_prefix(self.tmdb.language());
        [
            ArtworkKind::Poster,
            ArtworkKind::Backdrop,
            ArtworkKind::ClearLogo,
        ]
        .into_iter()
        .any(|kind| {
            !artwork.iter().any(|candidate| {
                candidate.kind == kind && language_rank(candidate.language.as_deref(), wanted) == 0
            })
        })
    }
}

impl DetailsSource for Catalogue<'_> {
    fn hint(
        &self,
        nfo: &[u8],
        kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<NfoHint, SearchError> {
        let documents = documents(Some(nfo));
        let found = match kind {
            SearchKind::Film => first_film(documents).map(|film| (film.ids, film.title, film.year)),
            SearchKind::Show => first_show(documents).map(|show| (show.ids, show.title, show.year)),
        };
        let Some((ids, title, year)) = found else {
            return Ok(NfoHint::default());
        };
        Ok(NfoHint {
            key: self.key_of(&ids, kind, interrupt)?,
            title,
            year,
        })
    }

    fn details(
        &self,
        request: &DetailsRequest<'_>,
        interrupt: &Interrupt,
    ) -> Result<Details, SearchError> {
        let documents = documents(request.nfo);
        match request.kind {
            MatchItemKind::Film | MatchItemKind::Other => self.film(request, documents, interrupt),
            MatchItemKind::Show => self.show(request, documents, interrupt),
            MatchItemKind::Episode {
                season, episode, ..
            } => self.episode(request, documents, season, episode, interrupt),
        }
    }
}

/// The documents of the NFO file; none when there is no file or it cannot be read.
fn documents(nfo: Option<&[u8]>) -> Vec<NfoDocument> {
    let Some(bytes) = nfo else {
        return Vec::new();
    };
    parse_nfo(bytes).unwrap_or_else(|_| {
        tracing::debug!("an nfo file cannot be read");
        Vec::new()
    })
}

fn first_film(documents: Vec<NfoDocument>) -> Option<FilmMetadata> {
    documents.into_iter().find_map(|document| match document {
        NfoDocument::Film(film) => Some(film),
        _ => None,
    })
}

fn first_show(documents: Vec<NfoDocument>) -> Option<ShowMetadata> {
    documents.into_iter().find_map(|document| match document {
        NfoDocument::Show(show) => Some(show),
        _ => None,
    })
}

/// The episode with the numbers of the file name, else the only one there is. A name without a season goes by the
/// number of the episode.
fn own_episode(
    documents: Vec<NfoDocument>,
    season: Option<u16>,
    number: u16,
) -> Option<EpisodeMetadata> {
    let mut episodes: Vec<EpisodeMetadata> = documents
        .into_iter()
        .filter_map(|document| match document {
            NfoDocument::Episode(episode) => Some(episode),
            _ => None,
        })
        .collect();
    let own = episodes.iter().position(|found| {
        found.episode == Some(number) && season.is_none_or(|season| found.season == Some(season))
    });
    match own {
        Some(at) => Some(episodes.swap_remove(at)),
        None if episodes.len() == 1 => episodes.pop(),
        None => None,
    }
}

/// Whether an NFO file with the ids `nfo` describes the title with the TMDB id `id`, for which TMDB gives the ids
/// `provider`. When no id can be compared, it does unless the user chose the match.
fn describes(nfo: &ExternalIds, id: u64, provider: Option<&ExternalIds>, chosen: bool) -> bool {
    let imdb = nfo
        .imdb
        .as_ref()
        .zip(provider.and_then(|ids| ids.imdb.as_ref()))
        .map(|(one, other)| one.eq_ignore_ascii_case(other));
    if let Some(tmdb) = nfo.tmdb {
        // TMDB drops and merges ids, so that a file can name an old one beside the right IMDb id.
        return tmdb == id || imdb == Some(true);
    }
    let tvdb = nfo
        .tvdb
        .zip(provider.and_then(|ids| ids.tvdb))
        .map(|(one, other)| one == other);
    imdb.or(tvdb).unwrap_or(!chosen)
}

/// An answer that will stay the same tells that nothing is known.
fn known<T>(answer: Result<T, MetadataError>) -> Result<Option<T>, SearchError> {
    match answer {
        Ok(found) => Ok(Some(found)),
        Err(err) if err.is_final() => Ok(None),
        Err(err) => Err(map_search_error(err)),
    }
}

/// The pictures of Fanart.tv. Only an interrupt is passed on: a title is complete enough without them.
fn pictures(
    answer: Result<Vec<ArtworkCandidate>, MetadataError>,
) -> Result<Vec<ArtworkCandidate>, SearchError> {
    match answer {
        Ok(found) => Ok(found),
        Err(MetadataError::Network(NetError::Interrupted)) => Err(SearchError::Interrupted),
        Err(_) => {
            tracing::debug!("fanart.tv gave no pictures");
            Ok(Vec::new())
        }
    }
}

/// The people who are shown: so many of each role, each person once in a role.
fn shown(credits: &[PersonCredit]) -> Vec<&PersonCredit> {
    SHOWN
        .into_iter()
        .flat_map(|(role, limit)| {
            let mut names = HashSet::new();
            credits
                .iter()
                .filter(move |credit| credit.role == role && names.insert(name_key(&credit.name)))
                .take(limit)
        })
        .collect()
}

fn joined(
    metadata: ItemMetadata,
    credits: &[PersonCredit],
    artwork: &[ArtworkCandidate],
    backdrop: ArtworkKind,
) -> Details {
    let addresses = |kind| {
        artwork
            .iter()
            .filter(|candidate| candidate.kind == kind)
            .map(|candidate| candidate.url.clone())
            .collect()
    };
    let shown = shown(credits);
    Details {
        photos: shown.iter().map(|credit| credit.photo.clone()).collect(),
        metadata: ItemMetadata {
            credits: shown
                .into_iter()
                .map(|credit| Credit {
                    name: credit.name.clone(),
                    role: credit.role,
                    character: credit.character.clone(),
                    photo_hash: None,
                })
                .collect(),
            ..metadata
        },
        posters: addresses(ArtworkKind::Poster),
        backdrops: addresses(backdrop),
        logos: addresses(ArtworkKind::ClearLogo),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::ApiKeys;
    use koma_core::{Credit, CreditRole, ItemId, ItemKey, ItemMetadata, MatchItemKind, TmdbId};
    use koma_net::fake::FakeHttpClient;
    use koma_net::{DiskCache, HttpResponse, NetError};
    use tempfile::TempDir;

    fn keys() -> ApiKeys {
        ApiKeys::with_built_in(Some("T"), Some("F"))
    }

    fn with<T>(http: &FakeHttpClient, run: impl FnOnce(&Catalogue<'_>) -> T) -> T {
        let tmdb = TmdbClient::new(http, keys());
        let fanart = FanartClient::new(http, keys());
        run(&Catalogue::new(&tmdb, &fanart))
    }

    fn request(kind: MatchItemKind, id: Option<TmdbId>, nfo: Option<&str>) -> DetailsRequest<'_> {
        DetailsRequest {
            kind,
            id,
            chosen: false,
            local_only: false,
            nfo: nfo.map(str::as_bytes),
        }
    }

    fn details(http: &FakeHttpClient, request: &DetailsRequest<'_>) -> Details {
        with(http, |catalogue| {
            catalogue.details(request, &Interrupt::new()).unwrap()
        })
    }

    fn hint(http: &FakeHttpClient, nfo: &str, kind: SearchKind) -> Result<NfoHint, SearchError> {
        with(http, |catalogue| {
            catalogue.hint(nfo.as_bytes(), kind, &Interrupt::new())
        })
    }

    /// The provider and path of each request.
    fn asked(http: &FakeHttpClient) -> Vec<String> {
        http.requests()
            .iter()
            .map(|sent| {
                let address = sent.url.split('?').next().unwrap();
                address
                    .replace("https://api.themoviedb.org/3", "tmdb")
                    .replace("https://webservice.fanart.tv/v3.2", "fanart")
            })
            .collect()
    }

    fn ok(http: &FakeHttpClient, body: impl Into<Vec<u8>>) {
        http.push_ok("https://example.test/answer", body);
    }

    fn status(http: &FakeHttpClient, status: u16) {
        http.push(Ok(HttpResponse {
            status,
            headers: Vec::new(),
            body: Vec::new(),
            final_url: "https://example.test/answer".to_owned(),
        }));
    }

    const FILM: Option<TmdbId> = Some(TmdbId::Movie(1));
    const SHOW: Option<TmdbId> = Some(TmdbId::Show(1));

    /// A film or show that has a poster, a backdrop and a logo in English, with `extra` members.
    fn full(extra: &str) -> String {
        format!(
            r#"{{"id": 1, "poster_path": "/p.jpg", "backdrop_path": "/b.jpg",
                "images": {{"logos": [{{"file_path": "/l.png", "iso_639_1": "en"}}]}}{extra}}}"#
        )
    }

    fn image(size: &str, name: &str) -> String {
        format!("https://image.tmdb.org/t/p/{size}/{name}")
    }

    fn title_of(details: &Details) -> Option<&str> {
        details.metadata.title.as_deref()
    }

    fn episode_kind(season: Option<u16>, episode: u16) -> MatchItemKind {
        MatchItemKind::Episode {
            show: ItemId(1),
            season,
            episode,
        }
    }

    #[allow(clippy::unnecessary_wraps)] // Stands where `FILM` and `SHOW` do.
    fn episode_id(episode: u16) -> Option<TmdbId> {
        Some(TmdbId::Episode {
            show: 1,
            season: 2,
            episode,
        })
    }

    #[test]
    fn an_nfo_id_is_asked_for_once() {
        let dir = TempDir::new().unwrap();
        let cache = DiskCache::open(dir.path(), 1024 * 1024).unwrap();
        let http = FakeHttpClient::new();
        ok(&http, full(r#", "title": "Remote""#));
        let tmdb = TmdbClient::new(&http, keys()).with_cache(&cache);
        let fanart = FanartClient::new(&http, keys());
        let catalogue = Catalogue::new(&tmdb, &fanart);
        let nfo = "<movie><title>Local</title><year>1994</year><uniqueid type=\"tmdb\">1</uniqueid></movie>";
        let stop = Interrupt::new();
        let found = catalogue.hint(nfo.as_bytes(), SearchKind::Film, &stop);
        assert_eq!(
            found,
            Ok(NfoHint {
                key: Some(ItemKey::movie(1)),
                title: Some("Local".to_owned()),
                year: Some(1994),
            })
        );
        let joined = catalogue.details(&request(MatchItemKind::Film, FILM, Some(nfo)), &stop);
        assert_eq!(title_of(&joined.unwrap()), Some("Local"));
        assert_eq!(asked(&http), ["tmdb/movie/1"]);
    }

    #[test]
    fn an_nfo_id_that_answers_404_goes_on_to_the_other_ids() {
        let http = FakeHttpClient::new();
        status(&http, 404);
        ok(
            &http,
            br#"{"movie_results": [{"id": 9}], "tv_results": [{"id": 8}]}"#.as_slice(),
        );
        let nfo = "<movie><title>Local</title><uniqueid type=\"tmdb\">1</uniqueid><uniqueid type=\"imdb\">tt5</uniqueid></movie>";
        assert_eq!(
            hint(&http, nfo, SearchKind::Film).unwrap().key,
            Some(ItemKey::movie(9))
        );
        assert_eq!(asked(&http), ["tmdb/movie/1", "tmdb/find/tt5"]);

        // A show is found by the id of TheTVDB too.
        let http = FakeHttpClient::new();
        status(&http, 404);
        ok(&http, br#"{"tv_results": [{"id": 8}]}"#.as_slice());
        let nfo = "<tvshow><uniqueid type=\"tmdb\">1</uniqueid><uniqueid type=\"tvdb\">5</uniqueid></tvshow>";
        assert_eq!(
            hint(&http, nfo, SearchKind::Show).unwrap().key,
            Some(ItemKey::show(8))
        );
        assert_eq!(asked(&http), ["tmdb/tv/1", "tmdb/find/5"]);
    }

    #[test]
    fn an_nfo_id_of_a_show_gives_its_match() {
        let http = FakeHttpClient::new();
        ok(&http, br#"{"id": 1}"#.as_slice());
        let nfo = "<tvshow><uniqueid type=\"tmdb\">1</uniqueid></tvshow>";
        assert_eq!(
            hint(&http, nfo, SearchKind::Show).unwrap().key,
            Some(ItemKey::show(1))
        );
        assert_eq!(asked(&http), ["tmdb/tv/1"]);
        // Also a show waits when TMDB is away.
        let http = FakeHttpClient::new();
        http.push(Err(NetError::Offline));
        assert_eq!(
            hint(&http, nfo, SearchKind::Show),
            Err(SearchError::Unavailable)
        );
    }

    #[test]
    fn the_file_that_gave_the_match_by_its_imdb_id_is_used_for_the_details() {
        // TMDB no longer has the id of the file, so that `/find` with its IMDb id gives the match.
        for dead in [
            "<uniqueid type=\"tmdb\">9</uniqueid>",
            "<uniqueid type=\"tmdb\">0</uniqueid>",
        ] {
            let nfo = format!(
                "<movie><title>Local</title>{dead}<uniqueid type=\"imdb\">tt5</uniqueid></movie>"
            );
            let http = FakeHttpClient::new();
            if dead.contains('9') {
                status(&http, 404);
            }
            ok(&http, br#"{"movie_results": [{"id": 1}]}"#.as_slice());
            let key = hint(&http, &nfo, SearchKind::Film).unwrap().key;
            assert_eq!(key, Some(ItemKey::movie(1)), "{dead}");
            ok(&http, full(PROVIDER_IDS));
            let found = details(&http, &request(MatchItemKind::Film, FILM, Some(&nfo)));
            assert_eq!(found.metadata.title.as_deref(), Some("Local"), "{dead}");
        }
    }

    #[test]
    fn an_answer_with_an_odd_value_still_gives_the_match() {
        let film = [
            r#""genres": [{"name": null}]"#,
            r#""images": {"posters": [{"file_path": null}]}"#,
            r#""runtime": 90.5"#,
            r#""runtime": -1"#,
            r#""external_ids": {"tvdb_id": ""}"#,
        ]
        .map(|odd| (SearchKind::Film, odd));
        let show = [
            r#""genres": [{"name": null}]"#,
            r#""external_ids": {"tvdb_id": ""}"#,
        ]
        .map(|odd| (SearchKind::Show, odd));
        for (kind, odd) in film.into_iter().chain(show) {
            let (nfo_root, match_kind, id, key) = match kind {
                SearchKind::Film => ("movie", MatchItemKind::Film, FILM, ItemKey::movie(1)),
                SearchKind::Show => ("tvshow", MatchItemKind::Show, SHOW, ItemKey::show(1)),
            };
            let nfo = format!("<{nfo_root}><uniqueid type=\"tmdb\">1</uniqueid></{nfo_root}>");
            let body = format!(r#"{{"id": 1, {odd}}}"#);
            let http = FakeHttpClient::new();
            ok(&http, body.clone());
            assert_eq!(hint(&http, &nfo, kind).unwrap().key, Some(key), "{odd}");
            // The details keep the error: the answer cannot be read, so the part of the file is saved and the job
            // stays.
            let http = FakeHttpClient::new();
            ok(&http, body);
            let request = request(match_kind, id, None);
            let failed = with(&http, |catalogue| {
                catalogue.details(&request, &Interrupt::new())
            });
            assert!(failed.is_err(), "{odd}");
        }
    }

    #[test]
    fn a_dead_id_alone_leaves_the_title() {
        let http = FakeHttpClient::new();
        status(&http, 404);
        let nfo = "<tvshow><title>Local</title><premiered>2001-02-03</premiered><uniqueid type=\"tmdb\">1</uniqueid></tvshow>";
        assert_eq!(
            hint(&http, nfo, SearchKind::Show),
            Ok(NfoHint {
                key: None,
                title: Some("Local".to_owned()),
                year: Some(2001),
            })
        );
    }

    #[test]
    fn an_nfo_id_waits_when_tmdb_is_away() {
        let by_id = "<movie><uniqueid type=\"tmdb\">1</uniqueid></movie>";
        let by_imdb = "<movie><uniqueid type=\"imdb\">tt5</uniqueid></movie>";
        for nfo in [by_id, by_imdb] {
            let http = FakeHttpClient::new();
            http.push(Err(NetError::Offline));
            assert_eq!(
                hint(&http, nfo, SearchKind::Film),
                Err(SearchError::Unavailable)
            );
            let http = FakeHttpClient::new();
            status(&http, 500);
            assert_eq!(
                hint(&http, nfo, SearchKind::Film),
                Err(SearchError::Failed("provider returned http 500".to_owned()))
            );
        }
    }

    #[test]
    fn an_nfo_with_an_imdb_id_is_looked_up() {
        let http = FakeHttpClient::new();
        ok(&http, br#"{"movie_results": [{"id": 9}]}"#.as_slice());
        let nfo = "<movie><uniqueid type=\"imdb\">tt5</uniqueid></movie>";
        assert_eq!(
            hint(&http, nfo, SearchKind::Film),
            Ok(NfoHint {
                key: Some(ItemKey::movie(9)),
                title: None,
                year: None,
            })
        );
        assert_eq!(asked(&http), ["tmdb/find/tt5"]);
    }

    #[test]
    fn a_broken_nfo_says_nothing() {
        let http = FakeHttpClient::new();
        for nfo in ["<movie>", "https://example.test/title"] {
            assert_eq!(hint(&http, nfo, SearchKind::Film), Ok(NfoHint::default()));
            let joined = details(&http, &request(MatchItemKind::Film, None, Some(nfo)));
            assert_eq!(joined, Details::default());
        }
        assert!(http.requests().is_empty());
    }

    #[test]
    fn an_nfo_of_another_kind_is_not_used() {
        let http = FakeHttpClient::new();
        let film = "<movie><title>Film</title><uniqueid type=\"tmdb\">1</uniqueid></movie>";
        let show = "<tvshow><title>Show</title><uniqueid type=\"tmdb\">1</uniqueid></tvshow>";
        assert_eq!(hint(&http, film, SearchKind::Show), Ok(NfoHint::default()));
        assert_eq!(hint(&http, show, SearchKind::Film), Ok(NfoHint::default()));
        for (kind, nfo) in [
            (MatchItemKind::Show, film),
            (MatchItemKind::Film, show),
            (MatchItemKind::Other, show),
            (episode_kind(Some(1), 1), film),
        ] {
            let joined = details(&http, &request(kind, None, Some(nfo)));
            assert_eq!(joined, Details::default(), "{kind:?}");
        }
        assert!(http.requests().is_empty());
        // The first document of the kind is the one.
        let both = format!("{show}{film}<movie><title>Later</title></movie>");
        assert_eq!(hint_title(&both, SearchKind::Film).as_deref(), Some("Film"));
        let joined = details(&http, &request(MatchItemKind::Other, None, Some(&both)));
        assert_eq!(title_of(&joined), Some("Film"));
    }

    fn hint_title(nfo: &str, kind: SearchKind) -> Option<String> {
        let http = FakeHttpClient::new();
        status(&http, 404);
        hint(&http, nfo, kind).unwrap().title
    }

    #[test]
    fn the_nfo_wins_field_by_field() {
        let http = FakeHttpClient::new();
        ok(
            &http,
            full(
                r#", "title": "Remote", "overview": "Remote plot", "tagline": "Remote line",
            "release_date": "1995-01-02", "runtime": 100, "vote_average": 6.0, "genres": [{"name": "Drama"}],
            "external_ids": {"imdb_id": "tt9", "tvdb_id": 7},
            "release_dates": {"results": [{"iso_3166_1": "US", "release_dates": [{"certification": "R"}]}]},
            "credits": {"crew": [{"name": "Remote Director", "job": "Director"}]}"#,
            ),
        );
        let nfo = "<movie><title>Local</title><tagline>Local line</tagline><premiered>1994-11-05</premiered></movie>";
        let joined = details(&http, &request(MatchItemKind::Film, FILM, Some(nfo)));
        assert_eq!(
            joined.metadata,
            ItemMetadata {
                title: Some("Local".to_owned()),
                year: Some(1994),
                imdb: Some("tt9".to_owned()),
                tvdb: Some(7),
                released: Some("1994-11-05".to_owned()),
                overview: Some("Remote plot".to_owned()),
                tagline: Some("Local line".to_owned()),
                rating_tenths: Some(60),
                certification: Some("R".to_owned()),
                runtime_secs: Some(6000),
                credits: vec![Credit {
                    name: "Remote Director".to_owned(),
                    role: CreditRole::Director,
                    character: None,
                    photo_hash: None,
                }],
                genres: vec!["Drama".to_owned()],
                ..ItemMetadata::default()
            }
        );
        assert_eq!(joined.posters, [image("w780", "p.jpg")]);
        assert_eq!(joined.backdrops, [image("w1280", "b.jpg")]);
        assert_eq!(joined.logos, [image("original", "l.png")]);
        assert_eq!(joined.photos, [None]);
    }

    #[test]
    fn the_nfo_wins_field_by_field_for_a_show() {
        let http = FakeHttpClient::new();
        ok(
            &http,
            full(
                r#", "name": "Remote", "overview": "Remote plot", "first_air_date": "2001-02-03",
            "vote_average": 6.0, "genres": [{"name": "Drama"}],
            "external_ids": {"imdb_id": "tt9", "tvdb_id": 7},
            "content_ratings": {"results": [{"iso_3166_1": "US", "rating": "TV-14"}]}"#,
            ),
        );
        let nfo = "<tvshow><title>Local</title></tvshow>";
        let joined = details(&http, &request(MatchItemKind::Show, SHOW, Some(nfo)));
        assert_eq!(
            joined.metadata,
            ItemMetadata {
                title: Some("Local".to_owned()),
                year: Some(2001),
                imdb: Some("tt9".to_owned()),
                tvdb: Some(7),
                released: Some("2001-02-03".to_owned()),
                overview: Some("Remote plot".to_owned()),
                rating_tenths: Some(60),
                certification: Some("TV-14".to_owned()),
                genres: vec!["Drama".to_owned()],
                ..ItemMetadata::default()
            }
        );
        assert_eq!(joined.posters, [image("w780", "p.jpg")]);
        assert_eq!(asked(&http), ["tmdb/tv/1"]);
    }

    /// Every field of an NFO file that both films, shows and episodes read.
    const LOCAL: &str =
        "<title>Local</title><plot>Local plot</plot><premiered>1994-11-05</premiered>
        <rating>8.0</rating><director>Local Director</director>
        <uniqueid type=\"imdb\">tt5</uniqueid><uniqueid type=\"tvdb\">6</uniqueid>";

    /// What [`LOCAL`] gives, with `rest` for what only some kinds have.
    fn local(rest: ItemMetadata) -> ItemMetadata {
        ItemMetadata {
            title: Some("Local".to_owned()),
            year: Some(1994),
            imdb: Some("tt5".to_owned()),
            tvdb: Some(6),
            released: Some("1994-11-05".to_owned()),
            overview: Some("Local plot".to_owned()),
            rating_tenths: Some(80),
            credits: vec![Credit {
                name: "Local Director".to_owned(),
                role: CreditRole::Director,
                character: None,
                photo_hash: None,
            }],
            ..rest
        }
    }

    #[test]
    fn the_nfo_wins_over_every_field_of_tmdb() {
        // TMDB says something else in every field.
        let remote = r#", "title": "Remote", "name": "Remote", "overview": "Remote plot",
            "tagline": "Remote line", "release_date": "2001-02-03", "first_air_date": "2001-02-03",
            "runtime": 100, "vote_average": 6.0, "genres": [{"name": "Remote genre"}],
            "external_ids": {"imdb_id": "tt5", "tvdb_id": 7},
            "release_dates": {"results": [{"iso_3166_1": "US", "release_dates": [{"certification": "R"}]}]},
            "content_ratings": {"results": [{"iso_3166_1": "US", "rating": "R"}]}"#;
        let shared = "<genre>Local genre</genre><mpaa>PG</mpaa>";
        let found = |kind, id, nfo: String| {
            let http = FakeHttpClient::new();
            ok(&http, full(remote));
            details(&http, &request(kind, id, Some(&nfo))).metadata
        };
        let film = format!(
            "<movie>{LOCAL}{shared}<tagline>Local line</tagline><runtime>50</runtime></movie>"
        );
        assert_eq!(
            found(MatchItemKind::Film, FILM, film),
            local(ItemMetadata {
                tagline: Some("Local line".to_owned()),
                certification: Some("PG".to_owned()),
                runtime_secs: Some(3000),
                genres: vec!["Local genre".to_owned()],
                ..ItemMetadata::default()
            })
        );
        let show = format!("<tvshow>{LOCAL}{shared}</tvshow>");
        assert_eq!(
            found(MatchItemKind::Show, SHOW, show),
            local(ItemMetadata {
                certification: Some("PG".to_owned()),
                genres: vec!["Local genre".to_owned()],
                ..ItemMetadata::default()
            })
        );
        let episode = format!("<episodedetails>{LOCAL}<runtime>50</runtime></episodedetails>");
        let http = FakeHttpClient::new();
        ok(&http, SEASON);
        let request = request(episode_kind(Some(2), 3), episode_id(3), Some(&episode));
        assert_eq!(
            details(&http, &request).metadata,
            local(ItemMetadata {
                runtime_secs: Some(3000),
                ..ItemMetadata::default()
            })
        );
    }

    /// The title that comes out when the NFO file with `ids` meets a film or show with the ids of `provider`.
    fn joined_title(kind: MatchItemKind, ids: &str, provider: &str, chosen: bool) -> String {
        let (id, root) = match kind {
            MatchItemKind::Show => (SHOW, "tvshow"),
            _ => (FILM, "movie"),
        };
        let http = FakeHttpClient::new();
        ok(
            &http,
            full(&format!(
                r#", "title": "Remote", "name": "Remote"{provider}"#
            )),
        );
        let nfo = format!("<{root}><title>Local</title>{ids}</{root}>");
        let request = DetailsRequest {
            chosen,
            ..request(kind, id, Some(&nfo))
        };
        title_of(&details(&http, &request)).unwrap().to_owned()
    }

    fn unique(kind: &str, value: &str) -> String {
        format!("<uniqueid type=\"{kind}\">{value}</uniqueid>")
    }

    const PROVIDER_IDS: &str = r#", "external_ids": {"imdb_id": "tt5", "tvdb_id": 6}"#;

    #[test]
    fn an_nfo_of_another_title_is_not_used() {
        for kind in [MatchItemKind::Film, MatchItemKind::Show] {
            for chosen in [false, true] {
                let other = unique("tmdb", "2");
                assert_eq!(joined_title(kind, &other, "", chosen), "Remote");
                let same = unique("tmdb", "1");
                assert_eq!(joined_title(kind, &same, "", chosen), "Local");
                // The TMDB id decides, whatever the others say.
                let same = unique("tmdb", "1") + &unique("imdb", "tt7");
                assert_eq!(joined_title(kind, &same, PROVIDER_IDS, chosen), "Local");
                // But the same IMDb id says that it is the same title; that of TheTVDB does not.
                let same = unique("tmdb", "2") + &unique("imdb", "TT5");
                assert_eq!(joined_title(kind, &same, PROVIDER_IDS, chosen), "Local");
                let other = unique("tmdb", "2") + &unique("imdb", "tt7");
                assert_eq!(joined_title(kind, &other, PROVIDER_IDS, chosen), "Remote");
                let other = unique("tmdb", "2") + &unique("tvdb", "6");
                assert_eq!(joined_title(kind, &other, PROVIDER_IDS, chosen), "Remote");
            }
        }
    }

    #[test]
    fn an_nfo_with_only_an_imdb_id_does_not_override_a_choice() {
        for chosen in [false, true] {
            let title = |ids: &str| joined_title(MatchItemKind::Film, ids, PROVIDER_IDS, chosen);
            assert_eq!(title(&unique("imdb", "tt7")), "Remote");
            assert_eq!(title(&unique("imdb", "TT5")), "Local");
            assert_eq!(title(&unique("tvdb", "7")), "Remote");
            assert_eq!(title(&unique("tvdb", "6")), "Local");
            // The IMDb id comes before that of TheTVDB.
            let ids = unique("imdb", "tt5") + &unique("tvdb", "7");
            assert_eq!(title(&ids), "Local");
            let ids = unique("imdb", "tt7") + &unique("tvdb", "6");
            assert_eq!(title(&ids), "Remote");
        }
        // With no id on one side there is nothing to compare.
        let title = |ids: &str, chosen| joined_title(MatchItemKind::Film, ids, "", chosen);
        assert_eq!(title(&unique("imdb", "tt7"), true), "Remote");
        assert_eq!(title(&unique("imdb", "tt7"), false), "Local");
        assert_eq!(title(&unique("tvdb", "7"), true), "Remote");
    }

    #[test]
    fn offline_it_does_not_either() {
        let http = FakeHttpClient::new();
        let title = |ids: &str, chosen| {
            let nfo = format!("<movie><title>Local</title>{ids}</movie>");
            let request = DetailsRequest {
                chosen,
                local_only: true,
                ..request(MatchItemKind::Film, FILM, Some(&nfo))
            };
            title_of(&details(&http, &request)).map(str::to_owned)
        };
        let local = Some("Local".to_owned());
        assert_eq!(title(&unique("imdb", "tt5"), true), None);
        assert_eq!(title(&unique("imdb", "tt5"), false), local);
        assert_eq!(title("", true), None);
        assert_eq!(title("", false), local);
        assert_eq!(title(&unique("tmdb", "1"), true), local);
        assert_eq!(title(&unique("tmdb", "2"), false), None);
        assert!(http.requests().is_empty());
    }

    #[test]
    fn an_nfo_without_ids_does_not_override_a_choice() {
        for kind in [MatchItemKind::Film, MatchItemKind::Show] {
            assert_eq!(joined_title(kind, "", PROVIDER_IDS, true), "Remote");
            assert_eq!(joined_title(kind, "", PROVIDER_IDS, false), "Local");
        }
    }

    #[test]
    fn a_kept_title_uses_its_nfo() {
        let http = FakeHttpClient::new();
        let ids = unique("tmdb", "2");
        for (kind, root) in [
            (MatchItemKind::Film, "movie"),
            (MatchItemKind::Show, "tvshow"),
            (MatchItemKind::Other, "movie"),
        ] {
            let nfo = format!("<{root}><title>Local</title><plot>Text</plot>{ids}</{root}>");
            let request = DetailsRequest {
                chosen: true,
                ..request(kind, None, Some(&nfo))
            };
            let joined = details(&http, &request);
            assert_eq!(title_of(&joined), Some("Local"));
            assert_eq!(joined.metadata.overview.as_deref(), Some("Text"));
        }
        assert!(http.requests().is_empty());
    }

    #[test]
    fn local_only_asks_nobody() {
        let http = FakeHttpClient::new();
        for (kind, id) in [
            (MatchItemKind::Film, FILM),
            (MatchItemKind::Show, SHOW),
            (MatchItemKind::Other, FILM),
            (episode_kind(Some(2), 3), episode_id(3)),
        ] {
            let request = DetailsRequest {
                local_only: true,
                ..request(kind, id, None)
            };
            assert_eq!(details(&http, &request), Details::default());
        }
        assert!(http.requests().is_empty());
    }

    #[test]
    fn without_an_id_nobody_is_asked() {
        let http = FakeHttpClient::new();
        // Also with an id of another kind than the item.
        for (kind, id) in [
            (MatchItemKind::Film, None),
            (MatchItemKind::Film, SHOW),
            (MatchItemKind::Film, episode_id(3)),
            (MatchItemKind::Show, None),
            (MatchItemKind::Show, FILM),
            (MatchItemKind::Other, SHOW),
            (episode_kind(Some(2), 3), None),
            (episode_kind(Some(2), 3), SHOW),
        ] {
            assert_eq!(details(&http, &request(kind, id, None)), Details::default());
        }
        assert!(http.requests().is_empty());
        // Another video can have the match of a film.
        ok(&http, full(r#", "title": "Remote""#));
        let joined = details(&http, &request(MatchItemKind::Other, FILM, None));
        assert_eq!(title_of(&joined), Some("Remote"));
    }

    const SEASON: &[u8] = br#"{"episodes": [
        {"id": 14, "episode_number": 4, "season_number": 2, "name": "Fourth", "still_path": "/s4.jpg"},
        {"id": 13, "episode_number": 3, "season_number": 2, "name": "Third", "overview": "Remote plot",
         "air_date": "2001-02-03", "runtime": 40, "vote_average": 7.0, "still_path": "/s3.jpg",
         "crew": [{"name": "Remote Director", "job": "Director"}]}
    ]}"#;

    #[test]
    fn an_episode_comes_from_its_season() {
        let dir = TempDir::new().unwrap();
        let cache = DiskCache::open(dir.path(), 1024 * 1024).unwrap();
        let http = FakeHttpClient::new();
        ok(&http, SEASON);
        let tmdb = TmdbClient::new(&http, keys()).with_cache(&cache);
        let fanart = FanartClient::new(&http, keys());
        let catalogue = Catalogue::new(&tmdb, &fanart);
        let stop = Interrupt::new();
        // The numbers of the key count, not those of the file name.
        let third = catalogue
            .details(
                &request(episode_kind(Some(1), 9), episode_id(3), None),
                &stop,
            )
            .unwrap();
        assert_eq!(
            third.metadata,
            ItemMetadata {
                title: Some("Third".to_owned()),
                year: Some(2001),
                released: Some("2001-02-03".to_owned()),
                overview: Some("Remote plot".to_owned()),
                rating_tenths: Some(70),
                runtime_secs: Some(2400),
                credits: vec![Credit {
                    name: "Remote Director".to_owned(),
                    role: CreditRole::Director,
                    character: None,
                    photo_hash: None,
                }],
                ..ItemMetadata::default()
            }
        );
        assert_eq!(
            third.backdrops,
            [image("w780", "s3.jpg"), image("original", "s3.jpg")]
        );
        assert!(third.posters.is_empty() && third.logos.is_empty());
        let fourth = catalogue
            .details(
                &request(episode_kind(Some(2), 4), episode_id(4), None),
                &stop,
            )
            .unwrap();
        assert_eq!(title_of(&fourth), Some("Fourth"));
        let fifth = catalogue
            .details(
                &request(episode_kind(Some(2), 5), episode_id(5), None),
                &stop,
            )
            .unwrap();
        assert_eq!(fifth, Details::default());
        assert_eq!(asked(&http), ["tmdb/tv/1/season/2"]);
    }

    #[test]
    fn a_double_episode_takes_its_own_document() {
        let document = |season: u16, episode: u16, title: &str| {
            format!(
                "<episodedetails><title>{title}</title><season>{season}</season><episode>{episode}</episode></episodedetails>"
            )
        };
        let two =
            document(2, 4, "Fourth") + &document(1, 3, "Other season") + &document(2, 3, "Third");
        let http = FakeHttpClient::new();
        let title = |nfo: &str, season, episode| {
            let request = request(episode_kind(season, episode), None, Some(nfo));
            title_of(&details(&http, &request)).map(str::to_owned)
        };
        assert_eq!(title(&two, Some(2), 3).as_deref(), Some("Third"));
        assert_eq!(title(&two, Some(2), 4).as_deref(), Some("Fourth"));
        assert_eq!(title(&two, Some(1), 3).as_deref(), Some("Other season"));
        // A file name without a season goes by the number.
        assert_eq!(title(&two, None, 4).as_deref(), Some("Fourth"));
        assert_eq!(title(&two, Some(2), 5), None);
        // The only one there is serves, whatever its numbers; a film beside it does not count.
        let one = document(7, 7, "Only") + "<movie/>";
        assert_eq!(title(&one, Some(2), 3).as_deref(), Some("Only"));
    }

    #[test]
    fn an_episode_keeps_only_its_crew() {
        let nfo = "<episodedetails><actor><name>Guest</name></actor><aired>2001-02-03</aired>\
            <uniqueid type=\"imdb\">tt3</uniqueid><uniqueid type=\"tvdb\">4</uniqueid></episodedetails>";
        let http = FakeHttpClient::new();
        ok(&http, SEASON);
        // The guests of the NFO file do not push the crew of TMDB away.
        let request = request(episode_kind(Some(2), 3), episode_id(3), Some(nfo));
        let joined = details(&http, &request);
        let names: Vec<_> = joined
            .metadata
            .credits
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(names, ["Remote Director"]);
        assert_eq!(joined.metadata.released.as_deref(), Some("2001-02-03"));
        // The ids in the file of an episode are those of the episode, and are kept.
        assert_eq!(joined.metadata.imdb.as_deref(), Some("tt3"));
        assert_eq!(joined.metadata.tvdb, Some(4));
    }

    #[test]
    fn a_deleted_title_has_no_details() {
        for (kind, id) in [
            (MatchItemKind::Film, FILM),
            (MatchItemKind::Show, SHOW),
            (episode_kind(Some(2), 3), episode_id(3)),
        ] {
            let http = FakeHttpClient::new();
            status(&http, 404);
            assert_eq!(details(&http, &request(kind, id, None)), Details::default());
            assert_eq!(http.requests().len(), 1);
        }
        let http = FakeHttpClient::new();
        status(&http, 404);
        let nfo = "<movie><title>Local</title></movie>";
        let joined = details(&http, &request(MatchItemKind::Film, FILM, Some(nfo)));
        assert_eq!(title_of(&joined), Some("Local"));
    }

    const PICTURES: &[u8] = br#"{
        "hdmovielogo": [{"url": "https://assets.fanart.tv/logo.png", "lang": "en", "likes": "1"}],
        "hdtvlogo": [{"url": "https://assets.fanart.tv/logo.png", "lang": "en", "likes": "1"}],
        "movieposter": [
            {"url": "https://assets.fanart.tv/poster-few.jpg", "lang": "en", "likes": "1"},
            {"url": "https://assets.fanart.tv/poster-many.jpg", "lang": "en", "likes": "9"}
        ],
        "tvposter": [{"url": "https://assets.fanart.tv/poster-many.jpg", "lang": "en", "likes": "9"}]
    }"#;

    #[test]
    fn fanart_is_asked_only_for_what_is_missing() {
        let complete = full(r#", "external_ids": {"tvdb_id": 6}"#);
        let poster = r#""poster_path": "/p.jpg""#;
        let backdrop = r#""backdrop_path": "/b.jpg""#;
        let logo = r#""images": {"logos": [{"file_path": "/l.png", "iso_639_1": "en"}]}"#;
        let foreign = r#""images": {"logos": [{"file_path": "/l.png", "iso_639_1": "fr"}]}"#;
        // A picture without a language does not do for one in the wanted language.
        let unlabelled = r#""images": {"logos": [{"file_path": "/l.png", "iso_639_1": null}]}"#;
        let body = |members: &[&str]| {
            format!(
                r#"{{"id": 1, "external_ids": {{"tvdb_id": 6}}, {}}}"#,
                members.join(", ")
            )
        };
        for (answer, missing) in [
            (complete, false),
            (body(&[backdrop, logo]), true),
            (body(&[poster, logo]), true),
            (body(&[poster, backdrop]), true),
            (body(&[poster, backdrop, foreign]), true),
            (body(&[poster, backdrop, unlabelled]), true),
        ] {
            for (kind, id, paths) in [
                (
                    MatchItemKind::Film,
                    FILM,
                    ["tmdb/movie/1", "fanart/movies/1"],
                ),
                (MatchItemKind::Show, SHOW, ["tmdb/tv/1", "fanart/tv/6"]),
            ] {
                let http = FakeHttpClient::new();
                ok(&http, answer.clone());
                ok(&http, PICTURES);
                let joined = details(&http, &request(kind, id, None));
                assert_eq!(asked(&http), paths[..=usize::from(missing)], "{answer}");
                let fanart = joined
                    .logos
                    .contains(&"https://assets.fanart.tv/logo.png".to_owned());
                assert_eq!(fanart, missing);
            }
        }
        // Without an id of TheTVDB there is nothing to ask about a show.
        let http = FakeHttpClient::new();
        ok(&http, br#"{"id": 1}"#.as_slice());
        details(&http, &request(MatchItemKind::Show, SHOW, None));
        assert_eq!(asked(&http), ["tmdb/tv/1"]);
    }

    #[test]
    fn the_language_of_the_client_decides_about_the_pictures() {
        // TMDB chose `p.jpg` and `b.jpg` for the language of the request. The English pictures stand first in the
        // list, so that only the language puts the French ones before them.
        let answer = br#"{"id": 1, "poster_path": "/p.jpg", "backdrop_path": "/b.jpg",
            "external_ids": {"tvdb_id": 6},
            "images": {
                "posters": [{"file_path": "/en.jpg", "iso_639_1": "en"}],
                "logos": [
                    {"file_path": "/en.png", "iso_639_1": "en"},
                    {"file_path": "/fr.png", "iso_639_1": "fr"}
                ]
            }}"#;
        for (kind, id, path) in [
            (MatchItemKind::Film, FILM, "tmdb/movie/1"),
            (MatchItemKind::Show, SHOW, "tmdb/tv/1"),
        ] {
            let http = FakeHttpClient::new();
            ok(&http, answer.as_slice());
            let tmdb = TmdbClient::new(&http, keys()).with_language("fr-FR");
            let fanart = FanartClient::new(&http, keys());
            let joined = Catalogue::new(&tmdb, &fanart)
                .details(&request(kind, id, None), &Interrupt::new())
                .unwrap();
            // Nothing is missing in French, so Fanart.tv is not asked.
            assert_eq!(asked(&http), [path]);
            assert_eq!(
                joined.logos,
                [image("original", "fr.png"), image("original", "en.png")]
            );
            assert_eq!(
                joined.posters,
                [image("w780", "p.jpg"), image("w780", "en.jpg")]
            );
        }
    }

    #[test]
    fn a_failure_of_fanart_does_not_matter() {
        for answer in [500, 404] {
            let http = FakeHttpClient::new();
            ok(&http, br#"{"id": 1, "title": "Remote"}"#.as_slice());
            status(&http, answer);
            let joined = details(&http, &request(MatchItemKind::Film, FILM, None));
            assert_eq!(title_of(&joined), Some("Remote"));
        }
        let http = FakeHttpClient::new();
        ok(&http, br#"{"id": 1, "title": "Remote"}"#.as_slice());
        let tmdb = TmdbClient::new(&http, keys());
        let fanart = FanartClient::new(&http, ApiKeys::default());
        let joined = Catalogue::new(&tmdb, &fanart)
            .details(&request(MatchItemKind::Film, FILM, None), &Interrupt::new())
            .unwrap();
        assert_eq!(title_of(&joined), Some("Remote"));
    }

    #[test]
    fn tmdb_first_then_fanart() {
        let http = FakeHttpClient::new();
        ok(
            &http,
            br#"{"id": 1, "poster_path": "/z.jpg",
            "images": {"posters": [
                {"file_path": "/y.jpg", "iso_639_1": "en"},
                {"file_path": "/none.jpg"},
                {"file_path": "/a.jpg", "iso_639_1": "en"}
            ]}}"#
                .as_slice(),
        );
        ok(&http, PICTURES);
        let joined = details(&http, &request(MatchItemKind::Film, FILM, None));
        assert_eq!(
            joined.posters,
            [
                image("w780", "z.jpg"),
                image("w780", "y.jpg"),
                image("w780", "a.jpg"),
                "https://assets.fanart.tv/poster-many.jpg".to_owned(),
                "https://assets.fanart.tv/poster-few.jpg".to_owned(),
                image("w780", "none.jpg"),
            ]
        );
    }

    #[test]
    fn credits_are_limited_and_ordered() {
        let crew = |job: &str, names: std::ops::Range<u32>| {
            names
                .map(|n| {
                    format!(
                        r#"{{"name": "{job} {n}", "job": "{job}", "profile_path": "/{n}.jpg"}}"#
                    )
                })
                .collect::<Vec<_>>()
        };
        // The same person twice as a writer, and once as a director too.
        let mut crew_list = crew("Editor", 0..3);
        crew_list.extend(crew("Original Music Composer", 0..3));
        crew_list.push(r#"{"name": "Twice", "job": "Writer"}"#.to_owned());
        crew_list.push(r#"{"name": "Twice", "job": "Story"}"#.to_owned());
        crew_list.extend(crew("Writer", 0..3));
        crew_list.push(r#"{"name": "Twice", "job": "Director"}"#.to_owned());
        crew_list.extend(crew("Director", 0..2));
        let cast: Vec<_> = (0..16)
            .rev()
            .map(|n| format!(r#"{{"name": "Cast {n}", "character": "Role {n}"}}"#))
            .collect();
        let extra = format!(
            r#", "credits": {{"crew": [{}], "cast": [{}]}}"#,
            crew_list.join(","),
            cast.join(",")
        );
        let http = FakeHttpClient::new();
        ok(&http, full(&extra));
        let joined = details(&http, &request(MatchItemKind::Film, FILM, None));
        let credits: Vec<_> = joined
            .metadata
            .credits
            .iter()
            .map(|c| (c.role, c.name.as_str()))
            .collect();
        let mut expected: Vec<(CreditRole, String)> = (1..16)
            .rev()
            .map(|n| (CreditRole::Cast, format!("Cast {n}")))
            .collect();
        for (role, name) in [
            (CreditRole::Director, "Twice"),
            (CreditRole::Director, "Director 0"),
            (CreditRole::Writer, "Twice"),
            (CreditRole::Writer, "Writer 0"),
            (CreditRole::Writer, "Writer 1"),
            (CreditRole::Music, "Original Music Composer 0"),
            (CreditRole::Music, "Original Music Composer 1"),
            (CreditRole::Editor, "Editor 0"),
            (CreditRole::Editor, "Editor 1"),
        ] {
            expected.push((role, name.to_owned()));
        }
        let expected: Vec<_> = expected.iter().map(|(r, n)| (*r, n.as_str())).collect();
        assert_eq!(credits, expected);
        assert_eq!(
            joined.metadata.credits[0].character.as_deref(),
            Some("Role 15")
        );
        // Each photo stands where its credit does.
        assert_eq!(joined.photos.len(), credits.len());
        assert_eq!(joined.photos[0], None);
        assert_eq!(joined.photos[16], Some(image("w185", "0.jpg")));
        assert_eq!(joined.photos[19], Some(image("w185", "1.jpg")));
    }

    const PEOPLE: &str = r#", "title": "Remote", "name": "Remote",
        "external_ids": {"tvdb_id": 6},
        "created_by": [{"name": "Cleo Creator", "profile_path": "/creator.jpg"}],
        "credits": {
            "crew": [
                {"name": "Dee Director", "job": "Director", "profile_path": "/director.jpg"},
                {"name": "Wim Writer", "job": "Writer", "profile_path": "/writer.jpg"},
                {"name": "Cy Composer", "job": "Music"},
                {"name": "Ed Editor", "job": "Editor"}
            ],
            "cast": [
                {"name": "Ann Actor", "character": "Remote Ann", "profile_path": "/ann.jpg"},
                {"name": "Émile Actor", "character": "Remote Emile", "profile_path": "/emile.jpg"}
            ]
        }"#;

    /// The role, name, character and photo of each person who is shown.
    fn people(details: &Details) -> Vec<(CreditRole, &str, Option<&str>, Option<String>)> {
        assert_eq!(details.photos.len(), details.metadata.credits.len());
        details
            .metadata
            .credits
            .iter()
            .zip(&details.photos)
            .map(|(credit, photo)| {
                let file = photo
                    .as_ref()
                    .map(|address| address.replace("https://image.tmdb.org/t/p/w185/", ""));
                (
                    credit.role,
                    credit.name.as_str(),
                    credit.character.as_deref(),
                    file,
                )
            })
            .collect()
    }

    // The photo of the cases that have one, to stand beside `None`.
    #[allow(clippy::unnecessary_wraps)]
    fn photo(name: &str) -> Option<String> {
        Some(format!("{name}.jpg"))
    }

    fn actor(name: &str, role: &str) -> String {
        format!("<actor><name>{name}</name><role>{role}</role></actor>")
    }

    /// What comes out when an NFO file with `credits` meets TMDB's [`PEOPLE`].
    fn joined_people(kind: MatchItemKind, credits: &str) -> Details {
        let (id, root) = match kind {
            MatchItemKind::Show => (SHOW, "tvshow"),
            _ => (FILM, "movie"),
        };
        let http = FakeHttpClient::new();
        ok(&http, full(PEOPLE));
        let nfo = format!("<{root}>{credits}</{root}>");
        details(&http, &request(kind, id, Some(&nfo)))
    }

    #[test]
    fn each_role_comes_from_the_file_when_it_names_anyone_in_it() {
        // Actors only: TMDB keeps everyone else, and the file's order of the cast counts.
        let actors = actor("Émile Actor", "") + &actor("Ann Actor", "Own Ann");
        let found = joined_people(MatchItemKind::Film, &actors);
        assert_eq!(
            people(&found),
            [
                (
                    CreditRole::Cast,
                    "Émile Actor",
                    Some("Remote Emile"),
                    photo("emile")
                ),
                (CreditRole::Cast, "Ann Actor", Some("Own Ann"), photo("ann")),
                (
                    CreditRole::Director,
                    "Dee Director",
                    None,
                    photo("director")
                ),
                (CreditRole::Writer, "Wim Writer", None, photo("writer")),
                (CreditRole::Music, "Cy Composer", None, None),
                (CreditRole::Editor, "Ed Editor", None, None),
            ]
        );
        // A director and a writer of the file push TMDB's out of their roles only.
        let found = joined_people(
            MatchItemKind::Film,
            "<director>Own Director</director><credits>Own Writer</credits>",
        );
        let names: Vec<_> = people(&found).iter().map(|p| (p.0, p.1)).collect();
        assert_eq!(
            names,
            [
                (CreditRole::Cast, "Ann Actor"),
                (CreditRole::Cast, "Émile Actor"),
                (CreditRole::Director, "Own Director"),
                (CreditRole::Writer, "Own Writer"),
                (CreditRole::Music, "Cy Composer"),
                (CreditRole::Editor, "Ed Editor"),
            ]
        );
        assert_eq!(found.photos[2..4], [None, None]);
    }

    #[test]
    fn a_person_of_the_file_takes_the_photo_of_the_same_person_only() {
        // Another letter case is the same name. Another role or another name is another person.
        let credits = actor("éMILE ACTOR", "")
            + &actor("Dee Director", "")
            + &actor("Ann Actress", "")
            + "<director>dee director</director>";
        let found = joined_people(MatchItemKind::Film, &credits);
        assert_eq!(
            people(&found)[..4],
            [
                (
                    CreditRole::Cast,
                    "éMILE ACTOR",
                    Some("Remote Emile"),
                    photo("emile")
                ),
                (CreditRole::Cast, "Dee Director", None, None),
                (CreditRole::Cast, "Ann Actress", None, None),
                (
                    CreditRole::Director,
                    "dee director",
                    None,
                    photo("director")
                ),
            ]
        );
    }

    #[test]
    fn photos_stay_beside_their_people_after_the_limits() {
        let actors: String = (0..15)
            .map(|number| actor(&format!("Extra {number}"), ""))
            .collect::<Vec<_>>()
            .concat();
        // The last of the fifteen and one too many are both known to TMDB.
        let credits = actors.replace("Extra 14", "Ann Actor") + &actor("Émile Actor", "");
        let found = joined_people(MatchItemKind::Film, &credits);
        let found = people(&found);
        assert_eq!(found.len(), 19);
        assert_eq!(
            found[14],
            (
                CreditRole::Cast,
                "Ann Actor",
                Some("Remote Ann"),
                photo("ann")
            )
        );
        assert_eq!(
            found[15],
            (
                CreditRole::Director,
                "Dee Director",
                None,
                photo("director")
            )
        );
    }

    #[test]
    fn people_of_one_side_alone_are_kept() {
        // A file that names nobody, and no file at all.
        let without = joined_people(MatchItemKind::Film, "<title>Local</title>");
        let http = FakeHttpClient::new();
        ok(&http, full(PEOPLE));
        let no_file = details(&http, &request(MatchItemKind::Film, FILM, None));
        assert_eq!(people(&without), people(&no_file));
        assert_eq!(people(&without).len(), 6);
        // No answer of TMDB.
        let http = FakeHttpClient::new();
        status(&http, 404);
        let nfo = format!("<movie>{}</movie>", actor("Ann Actor", "Own Ann"));
        let alone = details(&http, &request(MatchItemKind::Film, FILM, Some(&nfo)));
        assert_eq!(
            people(&alone),
            [(CreditRole::Cast, "Ann Actor", Some("Own Ann"), None)]
        );
    }

    #[test]
    fn a_show_joins_its_people_the_same_way() {
        let found = joined_people(
            MatchItemKind::Show,
            &(actor("ann actor", "") + "<director>Own Director</director>"),
        );
        assert_eq!(
            people(&found),
            [
                (
                    CreditRole::Cast,
                    "ann actor",
                    Some("Remote Ann"),
                    photo("ann")
                ),
                (CreditRole::Director, "Own Director", None, None),
                // The file names no writer, so the creator stays first.
                (CreditRole::Writer, "Cleo Creator", None, photo("creator")),
                (CreditRole::Writer, "Wim Writer", None, photo("writer")),
                (CreditRole::Music, "Cy Composer", None, None),
                (CreditRole::Editor, "Ed Editor", None, None),
            ]
        );
    }

    #[test]
    fn an_episode_joins_its_crew_by_role() {
        let nfo = "<episodedetails><credits>Own Writer</credits></episodedetails>";
        let http = FakeHttpClient::new();
        ok(&http, SEASON);
        let request = request(episode_kind(Some(2), 3), episode_id(3), Some(nfo));
        let found = details(&http, &request);
        assert_eq!(
            people(&found),
            [
                (CreditRole::Director, "Remote Director", None, None),
                (CreditRole::Writer, "Own Writer", None, None),
            ]
        );
    }

    #[test]
    fn a_name_is_shown_once_in_a_role_however_it_is_written() {
        let person = |name: &str, role| PersonCredit {
            name: name.to_owned(),
            role,
            character: None,
            photo: None,
        };
        let credits = [
            person("Ann Lee", CreditRole::Cast),
            person("ann lee", CreditRole::Cast),
            person(" ANN LEE ", CreditRole::Cast),
            person("Émile", CreditRole::Cast),
            person("émile", CreditRole::Cast),
            person("ann lee", CreditRole::Director),
        ];
        let names: Vec<_> = shown(&credits)
            .iter()
            .map(|credit| (credit.role, credit.name.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                (CreditRole::Cast, "Ann Lee"),
                (CreditRole::Cast, "Émile"),
                (CreditRole::Director, "ann lee"),
            ]
        );
    }

    #[test]
    fn each_failure_has_its_kind() {
        for (kind, id) in [
            (MatchItemKind::Film, FILM),
            (MatchItemKind::Show, SHOW),
            (episode_kind(Some(2), 3), episode_id(3)),
        ] {
            let fail = |answer| {
                let http = FakeHttpClient::new();
                http.push(answer);
                with(&http, |catalogue| {
                    catalogue.details(&request(kind, id, None), &Interrupt::new())
                })
            };
            let response = |status| {
                Ok(HttpResponse {
                    status,
                    headers: Vec::new(),
                    body: Vec::new(),
                    final_url: "https://example.test/answer".to_owned(),
                })
            };
            assert_eq!(fail(Err(NetError::Offline)), Err(SearchError::Unavailable));
            assert_eq!(fail(response(429)), Err(SearchError::RateLimited));
            assert_eq!(
                fail(response(401)),
                Err(SearchError::Failed("provider returned http 401".to_owned()))
            );
            assert_eq!(
                fail(Err(NetError::Timeout)),
                Err(SearchError::Failed("request timed out".to_owned()))
            );
            assert_eq!(
                fail(Err(NetError::Interrupted)),
                Err(SearchError::Interrupted)
            );
        }
    }

    #[test]
    fn an_interrupt_stops_every_request() {
        let stop = Interrupt::new();
        stop.trigger();
        let http = FakeHttpClient::new();
        with(&http, |catalogue| {
            for nfo in [
                "<movie><uniqueid type=\"tmdb\">1</uniqueid></movie>",
                "<movie><uniqueid type=\"imdb\">tt5</uniqueid></movie>",
            ] {
                assert_eq!(
                    catalogue.hint(nfo.as_bytes(), SearchKind::Film, &stop),
                    Err(SearchError::Interrupted)
                );
            }
            for (kind, id) in [
                (MatchItemKind::Film, FILM),
                (MatchItemKind::Show, SHOW),
                (episode_kind(Some(2), 3), episode_id(3)),
            ] {
                assert_eq!(
                    catalogue.details(&request(kind, id, None), &stop),
                    Err(SearchError::Interrupted)
                );
            }
        });
        // An interrupt while Fanart.tv is asked stops the whole.
        for (kind, id) in [(MatchItemKind::Film, FILM), (MatchItemKind::Show, SHOW)] {
            let http = FakeHttpClient::new();
            ok(
                &http,
                br#"{"id": 1, "external_ids": {"tvdb_id": 6}}"#.as_slice(),
            );
            http.push(Err(NetError::Interrupted));
            let joined = with(&http, |catalogue| {
                catalogue.details(&request(kind, id, None), &Interrupt::new())
            });
            assert_eq!(joined, Err(SearchError::Interrupted));
        }
    }
}
