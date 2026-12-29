//! TMDB v3 metadata client implementing [`TitleSearch`] over `koma-net::HttpClient`.

use std::fmt;
use std::time::{Duration, SystemTime};

use koma_core::{
    CreditRole, Interrupt, ItemKey, SearchCandidate, SearchError, SearchKind, TitleSearch,
};
use koma_net::{DiskCache, HttpClient, HttpRequest, MAX_JSON_BYTES, NetError, ProviderId};
use serde::Deserialize;

use crate::keys::ApiKeys;
use crate::nfo::is_imdb_id;
use crate::types::{
    ArtworkCandidate, ArtworkKind, ArtworkSource, EpisodeMetadata, ExternalIds, FilmMetadata,
    MetadataError, PersonCredit, ShowMetadata, full_date,
};

/// TMDB v3 REST API base URL.
pub const TMDB_API_BASE: &str = "https://api.themoviedb.org/3";

/// TMDB image CDN base URL.
pub const TMDB_IMAGE_BASE: &str = "https://image.tmdb.org/t/p";

/// Default disk-cache TTL for TMDB JSON responses.
pub const TMDB_CACHE_TTL: Duration = Duration::from_hours(24);

/// Builds a validated HTTPS TMDB image URL for `size` (for example `w500` or `original`) and `path`.
///
/// Rejects empty or non-alphanumeric sizes and any path that does not start with `/`, has fewer than two bytes,
/// contains traversal (`..`, `//`, `/.`), or contains bytes outside ASCII alphanumerics and `/`, `_`, `-`, `.`.
#[must_use]
pub fn image_url(size: &str, path: &str) -> Option<String> {
    if size.is_empty() || !size.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    if path.len() < 2
        || !path.starts_with('/')
        || path.contains("..")
        || path.contains("//")
        || path.contains("/.")
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'.'))
    {
        return None;
    }
    Some(format!("{TMDB_IMAGE_BASE}/{size}{path}"))
}

/// Blocking TMDB v3 client backed by a [`koma_net::HttpClient`] (ADR-0009, ADR-0029, ADR-0031).
pub struct TmdbClient<'a> {
    http: &'a dyn HttpClient,
    keys: ApiKeys,
    cache: Option<&'a DiskCache>,
    language: String,
}

impl<'a> TmdbClient<'a> {
    /// Creates a client using `"en-US"` as the default language and no disk cache.
    #[must_use]
    pub fn new(http: &'a dyn HttpClient, keys: ApiKeys) -> Self {
        Self {
            http,
            keys,
            cache: None,
            language: "en-US".to_owned(),
        }
    }

    /// Attaches an on-disk response cache.
    #[must_use]
    pub const fn with_cache(mut self, cache: &'a DiskCache) -> Self {
        self.cache = Some(cache);
        self
    }

    /// Sets the preferred BCP 47 language code; blank values are ignored.
    #[must_use]
    pub fn with_language(mut self, language: &str) -> Self {
        let trimmed = language.trim();
        if !trimmed.is_empty() {
            trimmed.clone_into(&mut self.language);
        }
        self
    }

    /// Fetches film details, credits, images, external IDs, and release certifications.
    ///
    /// # Errors
    /// Returns [`MetadataError`] when no TMDB key is configured, the request fails, is interrupted, or returns
    /// an unexpected status or malformed JSON.
    pub fn fetch_movie(
        &self,
        tmdb_id: u64,
        interrupt: &Interrupt,
    ) -> Result<FilmMetadata, MetadataError> {
        let image_langs = format!("{},null", lang_short(&self.language));
        let path = format!("/movie/{tmdb_id}");
        let body = self.get_json(
            &path,
            &[
                ("language", &self.language),
                (
                    "append_to_response",
                    "credits,images,external_ids,release_dates",
                ),
                ("include_image_language", &image_langs),
            ],
            interrupt,
        )?;
        let raw: TmdbMovie =
            serde_json::from_slice(&body).map_err(|_| MetadataError::InvalidResponse)?;
        Ok(map_movie(raw, lang_short(&self.language)))
    }

    /// Fetches TV show details, credits, images, external IDs, and content ratings.
    ///
    /// # Errors
    /// Returns [`MetadataError`] when no TMDB key is configured, the request fails, is interrupted, or returns
    /// an unexpected status or malformed JSON.
    pub fn fetch_show(
        &self,
        tmdb_id: u64,
        interrupt: &Interrupt,
    ) -> Result<ShowMetadata, MetadataError> {
        let image_langs = format!("{},null", lang_short(&self.language));
        let path = format!("/tv/{tmdb_id}");
        let body = self.get_json(
            &path,
            &[
                ("language", &self.language),
                (
                    "append_to_response",
                    "credits,images,external_ids,content_ratings",
                ),
                ("include_image_language", &image_langs),
            ],
            interrupt,
        )?;
        let raw: TmdbShow =
            serde_json::from_slice(&body).map_err(|_| MetadataError::InvalidResponse)?;
        Ok(map_show(raw, lang_short(&self.language)))
    }

    /// Fetches episodes for one season of a TV show.
    ///
    /// # Errors
    /// Returns [`MetadataError`] when no TMDB key is configured, the request fails, is interrupted, or returns
    /// an unexpected status or malformed JSON.
    pub fn fetch_season(
        &self,
        tmdb_id: u64,
        season: u16,
        interrupt: &Interrupt,
    ) -> Result<Vec<EpisodeMetadata>, MetadataError> {
        let path = format!("/tv/{tmdb_id}/season/{season}");
        let body = self.get_json(&path, &[("language", &self.language)], interrupt)?;
        let raw: TmdbSeason =
            serde_json::from_slice(&body).map_err(|_| MetadataError::InvalidResponse)?;
        Ok(raw
            .episodes
            .unwrap_or_default()
            .into_iter()
            // One odd entry must not take the details of the whole season.
            .filter_map(|episode| serde_json::from_value(episode).ok())
            .map(map_episode)
            .collect())
    }

    /// The film or show that has this id at `IMDb` or `TheTVDB`, if there is exactly one. An answer that will stay the
    /// same, such as a 404, or that is not JSON of the expected form, finds nothing.
    ///
    /// The `IMDb` id is asked for when there is one, else that of `TheTVDB`, which finds shows only. Without a usable
    /// id no request is made.
    ///
    /// # Errors
    /// Returns [`MetadataError`] as [`TmdbClient::fetch_movie`] does.
    pub fn find(
        &self,
        ids: &ExternalIds,
        kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<Option<ItemKey>, MetadataError> {
        // The id goes into the path, so only one of the form of an IMDb id is used.
        let imdb = ids.imdb.as_deref().filter(|id| is_imdb_id(id));
        let (id, source) = match (imdb, ids.tvdb, kind) {
            (Some(id), _, _) => (id.to_owned(), "imdb_id"),
            (None, Some(id), SearchKind::Show) => (id.to_string(), "tvdb_id"),
            _ => return Ok(None),
        };
        let params = [("external_source", source)];
        let body = match self.get_json(&format!("/find/{id}"), &params, interrupt) {
            Ok(body) => body,
            Err(err) if err.is_final() => return Ok(None),
            Err(err) => return Err(err),
        };
        let Ok(found) = serde_json::from_slice::<TmdbFound>(&body) else {
            return Ok(None);
        };
        let (results, key): (_, fn(u64) -> ItemKey) = match kind {
            SearchKind::Film => (found.movie_results, ItemKey::movie),
            SearchKind::Show => (found.tv_results, ItemKey::show),
        };
        Ok(match results.as_deref() {
            Some([only]) => Some(key(only.id)),
            _ => None,
        })
    }

    /// The language of the texts that the client asks for.
    #[must_use]
    pub fn language(&self) -> &str {
        &self.language
    }

    fn get_json(
        &self,
        path: &str,
        params: &[(&str, &str)],
        interrupt: &Interrupt,
    ) -> Result<Vec<u8>, MetadataError> {
        let Some(api_key) = self.keys.tmdb().as_str().map(str::to_owned) else {
            return Err(MetadataError::MissingKey);
        };
        let auth = [("api_key", api_key.as_str())];
        cached_get(
            self.http,
            self.cache,
            ProviderId::Tmdb,
            TMDB_API_BASE,
            path,
            params,
            &auth,
            "",
            TMDB_CACHE_TTL,
            interrupt,
        )
    }
}

impl fmt::Debug for TmdbClient<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TmdbClient")
            .field("keys", &self.keys)
            .field("has_cache", &self.cache.is_some())
            .field("language", &self.language)
            .finish_non_exhaustive()
    }
}

impl TitleSearch for TmdbClient<'_> {
    fn search(
        &self,
        title: &str,
        year: Option<u16>,
        kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<Vec<SearchCandidate>, SearchError> {
        // Uses `year` rather than `primary_release_year` so festival-vs-theatrical year differences (±1) remain
        // visible to `koma_library::score`.
        let (path, year_key) = match kind {
            SearchKind::Film => ("/search/movie", "year"),
            SearchKind::Show => ("/search/tv", "first_air_date_year"),
        };
        let year_str = year.map(|y| y.to_string());
        let mut params = vec![("query", title), ("language", &self.language)];
        if let Some(ref y) = year_str {
            params.push((year_key, y));
        }
        let body = self
            .get_json(path, &params, interrupt)
            .map_err(map_search_error)?;
        let raw: TmdbSearchResponse = serde_json::from_slice(&body)
            .map_err(|_| SearchError::Failed(MetadataError::InvalidResponse.to_string()))?;
        Ok(raw
            .results
            .unwrap_or_default()
            .into_iter()
            .filter_map(|item| map_search_item(item, kind))
            .collect())
    }
}

/// Shared cached HTTPS GET used by both TMDB and Fanart.tv. Auth parameters are appended only to the outgoing
/// request URL and are never part of the cache key.
#[allow(clippy::too_many_arguments)]
// Non-generic internal helper shared by `tmdb` and `fanart` to avoid monomorphization bloat and duplicated cache logic.
pub(crate) fn cached_get(
    http: &dyn HttpClient,
    cache: Option<&DiskCache>,
    provider: ProviderId,
    base: &str,
    path: &str,
    public_params: &[(&str, &str)],
    auth_params: &[(&str, &str)],
    cache_suffix: &str,
    ttl: Duration,
    interrupt: &Interrupt,
) -> Result<Vec<u8>, MetadataError> {
    if interrupt.is_triggered() {
        return Err(MetadataError::Network(NetError::Interrupted));
    }
    let public_url = build_url(base, path, public_params);
    let cache_key = if cache_suffix.is_empty() {
        public_url.clone()
    } else {
        format!("{public_url}{cache_suffix}")
    };
    let now = SystemTime::now();
    if let Some(disk) = cache
        && let Some(entry) = disk.get(&cache_key, now)
    {
        return Ok(entry.body);
    }
    let full_url = append_params(&public_url, !public_params.is_empty(), auth_params);
    let request = HttpRequest::get(provider, full_url).with_max_bytes(MAX_JSON_BYTES);
    let response = http.send(&request, interrupt)?;
    if response.status != 200 {
        return Err(MetadataError::HttpStatus(response.status));
    }
    if let Some(disk) = cache
        && let Err(err) = disk.put(&cache_key, response.status, &response.body, ttl, now)
    {
        tracing::warn!(error = ?err, "failed to write metadata cache entry");
    }
    Ok(response.body)
}

fn build_url(base: &str, path: &str, params: &[(&str, &str)]) -> String {
    let base_url = format!("{base}{path}");
    if params.is_empty() {
        return base_url;
    }
    append_params(&base_url, false, params)
}

fn append_params(url: &str, has_query: bool, params: &[(&str, &str)]) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in params {
        query.append_pair(key, value);
    }
    let sep = if has_query { '&' } else { '?' };
    format!("{url}{sep}{}", query.finish())
}

pub(crate) fn map_search_error(err: MetadataError) -> SearchError {
    match err {
        MetadataError::Network(NetError::Interrupted) => SearchError::Interrupted,
        MetadataError::Network(NetError::Offline) | MetadataError::MissingKey => {
            SearchError::Unavailable
        }
        MetadataError::HttpStatus(429) | MetadataError::Network(NetError::RateLimited { .. }) => {
            SearchError::RateLimited
        }
        other => SearchError::Failed(other.to_string()),
    }
}

impl MetadataError {
    /// Whether a provider will give this answer again: a status from 400 to 499 that is not about the key (401, 403)
    /// or about the time of the request (408, 429).
    pub(crate) fn is_final(&self) -> bool {
        matches!(self, Self::HttpStatus(status) if (400..500).contains(status) && !matches!(status, 401 | 403 | 408 | 429))
    }
}

fn lang_short(lang: &str) -> &str {
    lang.split_once(['-', '_'])
        .map_or(lang, |(prefix, _)| prefix)
}

fn parse_year(date: Option<&str>) -> Option<u16> {
    let text = date?;
    if !text.is_ascii() || (text.len() != 4 && text.as_bytes().get(4) != Some(&b'-')) {
        return None;
    }
    text[..4].parse::<u16>().ok()
}

fn scale_vote(vote: Option<f64>) -> Option<u8> {
    let val = vote?;
    if !val.is_finite() || val < 0.0 {
        return None;
    }
    let scaled = (val.min(10.0) * 10.0).round();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    // Guarded above: `scaled` is finite and clamped to `[0.0, 100.0]`.
    // TMDB says 0 for a title that nobody has rated.
    Some(scaled as u8).filter(|&tenths| tenths > 0)
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn map_search_item(item: TmdbSearchItem, kind: SearchKind) -> Option<SearchCandidate> {
    let title = non_empty(item.title).or_else(|| non_empty(item.name))?;
    let key = match kind {
        SearchKind::Film => ItemKey::movie(item.id),
        SearchKind::Show => ItemKey::show(item.id),
    };
    let year = parse_year(item.release_date.as_deref())
        .or_else(|| parse_year(item.first_air_date.as_deref()));
    Some(SearchCandidate {
        key,
        title,
        original_title: non_empty(item.original_title).or_else(|| non_empty(item.original_name)),
        year,
        kind,
    })
}

fn map_movie(raw: TmdbMovie, language: &str) -> FilmMetadata {
    let ext = raw.external_ids.unwrap_or_default();
    let certification = raw
        .release_dates
        .and_then(|rd| pick_movie_certification(&rd.results.unwrap_or_default()));
    FilmMetadata {
        ids: ExternalIds {
            tmdb: Some(raw.id),
            imdb: non_empty(raw.imdb_id).or_else(|| non_empty(ext.imdb_id)),
            tvdb: ext.tvdb_id,
        },
        title: non_empty(raw.title),
        original_title: non_empty(raw.original_title),
        overview: non_empty(raw.overview),
        tagline: non_empty(raw.tagline),
        year: parse_year(raw.release_date.as_deref()),
        released: raw.release_date.as_deref().and_then(full_date),
        runtime_secs: raw.runtime.filter(|&m| m > 0).map(|m| m.saturating_mul(60)),
        genres: raw
            .genres
            .unwrap_or_default()
            .into_iter()
            .map(|g| g.name)
            .collect(),
        rating_tenths: scale_vote(raw.vote_average),
        certification,
        credits: raw.credits.map(map_credits).unwrap_or_default(),
        artwork: map_images(
            raw.poster_path.as_deref(),
            raw.backdrop_path.as_deref(),
            raw.images,
            language,
        ),
    }
}

fn map_show(raw: TmdbShow, language: &str) -> ShowMetadata {
    let ext = raw.external_ids.unwrap_or_default();
    let certification = raw
        .content_ratings
        .and_then(|cr| pick_show_certification(&cr.results.unwrap_or_default()));
    // The creators stand first among the writers.
    let mut credits: Vec<PersonCredit> = raw
        .created_by
        .unwrap_or_default()
        .into_iter()
        .filter_map(|creator| credit(creator.name, CreditRole::Writer, creator.profile_path))
        .collect();
    credits.extend(raw.credits.map(map_credits).unwrap_or_default());
    ShowMetadata {
        ids: ExternalIds {
            tmdb: Some(raw.id),
            imdb: non_empty(ext.imdb_id),
            tvdb: ext.tvdb_id,
        },
        title: non_empty(raw.name),
        original_title: non_empty(raw.original_name),
        overview: non_empty(raw.overview),
        year: parse_year(raw.first_air_date.as_deref()),
        released: raw.first_air_date.as_deref().and_then(full_date),
        genres: raw
            .genres
            .unwrap_or_default()
            .into_iter()
            .map(|g| g.name)
            .collect(),
        rating_tenths: scale_vote(raw.vote_average),
        certification,
        credits,
        artwork: map_images(
            raw.poster_path.as_deref(),
            raw.backdrop_path.as_deref(),
            raw.images,
            language,
        ),
    }
}

fn map_episode(raw: TmdbEpisode) -> EpisodeMetadata {
    // TMDB has no smaller size in its list than the original that is wide enough for a card. `w780` answers all the
    // same, and the original stands behind it in case it stops doing so.
    let artwork = raw
        .still_path
        .as_deref()
        .into_iter()
        .flat_map(|path| {
            ["w780", "original"]
                .into_iter()
                .filter_map(|size| picture_url(size, path))
        })
        .map(|url| simple_artwork(ArtworkKind::Still, url, None))
        .collect();
    // Nothing shows the photos of an episode's crew.
    let mut credits = map_credits(TmdbCredits {
        cast: None,
        crew: raw.crew,
    });
    for credit in &mut credits {
        credit.photo = None;
    }
    EpisodeMetadata {
        ids: ExternalIds {
            tmdb: Some(raw.id),
            imdb: None,
            tvdb: None,
        },
        season: raw.season_number,
        episode: raw.episode_number,
        title: non_empty(raw.name),
        overview: non_empty(raw.overview),
        year: parse_year(raw.air_date.as_deref()),
        released: raw.air_date.as_deref().and_then(full_date),
        runtime_secs: raw.runtime.filter(|&m| m > 0).map(|m| m.saturating_mul(60)),
        rating_tenths: scale_vote(raw.vote_average),
        credits,
        artwork,
    }
}

fn map_credits(credits: TmdbCredits) -> Vec<PersonCredit> {
    let crew = credits
        .crew
        .unwrap_or_default()
        .into_iter()
        .filter_map(|member| {
            let role = match member.job.as_deref() {
                Some("Director") => CreditRole::Director,
                Some("Writer" | "Screenplay" | "Teleplay" | "Story") => CreditRole::Writer,
                Some("Original Music Composer" | "Music") => CreditRole::Music,
                Some("Editor") => CreditRole::Editor,
                _ => return None,
            };
            credit(member.name, role, member.profile_path)
        });
    let cast = credits
        .cast
        .unwrap_or_default()
        .into_iter()
        .filter_map(|member| {
            let character = non_empty(member.character);
            credit(member.name, CreditRole::Cast, member.profile_path).map(|credit| PersonCredit {
                character,
                ..credit
            })
        });
    crew.chain(cast).collect()
}

/// A credit of a person with a name, with the address of their photo.
fn credit(
    name: Option<String>,
    role: CreditRole,
    profile_path: Option<String>,
) -> Option<PersonCredit> {
    non_empty(name).map(|name| PersonCredit {
        name,
        role,
        character: None,
        photo: profile_path.and_then(|path| picture_url("w185", &path)),
    })
}

/// [`image_url`] of a picture that Koma can decode, which an SVG file is not.
fn picture_url(size: &str, path: &str) -> Option<String> {
    if path.to_ascii_lowercase().ends_with(".svg") {
        return None;
    }
    image_url(size, path)
}

fn map_images(
    poster_path: Option<&str>,
    backdrop_path: Option<&str>,
    images: Option<TmdbImages>,
    language: &str,
) -> Vec<ArtworkCandidate> {
    let mut out = Vec::new();
    // TMDB chose these two for the language of the request.
    if let Some(url) = poster_path.and_then(|p| picture_url("w780", p)) {
        out.push(simple_artwork(ArtworkKind::Poster, url, Some(language)));
    }
    if let Some(url) = backdrop_path.and_then(|p| picture_url("w1280", p)) {
        out.push(simple_artwork(ArtworkKind::Backdrop, url, Some(language)));
    }
    if let Some(bucket) = images {
        push_tmdb_images(
            &mut out,
            ArtworkKind::Poster,
            "w780",
            bucket.posters.unwrap_or_default(),
        );
        push_tmdb_images(
            &mut out,
            ArtworkKind::Backdrop,
            "w1280",
            bucket.backdrops.unwrap_or_default(),
        );
        push_tmdb_images(
            &mut out,
            ArtworkKind::ClearLogo,
            "original",
            bucket.logos.unwrap_or_default(),
        );
    }
    out
}

fn simple_artwork(kind: ArtworkKind, url: String, language: Option<&str>) -> ArtworkCandidate {
    ArtworkCandidate {
        kind,
        url,
        language: language.map(str::to_owned),
        width: None,
        height: None,
        likes: 0,
        source: ArtworkSource::Tmdb,
    }
}

fn push_tmdb_images(
    out: &mut Vec<ArtworkCandidate>,
    kind: ArtworkKind,
    size: &str,
    items: Vec<TmdbImage>,
) {
    for item in items {
        let Some(url) = picture_url(size, &item.file_path) else {
            continue;
        };
        out.push(ArtworkCandidate {
            kind,
            url,
            language: non_empty(item.iso_639_1),
            width: item.width,
            height: item.height,
            likes: 0,
            source: ArtworkSource::Tmdb,
        });
    }
}

fn pick_movie_certification(results: &[TmdbReleaseDateCountry]) -> Option<String> {
    let find = |iso: Option<&str>| {
        results
            .iter()
            .filter(|c| iso.is_none_or(|code| c.iso_3166_1.eq_ignore_ascii_case(code)))
            .flat_map(|c| c.release_dates.as_deref().unwrap_or_default().iter())
            .find_map(|entry| non_empty(entry.certification.clone()))
    };
    find(Some("US")).or_else(|| find(None))
}

fn pick_show_certification(results: &[TmdbContentRating]) -> Option<String> {
    let find = |iso: Option<&str>| {
        results
            .iter()
            .filter(|c| iso.is_none_or(|code| c.iso_3166_1.eq_ignore_ascii_case(code)))
            .find_map(|entry| non_empty(entry.rating.clone()))
    };
    find(Some("US")).or_else(|| find(None))
}

#[derive(Deserialize)]
struct TmdbSearchResponse {
    results: Option<Vec<TmdbSearchItem>>,
}

#[derive(Deserialize)]
struct TmdbSearchItem {
    id: u64,
    title: Option<String>,
    name: Option<String>,
    original_title: Option<String>,
    original_name: Option<String>,
    release_date: Option<String>,
    first_air_date: Option<String>,
}

#[derive(Deserialize)]
struct TmdbMovie {
    id: u64,
    imdb_id: Option<String>,
    title: Option<String>,
    original_title: Option<String>,
    overview: Option<String>,
    tagline: Option<String>,
    release_date: Option<String>,
    runtime: Option<u32>,
    genres: Option<Vec<TmdbGenre>>,
    vote_average: Option<f64>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    credits: Option<TmdbCredits>,
    images: Option<TmdbImages>,
    external_ids: Option<TmdbExternalIds>,
    release_dates: Option<TmdbReleaseDates>,
}

#[derive(Deserialize)]
struct TmdbShow {
    id: u64,
    name: Option<String>,
    original_name: Option<String>,
    overview: Option<String>,
    first_air_date: Option<String>,
    genres: Option<Vec<TmdbGenre>>,
    vote_average: Option<f64>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    credits: Option<TmdbCredits>,
    images: Option<TmdbImages>,
    external_ids: Option<TmdbExternalIds>,
    content_ratings: Option<TmdbContentRatings>,
    created_by: Option<Vec<TmdbCreator>>,
}

#[derive(Deserialize)]
struct TmdbCreator {
    name: Option<String>,
    profile_path: Option<String>,
}

#[derive(Deserialize)]
struct TmdbFound {
    movie_results: Option<Vec<TmdbFoundTitle>>,
    tv_results: Option<Vec<TmdbFoundTitle>>,
}

#[derive(Deserialize)]
struct TmdbFoundTitle {
    id: u64,
}

#[derive(Deserialize)]
struct TmdbSeason {
    episodes: Option<Vec<serde_json::Value>>,
}

#[derive(Deserialize)]
struct TmdbEpisode {
    id: u64,
    season_number: Option<u16>,
    episode_number: Option<u16>,
    name: Option<String>,
    overview: Option<String>,
    air_date: Option<String>,
    runtime: Option<u32>,
    vote_average: Option<f64>,
    still_path: Option<String>,
    crew: Option<Vec<TmdbCrew>>,
}

#[derive(Deserialize)]
struct TmdbGenre {
    name: String,
}

#[derive(Default, Deserialize)]
struct TmdbExternalIds {
    imdb_id: Option<String>,
    tvdb_id: Option<u64>,
}

#[derive(Deserialize)]
struct TmdbCredits {
    cast: Option<Vec<TmdbCast>>,
    crew: Option<Vec<TmdbCrew>>,
}

#[derive(Deserialize)]
struct TmdbCast {
    name: Option<String>,
    character: Option<String>,
    profile_path: Option<String>,
}

#[derive(Deserialize)]
struct TmdbCrew {
    name: Option<String>,
    job: Option<String>,
    profile_path: Option<String>,
}

#[derive(Deserialize)]
struct TmdbImages {
    posters: Option<Vec<TmdbImage>>,
    backdrops: Option<Vec<TmdbImage>>,
    logos: Option<Vec<TmdbImage>>,
}

#[derive(Deserialize)]
struct TmdbImage {
    file_path: String,
    iso_639_1: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
}

#[derive(Deserialize)]
struct TmdbReleaseDates {
    results: Option<Vec<TmdbReleaseDateCountry>>,
}

#[derive(Deserialize)]
struct TmdbReleaseDateCountry {
    iso_3166_1: String,
    release_dates: Option<Vec<TmdbReleaseDateEntry>>,
}

#[derive(Deserialize)]
struct TmdbReleaseDateEntry {
    certification: Option<String>,
}

#[derive(Deserialize)]
struct TmdbContentRatings {
    results: Option<Vec<TmdbContentRating>>,
}

#[derive(Deserialize)]
struct TmdbContentRating {
    iso_3166_1: String,
    rating: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use koma_library::name::parse;
    use koma_library::score::{Candidate, Decision, Kind, decide};
    use koma_net::HttpResponse;
    use koma_net::fake::FakeHttpClient;
    use tempfile::TempDir;

    fn keys() -> ApiKeys {
        ApiKeys::with_built_in(Some("TEST_TMDB_SECRET"), None)
    }

    fn status_response(status: u16) -> HttpResponse {
        HttpResponse {
            status,
            headers: Vec::new(),
            body: Vec::new(),
            final_url: "https://api.themoviedb.org/3/x".to_owned(),
        }
    }

    #[test]
    fn image_url_validates_size_and_path() {
        assert_eq!(
            image_url("w500", "/poster.jpg"),
            Some("https://image.tmdb.org/t/p/w500/poster.jpg".to_owned())
        );
        assert_eq!(
            image_url("original", "/abc_123.png"),
            Some("https://image.tmdb.org/t/p/original/abc_123.png".to_owned())
        );
        assert_eq!(
            image_url("w500", "/a"),
            Some("https://image.tmdb.org/t/p/w500/a".to_owned())
        );
        for (size, path) in [
            ("", "/a.jpg"),
            ("w5/0", "/a.jpg"),
            ("w500", ""),
            ("w500", "/"),
            ("w500", "a.jpg"),
            ("w500", "/../a.jpg"),
            ("w500", "//evil.test/a.jpg"),
            ("w500", "/a\\b.jpg"),
            ("w500", "/a:b.jpg"),
            ("w500", "/a?x=1"),
            ("w500", "/a#frag"),
            ("w500", "/a b.jpg"),
            ("w500", "/a\nb.jpg"),
            ("w500", "/a\x7fb.jpg"),
            ("w500", "/%2e%2e/a.jpg"),
            ("w500", "/.hidden.jpg"),
        ] {
            assert_eq!(image_url(size, path), None, "({size:?}, {path:?})");
        }
    }

    #[test]
    fn search_and_score_integration_matches_movie_and_show() {
        let http = FakeHttpClient::new();
        http.push_ok(
            "https://api.themoviedb.org/3/search/movie",
            br#"{
                "results": [
                    {"id": 10, "title": "Glass Harbour", "release_date": "1961-04-01"},
                    {"id": 42, "title": "Glass Harbour", "original_title": "   ", "original_name": "Port de Verre", "release_date": "1994-11-05"},
                    {"id": 99, "title": "   "}
                ]
            }"#,
        );
        http.push_ok(
            "https://api.themoviedb.org/3/search/tv",
            br#"{"results": [{"id": 7, "name": "Static Bloom", "original_name": "Static Bloom", "first_air_date": "2021-02-03"}]}"#,
        );
        let client = TmdbClient::new(&http, keys())
            .with_language("   ")
            .with_language("fr-FR");
        let dbg = format!("{client:?}");
        assert!(!dbg.contains("TEST_TMDB_SECRET"));
        assert!(dbg.contains("fr-FR"));

        let movies = client
            .search(
                "Glass Harbour",
                Some(1994),
                SearchKind::Film,
                &Interrupt::new(),
            )
            .unwrap();
        assert_eq!(movies.len(), 2);
        assert_eq!(movies[1].key, ItemKey::movie(42));
        assert_eq!(movies[1].year, Some(1994));
        assert_eq!(movies[1].original_title.as_deref(), Some("Port de Verre"));

        let candidates: Vec<Candidate> = movies
            .iter()
            .map(|c| Candidate {
                title: c.title.clone(),
                original_title: c.original_title.clone(),
                year: c.year,
                kind: Kind::Film,
            })
            .collect();
        let parsed = parse("Glass.Harbour.1994.1080p.mkv");
        assert_eq!(decide(&parsed, &candidates), Decision::Accepted(1));

        let shows = client
            .search("Static Bloom", None, SearchKind::Show, &Interrupt::new())
            .unwrap();
        assert_eq!(shows[0].key, ItemKey::show(7));
        assert_eq!(shows[0].year, Some(2021));

        let reqs = http.requests();
        assert!(reqs[0].url.contains("/search/movie?"));
        assert!(reqs[0].url.contains("year=1994"));
        assert!(reqs[0].url.contains("language=fr-FR"));
        assert!(reqs[0].url.contains("&api_key=TEST_TMDB_SECRET"));
        assert!(reqs[1].url.contains("/search/tv?"));
        assert!(!reqs[1].url.contains("first_air_date_year="));
    }

    #[test]
    fn fetch_movie_maps_all_fields() {
        let http = FakeHttpClient::new();
        http.push_ok(
            "https://api.themoviedb.org/3/movie/42",
            br#"{
                "id": 42,
                "imdb_id": "tt0011223",
                "title": "Glass Harbour",
                "original_title": "Port de Verre",
                "overview": "A keeper guards a lighthouse.",
                "tagline": "Light in the fog.",
                "release_date": "1994-11-05",
                "runtime": 102,
                "genres": [{"name": "Drama"}],
                "vote_average": 8.26,
                "poster_path": "/p.jpg",
                "backdrop_path": "/b.jpg",
                "credits": {
                    "crew": [
                        {"name": "Ada Dir", "job": "Director"},
                        {"name": "Ben Wr", "job": "Screenplay"},
                        {"name": "   ", "job": "Writer"},
                        {"name": "Ignore", "job": "Grip"}
                    ],
                    "cast": [
                        {"name": "Cara Actor", "character": "Keeper"},
                        {"name": "", "character": "Ghost"}
                    ]
                },
                "images": {
                    "posters": [{"file_path": "/p2.jpg", "iso_639_1": "en", "width": 1000, "height": 1500}, {"file_path": "../bad"}],
                    "backdrops": [{"file_path": "/b2.jpg", "iso_639_1": null, "width": 1920, "height": 1080}],
                    "logos": [{"file_path": "/l.png", "iso_639_1": "en", "width": 800, "height": 200}]
                },
                "external_ids": {"tvdb_id": 99},
                "release_dates": {
                    "results": [
                        {"iso_3166_1": "GB", "release_dates": [{"certification": "12A"}]},
                        {"iso_3166_1": "US", "release_dates": [{"certification": ""}, {"certification": "PG-13"}]}
                    ]
                }
            }"#,
        );
        let client = TmdbClient::new(&http, keys());
        let film = client.fetch_movie(42, &Interrupt::new()).unwrap();
        assert_eq!(film.ids.tmdb, Some(42));
        assert_eq!(film.ids.imdb.as_deref(), Some("tt0011223"));
        assert_eq!(film.ids.tvdb, Some(99));
        assert_eq!(film.year, Some(1994));
        assert_eq!(film.runtime_secs, Some(6120));
        assert_eq!(film.rating_tenths, Some(83));
        assert_eq!(film.certification.as_deref(), Some("PG-13"));
        assert_eq!(film.credits.len(), 3);
        assert_eq!(film.credits[0].role, CreditRole::Director);
        assert_eq!(film.credits[1].role, CreditRole::Writer);
        assert_eq!(film.credits[2].role, CreditRole::Cast);
        assert_eq!(film.artwork.len(), 5);
        assert_eq!(film.artwork[4].kind, ArtworkKind::ClearLogo);

        // Non-US fallback for movie certification and zero runtime ignored.
        http.push_ok(
            "https://api.themoviedb.org/3/movie/9",
            br#"{"id": 9, "runtime": 0, "release_dates": {"results": [{"iso_3166_1": "GB", "release_dates": [{"certification": "15"}]}]}}"#,
        );
        let gb_film = client.fetch_movie(9, &Interrupt::new()).unwrap();
        assert_eq!(gb_film.certification.as_deref(), Some("15"));
        assert_eq!(gb_film.runtime_secs, None);
    }

    #[test]
    fn fetch_show_and_season_map_all_fields() {
        let http = FakeHttpClient::new();
        http.push_ok(
            "https://api.themoviedb.org/3/tv/7",
            br#"{
                "id": 7,
                "name": "Static Bloom",
                "original_name": "Static Bloom",
                "overview": "Signal in the garden.",
                "first_air_date": "2021-02-03",
                "genres": [{"name": "Sci-Fi"}],
                "vote_average": 7.4,
                "external_ids": {"imdb_id": "tt7654321", "tvdb_id": 81189},
                "content_ratings": {"results": [{"iso_3166_1": "DE", "rating": "12"}]}
            }"#,
        );
        http.push_ok(
            "https://api.themoviedb.org/3/tv/7/season/1",
            br#"{
                "episodes": [
                    {
                        "id": 701,
                        "season_number": 1,
                        "episode_number": 1,
                        "name": "Pilot",
                        "overview": "First signal.",
                        "air_date": "2021-02-03",
                        "runtime": 45,
                        "vote_average": 8.0,
                        "still_path": "/s1.jpg"
                    },
                    {
                        "id": 702,
                        "season_number": 1,
                        "episode_number": 2,
                        "name": "Echo",
                        "runtime": 0
                    }
                ]
            }"#,
        );

        let client = TmdbClient::new(&http, keys());
        let show = client.fetch_show(7, &Interrupt::new()).unwrap();
        assert_eq!(show.ids.tvdb, Some(81189));
        assert_eq!(show.ids.imdb.as_deref(), Some("tt7654321"));
        assert_eq!(show.certification.as_deref(), Some("12"));
        assert_eq!(show.genres, vec!["Sci-Fi".to_owned()]);

        let eps = client.fetch_season(7, 1, &Interrupt::new()).unwrap();
        assert_eq!(eps.len(), 2);
        assert_eq!(eps[0].season, Some(1));
        assert_eq!(eps[0].episode, Some(1));
        assert_eq!(eps[0].runtime_secs, Some(2700));
        assert_eq!(eps[0].artwork[0].kind, ArtworkKind::Still);
        assert!(eps[1].artwork.is_empty());
        assert_eq!(eps[1].runtime_secs, None);
    }

    #[test]
    fn an_episode_that_cannot_be_read_is_skipped() {
        let http = FakeHttpClient::new();
        http.push_ok(
            "https://api.themoviedb.org/3/tv/7/season/1",
            br#"{"episodes": [
                {"id": 703, "episode_number": 3},
                {"id": null, "episode_number": 1},
                {"id": 705, "episode_number": 5, "runtime": 1.5},
                {"id": 702, "episode_number": 2}
            ]}"#,
        );
        let episodes = TmdbClient::new(&http, keys())
            .fetch_season(7, 1, &Interrupt::new())
            .unwrap();
        let numbers: Vec<_> = episodes.iter().map(|found| found.episode).collect();
        assert_eq!(numbers, [Some(3), Some(2)]);
    }

    #[test]
    fn caches_responses_without_key() {
        let dir = TempDir::new().unwrap();
        let cache = DiskCache::open(dir.path(), 1024 * 1024).unwrap();
        let http = FakeHttpClient::new();
        http.push_ok(
            "https://api.themoviedb.org/3/tv/7/season/1",
            br#"{"episodes": []}"#,
        );

        let client = TmdbClient::new(&http, keys()).with_cache(&cache);
        assert!(
            client
                .fetch_season(7, 1, &Interrupt::new())
                .unwrap()
                .is_empty()
        );
        // Second call hits cache even with a different key.
        let rotated = TmdbClient::new(&http, ApiKeys::with_built_in(Some("OTHER_KEY"), None))
            .with_cache(&cache);
        assert!(
            rotated
                .fetch_season(7, 1, &Interrupt::new())
                .unwrap()
                .is_empty()
        );
        assert_eq!(http.requests().len(), 1);
        drop(cache);
        drop(dir);
    }

    #[test]
    fn maps_provider_and_search_errors() {
        let http = FakeHttpClient::new();
        let client = TmdbClient::new(&http, keys());

        // Missing key.
        let no_key = TmdbClient::new(&http, ApiKeys::default());
        assert_eq!(
            no_key.fetch_movie(1, &Interrupt::new()),
            Err(MetadataError::MissingKey)
        );
        assert_eq!(
            no_key.fetch_show(1, &Interrupt::new()),
            Err(MetadataError::MissingKey)
        );
        assert_eq!(
            no_key.fetch_season(1, 1, &Interrupt::new()),
            Err(MetadataError::MissingKey)
        );
        assert_eq!(
            no_key.search("x", None, SearchKind::Film, &Interrupt::new()),
            Err(SearchError::Unavailable)
        );

        // Interrupted before hitting HTTP.
        let stop = Interrupt::new();
        stop.trigger();
        assert_eq!(
            client.fetch_movie(1, &stop),
            Err(MetadataError::Network(NetError::Interrupted))
        );
        assert_eq!(
            client.search("x", None, SearchKind::Film, &stop),
            Err(SearchError::Interrupted)
        );

        // Status, offline, and malformed JSON mappings.
        let http2 = FakeHttpClient::new();
        http2.push(Ok(status_response(404)));
        http2.push(Ok(status_response(429)));
        http2.push(Err(NetError::RateLimited { retry_after: None }));
        http2.push(Ok(status_response(500)));
        http2.push(Err(NetError::Offline));
        http2.push_ok("https://api.themoviedb.org/3/movie/1", b"{bad");
        http2.push_ok("https://api.themoviedb.org/3/tv/1", b"{bad");
        http2.push_ok("https://api.themoviedb.org/3/tv/1/season/1", b"{bad");
        http2.push_ok("https://api.themoviedb.org/3/search/movie", b"{bad");
        http2.push_ok(
            "https://api.themoviedb.org/3/movie/2",
            br#"{"id": 2, "imdb_id": "   ", "external_ids": {"imdb_id": "tt999"}, "genres": null}"#,
        );
        let c2 = TmdbClient::new(&http2, keys());
        assert_eq!(
            c2.fetch_movie(1, &Interrupt::new()),
            Err(MetadataError::HttpStatus(404))
        );
        assert_eq!(
            c2.search("x", None, SearchKind::Film, &Interrupt::new()),
            Err(SearchError::RateLimited)
        );
        assert_eq!(
            c2.search("x", None, SearchKind::Film, &Interrupt::new()),
            Err(SearchError::RateLimited)
        );
        assert_eq!(
            c2.search("x", None, SearchKind::Film, &Interrupt::new()),
            Err(SearchError::Failed("provider returned http 500".to_owned()))
        );
        assert_eq!(
            c2.search("x", None, SearchKind::Film, &Interrupt::new()),
            Err(SearchError::Unavailable)
        );
        assert_eq!(
            c2.fetch_movie(1, &Interrupt::new()),
            Err(MetadataError::InvalidResponse)
        );
        assert_eq!(
            c2.fetch_show(1, &Interrupt::new()),
            Err(MetadataError::InvalidResponse)
        );
        assert_eq!(
            c2.fetch_season(1, 1, &Interrupt::new()),
            Err(MetadataError::InvalidResponse)
        );
        assert_eq!(
            c2.search("x", None, SearchKind::Film, &Interrupt::new()),
            Err(SearchError::Failed("invalid provider response".to_owned()))
        );
        let null_genres = c2.fetch_movie(2, &Interrupt::new()).unwrap();
        assert_eq!(null_genres.ids.imdb.as_deref(), Some("tt999"));
        assert!(null_genres.genres.is_empty());
    }

    /// The address of each credit, its role and its photo.
    fn credited(credits: &[PersonCredit]) -> Vec<(&str, CreditRole, Option<&str>)> {
        credits
            .iter()
            .map(|credit| (credit.name.as_str(), credit.role, credit.photo.as_deref()))
            .collect()
    }

    #[test]
    fn credits_have_their_roles_and_photos() {
        let http = FakeHttpClient::new();
        http.push_ok(
            "https://api.themoviedb.org/3/movie/1",
            br#"{"id": 1, "credits": {
                "cast": [
                    {"name": "Cast Two", "character": "B", "profile_path": "/two.jpg"},
                    {"name": "Cast One", "profile_path": null},
                    {"name": "Cast Bad", "profile_path": "../bad.jpg"}
                ],
                "crew": [
                    {"name": "Story", "job": "Story"},
                    {"name": "Cutter", "job": "Editor", "profile_path": "/cut.jpg"},
                    {"name": "Tele", "job": "Teleplay"},
                    {"name": "Composer", "job": "Original Music Composer", "profile_path": "/music.jpg"},
                    {"name": "Grip", "job": "Grip"},
                    {"name": "Supervisor", "job": "Music Supervisor"},
                    {"name": "Screen", "job": "Screenplay"},
                    {"name": "Songs", "job": "Music"},
                    {"name": "Director", "job": "Director"},
                    {"name": "Writer", "job": "Writer"},
                    {"name": "Nobody"}
                ]
            }}"#,
        );
        let film = TmdbClient::new(&http, keys())
            .fetch_movie(1, &Interrupt::new())
            .unwrap();
        let photo = |name| Some(format!("https://image.tmdb.org/t/p/w185/{name}.jpg"));
        let (cut, music, two) = (photo("cut"), photo("music"), photo("two"));
        assert_eq!(
            credited(&film.credits),
            [
                ("Story", CreditRole::Writer, None),
                ("Cutter", CreditRole::Editor, cut.as_deref()),
                ("Tele", CreditRole::Writer, None),
                ("Composer", CreditRole::Music, music.as_deref()),
                ("Screen", CreditRole::Writer, None),
                ("Songs", CreditRole::Music, None),
                ("Director", CreditRole::Director, None),
                ("Writer", CreditRole::Writer, None),
                ("Cast Two", CreditRole::Cast, two.as_deref()),
                ("Cast One", CreditRole::Cast, None),
                ("Cast Bad", CreditRole::Cast, None),
            ]
        );
    }

    #[test]
    fn creators_come_first_among_the_writers() {
        let http = FakeHttpClient::new();
        http.push_ok(
            "https://api.themoviedb.org/3/tv/1",
            br#"{"id": 1,
                "created_by": [
                    {"name": "Zoe Creator", "profile_path": "/zoe.jpg"},
                    {"name": "  "},
                    {"name": "Abe Creator"}
                ],
                "credits": {"crew": [{"name": "Wren Writer", "job": "Writer"}]}
            }"#,
        );
        http.push_ok(
            "https://api.themoviedb.org/3/tv/2",
            br#"{"id": 2, "created_by": [{"name": "Only Creator"}]}"#,
        );
        let client = TmdbClient::new(&http, keys());
        let show = client.fetch_show(1, &Interrupt::new()).unwrap();
        assert_eq!(
            credited(&show.credits),
            [
                (
                    "Zoe Creator",
                    CreditRole::Writer,
                    Some("https://image.tmdb.org/t/p/w185/zoe.jpg")
                ),
                ("Abe Creator", CreditRole::Writer, None),
                ("Wren Writer", CreditRole::Writer, None),
            ]
        );
        let without_credits = client.fetch_show(2, &Interrupt::new()).unwrap();
        assert_eq!(
            credited(&without_credits.credits),
            [("Only Creator", CreditRole::Writer, None)]
        );
    }

    #[test]
    fn an_episode_has_its_crew() {
        let http = FakeHttpClient::new();
        http.push_ok(
            "https://api.themoviedb.org/3/tv/1/season/1",
            br#"{"episodes": [{"id": 11,
                "crew": [
                    {"name": "Writer", "job": "Writer", "profile_path": "/w.jpg"},
                    {"name": "Director", "job": "Director", "profile_path": "/d.jpg"}
                ],
                "guest_stars": [{"name": "Guest", "character": "Visitor"}]
            }]}"#,
        );
        let episodes = TmdbClient::new(&http, keys())
            .fetch_season(1, 1, &Interrupt::new())
            .unwrap();
        assert_eq!(
            credited(&episodes[0].credits),
            [
                ("Writer", CreditRole::Writer, None),
                ("Director", CreditRole::Director, None),
            ]
        );
    }

    #[test]
    fn released_is_the_full_date() {
        let http = FakeHttpClient::new();
        for (movie, date) in [(1, "1994-11-05"), (2, "1994"), (3, "")] {
            http.push_ok(
                format!("https://api.themoviedb.org/3/movie/{movie}"),
                format!(r#"{{"id": {movie}, "release_date": "{date}"}}"#).into_bytes(),
            );
        }
        http.push_ok(
            "https://api.themoviedb.org/3/tv/1",
            br#"{"id": 1, "first_air_date": "2021-02-03"}"#,
        );
        http.push_ok(
            "https://api.themoviedb.org/3/tv/1/season/1",
            br#"{"episodes": [{"id": 11, "air_date": "2021-02-10"}, {"id": 12, "air_date": "2021"}]}"#,
        );
        http.push_ok(
            "https://api.themoviedb.org/3/tv/2",
            br#"{"id": 2, "first_air_date": "2021-02"}"#,
        );
        let client = TmdbClient::new(&http, keys());
        let stop = Interrupt::new();
        let movie = |id| client.fetch_movie(id, &stop).unwrap().released;
        assert_eq!(movie(1).as_deref(), Some("1994-11-05"));
        assert_eq!(movie(2), None);
        assert_eq!(movie(3), None);
        let show = client.fetch_show(1, &stop).unwrap();
        assert_eq!(show.released.as_deref(), Some("2021-02-03"));
        let episodes = client.fetch_season(1, 1, &stop).unwrap();
        assert_eq!(episodes[0].released.as_deref(), Some("2021-02-10"));
        assert_eq!(episodes[1].released, None);
        assert_eq!(client.fetch_show(2, &stop).unwrap().released, None);
    }

    #[test]
    fn the_first_choice_has_the_language_of_the_request() {
        let http = FakeHttpClient::new();
        let body = br#"{"id": 1, "poster_path": "/p.jpg", "backdrop_path": "/b.jpg",
            "images": {"posters": [{"file_path": "/other.jpg"}],
                "logos": [{"file_path": "/l.png", "iso_639_1": "fr"}]}}"#;
        http.push_ok("https://api.themoviedb.org/3/movie/1", body.as_slice());
        http.push_ok("https://api.themoviedb.org/3/tv/1", body.as_slice());
        let client = TmdbClient::new(&http, keys()).with_language("de-DE");
        assert_eq!(client.language(), "de-DE");
        let film = client.fetch_movie(1, &Interrupt::new()).unwrap();
        let show = client.fetch_show(1, &Interrupt::new()).unwrap();
        for artwork in [film.artwork, show.artwork] {
            let languages: Vec<_> = artwork
                .iter()
                .map(|candidate| (candidate.kind, candidate.language.as_deref()))
                .collect();
            assert_eq!(
                languages,
                [
                    (ArtworkKind::Poster, Some("de")),
                    (ArtworkKind::Backdrop, Some("de")),
                    (ArtworkKind::Poster, None),
                    (ArtworkKind::ClearLogo, Some("fr")),
                ]
            );
        }
    }

    #[test]
    fn svg_logos_are_left_out() {
        let http = FakeHttpClient::new();
        http.push_ok(
            "https://api.themoviedb.org/3/movie/1",
            br#"{"id": 1, "poster_path": "/p.svg", "backdrop_path": "/b.Svg",
                "images": {"logos": [
                    {"file_path": "/a.svg"}, {"file_path": "/b.SVG"}, {"file_path": "/svg.png"}
                ]},
                "credits": {"cast": [{"name": "A", "profile_path": "/a.sVg"}]}
            }"#,
        );
        let film = TmdbClient::new(&http, keys())
            .fetch_movie(1, &Interrupt::new())
            .unwrap();
        let addresses: Vec<_> = film.artwork.iter().map(|c| c.url.as_str()).collect();
        assert_eq!(addresses, ["https://image.tmdb.org/t/p/original/svg.png"]);
        assert_eq!(film.credits[0].photo, None);
    }

    #[test]
    fn a_still_has_a_second_address() {
        let http = FakeHttpClient::new();
        http.push_ok(
            "https://api.themoviedb.org/3/tv/1/season/1",
            br#"{"episodes": [{"id": 11, "still_path": "/s.jpg"}, {"id": 12, "still_path": "/s.svg"}]}"#,
        );
        let episodes = TmdbClient::new(&http, keys())
            .fetch_season(1, 1, &Interrupt::new())
            .unwrap();
        let addresses: Vec<_> = episodes[0]
            .artwork
            .iter()
            .map(|c| (c.kind, c.url.as_str()))
            .collect();
        assert_eq!(
            addresses,
            [
                (ArtworkKind::Still, "https://image.tmdb.org/t/p/w780/s.jpg"),
                (
                    ArtworkKind::Still,
                    "https://image.tmdb.org/t/p/original/s.jpg"
                ),
            ]
        );
        assert!(episodes[1].artwork.is_empty());
    }

    fn ids(imdb: Option<&str>, tvdb: Option<u64>) -> ExternalIds {
        ExternalIds {
            tmdb: None,
            imdb: imdb.map(str::to_owned),
            tvdb,
        }
    }

    const FOUND: &[u8] = br#"{"movie_results": [{"id": 42}], "tv_results": [{"id": 7}]}"#;

    #[test]
    fn an_id_of_another_catalogue_finds_the_title() {
        let dir = TempDir::new().unwrap();
        let cache = DiskCache::open(dir.path(), 1024 * 1024).unwrap();
        let http = FakeHttpClient::new();
        for _ in 0..3 {
            http.push_ok("https://api.themoviedb.org/3/find/x", FOUND);
        }
        let client = TmdbClient::new(&http, keys()).with_cache(&cache);
        let stop = Interrupt::new();
        let find = |ids, kind| client.find(&ids, kind, &stop).unwrap();
        assert_eq!(
            find(ids(Some("tt0011223"), None), SearchKind::Film),
            Some(ItemKey::movie(42))
        );
        // The IMDb id comes before that of TheTVDB.
        assert_eq!(
            find(ids(Some("tt7654321"), Some(81189)), SearchKind::Show),
            Some(ItemKey::show(7))
        );
        assert_eq!(
            find(ids(None, Some(81189)), SearchKind::Show),
            Some(ItemKey::show(7))
        );
        // The answer stays in the cache.
        assert_eq!(
            find(ids(Some("tt0011223"), None), SearchKind::Film),
            Some(ItemKey::movie(42))
        );
        let asked: Vec<_> = http
            .requests()
            .iter()
            .map(|request| request.url.replace("&api_key=TEST_TMDB_SECRET", ""))
            .collect();
        assert_eq!(
            asked,
            [
                "https://api.themoviedb.org/3/find/tt0011223?external_source=imdb_id",
                "https://api.themoviedb.org/3/find/tt7654321?external_source=imdb_id",
                "https://api.themoviedb.org/3/find/81189?external_source=tvdb_id",
            ]
        );
    }

    #[test]
    fn two_or_no_titles_find_nothing() {
        for body in [
            br#"{"movie_results": [{"id": 2}, {"id": 1}], "tv_results": [{"id": 7}]}"#.as_slice(),
            br#"{"movie_results": [], "tv_results": [{"id": 7}]}"#,
            br#"{"tv_results": [{"id": 7}]}"#,
            br"{}",
            b"{bad",
            br#"{"movie_results": [{}]}"#,
        ] {
            let http = FakeHttpClient::new();
            http.push_ok("https://api.themoviedb.org/3/find/x", body);
            let found = TmdbClient::new(&http, keys()).find(
                &ids(Some("tt1"), None),
                SearchKind::Film,
                &Interrupt::new(),
            );
            assert_eq!(found, Ok(None));
        }
    }

    #[test]
    fn an_id_that_is_none_is_not_sent() {
        let http = FakeHttpClient::new();
        let client = TmdbClient::new(&http, keys());
        let too_long = format!("tt{}", "1".repeat(19));
        for (ids, kind) in [
            (ids(None, None), SearchKind::Show),
            (ids(None, Some(81189)), SearchKind::Film),
            (ids(Some("tt"), None), SearchKind::Film),
            (ids(Some("../movie/1"), None), SearchKind::Film),
            (ids(Some("tt1?a=b"), None), SearchKind::Film),
            (ids(Some(&too_long), None), SearchKind::Film),
        ] {
            assert_eq!(client.find(&ids, kind, &Interrupt::new()), Ok(None));
        }
        assert!(http.requests().is_empty());
        // The longest id that is one.
        http.push_ok("https://api.themoviedb.org/3/find/x", FOUND);
        let longest = ids(Some(&too_long[..20]), None);
        assert_eq!(
            client.find(&longest, SearchKind::Film, &Interrupt::new()),
            Ok(Some(ItemKey::movie(42)))
        );
    }

    #[test]
    fn a_refused_id_finds_nothing() {
        let find = |answer| {
            let http = FakeHttpClient::new();
            http.push(answer);
            TmdbClient::new(&http, keys()).find(
                &ids(Some("tt1"), None),
                SearchKind::Film,
                &Interrupt::new(),
            )
        };
        for status in [400, 402, 404, 422, 499] {
            assert_eq!(find(Ok(status_response(status))), Ok(None), "{status}");
        }
        for status in [301, 399, 401, 403, 408, 429, 500, 503] {
            assert_eq!(
                find(Ok(status_response(status))),
                Err(MetadataError::HttpStatus(status))
            );
        }
        assert_eq!(
            find(Err(NetError::Timeout)),
            Err(MetadataError::Network(NetError::Timeout))
        );
        let http = FakeHttpClient::new();
        assert_eq!(
            TmdbClient::new(&http, ApiKeys::default()).find(
                &ids(Some("tt1"), None),
                SearchKind::Film,
                &Interrupt::new()
            ),
            Err(MetadataError::MissingKey)
        );
    }

    #[test]
    fn helpers_handle_edge_cases_and_cache_write_errors() {
        assert_eq!(lang_short("en"), "en");
        assert_eq!(lang_short("pt_BR"), "pt");
        assert_eq!(parse_year(None), None);
        assert_eq!(parse_year(Some("2024")), Some(2024));
        assert_eq!(parse_year(Some("2024-01-02")), Some(2024));
        assert_eq!(parse_year(Some("20249")), None);
        assert_eq!(parse_year(Some("abcd")), None);
        assert_eq!(scale_vote(None), None);
        assert_eq!(scale_vote(Some(f64::NAN)), None);
        assert_eq!(scale_vote(Some(-1.0)), None);
        assert_eq!(scale_vote(Some(12.0)), Some(100));
        // TMDB says 0 for a title that nobody has rated.
        assert_eq!(scale_vote(Some(0.0)), None);
        assert_eq!(scale_vote(Some(0.04)), None);
        assert_eq!(scale_vote(Some(0.05)), Some(1));

        // Cache write error when a file takes the place of the cache directory logs and still returns body.
        let dir2 = TempDir::new().unwrap();
        let sub = dir2.path().join("sub");
        let cache = DiskCache::open(&sub, 1024).unwrap();
        std::fs::remove_dir_all(&sub).unwrap();
        std::fs::write(&sub, b"x").unwrap();
        let http = FakeHttpClient::new();
        http.push_ok(
            "https://api.themoviedb.org/3/tv/7/season/1",
            br#"{"episodes":[]}"#,
        );
        let client = TmdbClient::new(&http, keys()).with_cache(&cache);
        assert!(
            client
                .fetch_season(7, 1, &Interrupt::new())
                .unwrap()
                .is_empty()
        );
        drop(cache);
        drop(dir2);
    }
}
