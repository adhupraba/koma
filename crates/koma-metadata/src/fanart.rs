//! Fanart.tv v3.2 artwork client over `koma-net::HttpClient`.

use std::fmt;
use std::time::Duration;

use koma_core::Interrupt;
use koma_net::{DiskCache, HttpClient, ProviderId};
use serde::Deserialize;

use crate::keys::ApiKeys;
use crate::tmdb::cached_get;
use crate::types::{ArtworkCandidate, ArtworkKind, ArtworkSource, MetadataError};

/// Fanart.tv v3.2 REST API base URL.
pub const FANART_API_BASE: &str = "https://webservice.fanart.tv/v3.2";

/// Default disk-cache TTL for Fanart.tv JSON responses.
pub const FANART_CACHE_TTL: Duration = Duration::from_hours(24);

/// Blocking Fanart.tv v3.2 client backed by a [`koma_net::HttpClient`] (ADR-0009, ADR-0029, ADR-0031).
pub struct FanartClient<'a> {
    http: &'a dyn HttpClient,
    keys: ApiKeys,
    cache: Option<&'a DiskCache>,
}

impl<'a> FanartClient<'a> {
    /// Creates a client without a disk cache.
    #[must_use]
    pub fn new(http: &'a dyn HttpClient, keys: ApiKeys) -> Self {
        Self {
            http,
            keys,
            cache: None,
        }
    }

    /// Attaches an on-disk response cache.
    #[must_use]
    pub const fn with_cache(mut self, cache: &'a DiskCache) -> Self {
        self.cache = Some(cache);
        self
    }

    /// Fetches movie artwork candidates by numeric TMDB ID or `IMDb` ID (for example `"tt0083658"`).
    ///
    /// # Errors
    /// Returns [`MetadataError`] when no Fanart.tv project key is configured, `id` is invalid, the request fails
    /// or is interrupted, or the response is malformed.
    pub fn fetch_movie_artwork(
        &self,
        id: &str,
        interrupt: &Interrupt,
    ) -> Result<Vec<ArtworkCandidate>, MetadataError> {
        if !is_valid_movie_id(id) {
            return Err(MetadataError::InvalidResponse);
        }
        let body = self.get_json(&format!("/movies/{id}"), interrupt)?;
        let raw: FanartMovie =
            serde_json::from_slice(&body).map_err(|_| MetadataError::InvalidResponse)?;
        let mut out = Vec::new();
        push_bucket(&mut out, ArtworkKind::ClearLogo, raw.hdmovielogo);
        push_bucket(&mut out, ArtworkKind::ClearLogo, raw.movielogo);
        push_bucket(&mut out, ArtworkKind::ClearArt, raw.hdmovieclearart);
        push_bucket(&mut out, ArtworkKind::ClearArt, raw.movieart);
        push_bucket(&mut out, ArtworkKind::Poster, raw.movieposter);
        push_bucket(&mut out, ArtworkKind::Backdrop, raw.moviebackground);
        Ok(out)
    }

    /// Fetches TV show artwork candidates by numeric `TheTVDB` ID.
    ///
    /// # Errors
    /// Returns [`MetadataError`] when no Fanart.tv project key is configured, the request fails or is
    /// interrupted, or the response is malformed.
    pub fn fetch_tv_artwork(
        &self,
        tvdb_id: u64,
        interrupt: &Interrupt,
    ) -> Result<Vec<ArtworkCandidate>, MetadataError> {
        let body = self.get_json(&format!("/tv/{tvdb_id}"), interrupt)?;
        let raw: FanartTv =
            serde_json::from_slice(&body).map_err(|_| MetadataError::InvalidResponse)?;
        let mut out = Vec::new();
        push_bucket(&mut out, ArtworkKind::ClearLogo, raw.hdtvlogo);
        push_bucket(&mut out, ArtworkKind::ClearLogo, raw.clearlogo);
        push_bucket(&mut out, ArtworkKind::ClearArt, raw.hdclearart);
        push_bucket(&mut out, ArtworkKind::ClearArt, raw.clearart);
        push_bucket(&mut out, ArtworkKind::Poster, raw.tvposter);
        push_bucket(&mut out, ArtworkKind::Backdrop, raw.showbackground);
        push_bucket(&mut out, ArtworkKind::Backdrop, raw.tvbackground);
        Ok(out)
    }

    fn get_json(&self, path: &str, interrupt: &Interrupt) -> Result<Vec<u8>, MetadataError> {
        let Some(api_key) = self.keys.fanart_project().as_str().map(str::to_owned) else {
            return Err(MetadataError::MissingKey);
        };
        let personal = self.keys.fanart_personal().as_str().map(str::to_owned);
        let mut auth = vec![("api_key", api_key.as_str())];
        if let Some(ref client_key) = personal {
            auth.push(("client_key", client_key.as_str()));
        }
        cached_get(
            self.http,
            self.cache,
            ProviderId::Fanart,
            FANART_API_BASE,
            path,
            &[],
            &auth,
            FANART_CACHE_TTL,
            interrupt,
        )
    }
}

impl fmt::Debug for FanartClient<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FanartClient")
            .field("keys", &self.keys)
            .field("has_cache", &self.cache.is_some())
            .finish_non_exhaustive()
    }
}

fn is_valid_movie_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn push_bucket(out: &mut Vec<ArtworkCandidate>, kind: ArtworkKind, items: Vec<FanartImage>) {
    for item in items {
        let url = item.url.trim();
        if !url.starts_with("https://") {
            continue;
        }
        let language = item
            .lang
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        out.push(ArtworkCandidate {
            kind,
            url: url.to_owned(),
            language,
            width: parse_u32_field(item.width.as_ref()),
            height: parse_u32_field(item.height.as_ref()),
            likes: parse_u32_field(item.likes.as_ref()).unwrap_or(0),
            source: ArtworkSource::Fanart,
        });
    }
}

fn parse_u32_field(value: Option<&serde_json::Value>) -> Option<u32> {
    match value? {
        serde_json::Value::Number(n) => u32::try_from(n.as_u64()?).ok(),
        serde_json::Value::String(s) => s.trim().parse::<u32>().ok(),
        _ => None,
    }
}

#[derive(Deserialize)]
struct FanartMovie {
    #[serde(default)]
    hdmovielogo: Vec<FanartImage>,
    #[serde(default)]
    movielogo: Vec<FanartImage>,
    #[serde(default)]
    hdmovieclearart: Vec<FanartImage>,
    #[serde(default)]
    movieart: Vec<FanartImage>,
    #[serde(default)]
    movieposter: Vec<FanartImage>,
    #[serde(default)]
    moviebackground: Vec<FanartImage>,
}

#[derive(Deserialize)]
struct FanartTv {
    #[serde(default)]
    hdtvlogo: Vec<FanartImage>,
    #[serde(default)]
    clearlogo: Vec<FanartImage>,
    #[serde(default)]
    hdclearart: Vec<FanartImage>,
    #[serde(default)]
    clearart: Vec<FanartImage>,
    #[serde(default)]
    tvposter: Vec<FanartImage>,
    #[serde(default)]
    showbackground: Vec<FanartImage>,
    #[serde(default)]
    tvbackground: Vec<FanartImage>,
}

#[derive(Deserialize)]
struct FanartImage {
    url: String,
    lang: Option<String>,
    likes: Option<serde_json::Value>,
    width: Option<serde_json::Value>,
    height: Option<serde_json::Value>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use koma_net::fake::FakeHttpClient;
    use tempfile::TempDir;

    #[test]
    fn fetches_movie_and_tv_artwork_and_redacts_keys() {
        let dir = TempDir::new().unwrap();
        let cache = DiskCache::open(dir.path(), 1024 * 1024).unwrap();
        let http = FakeHttpClient::new();
        http.push_ok(
            "https://webservice.fanart.tv/v3.2/movies/tt0011223",
            br#"{
                "hdmovielogo": [{"url": "https://assets.fanart.tv/logo.png", "lang": "en", "likes": "12", "width": 800, "height": "310"}],
                "movielogo": [{"url": "http://insecure.example/logo.png", "lang": "en", "likes": "1"}],
                "hdmovieclearart": [{"url": "https://assets.fanart.tv/clear.png", "lang": "", "likes": 3}],
                "movieart": [],
                "movieposter": [{"url": "https://assets.fanart.tv/poster.jpg", "lang": "en", "likes": "5", "width": true, "height": -1}],
                "moviebackground": [{"url": "https://assets.fanart.tv/bg.jpg", "lang": "00", "likes": "7"}]
            }"#,
        );
        http.push_ok(
            "https://webservice.fanart.tv/v3.2/tv/81189",
            br#"{
                "hdtvlogo": [{"url": "https://assets.fanart.tv/tvlogo.png", "lang": "en", "likes": "9"}],
                "clearart": [{"url": "https://assets.fanart.tv/tvart.png", "lang": "en", "likes": "2"}],
                "showbackground": [{"url": "https://assets.fanart.tv/tvbg.jpg", "lang": "", "likes": "4"}],
                "tvbackground": [{"url": "https://assets.fanart.tv/tvbg2.jpg", "lang": "", "likes": "1"}]
            }"#,
        );
        let keys = ApiKeys::with_built_in(None, Some("PROJECT_SECRET"))
            .with_user_fanart_personal(Some("PERSONAL_SECRET"));
        let client = FanartClient::new(&http, keys).with_cache(&cache);
        let dbg = format!("{client:?}");
        assert!(dbg.contains("FanartClient"));
        assert!(!dbg.contains("PROJECT_SECRET"));
        assert!(!dbg.contains("PERSONAL_SECRET"));

        let movie = client
            .fetch_movie_artwork("tt0011223", &Interrupt::new())
            .unwrap();
        assert_eq!(movie.len(), 4);
        assert_eq!(movie[0].kind, ArtworkKind::ClearLogo);
        assert_eq!(movie[0].likes, 12);
        assert_eq!(movie[0].width, Some(800));
        assert_eq!(movie[0].height, Some(310));
        assert_eq!(movie[0].source, ArtworkSource::Fanart);
        assert_eq!(movie[1].kind, ArtworkKind::ClearArt);
        assert_eq!(movie[1].language, None);
        assert_eq!(movie[1].likes, 3);
        assert_eq!(movie[2].width, None);

        let tv = client.fetch_tv_artwork(81189, &Interrupt::new()).unwrap();
        assert_eq!(tv.len(), 4);
        assert_eq!(tv[0].kind, ArtworkKind::ClearLogo);
        assert_eq!(tv[1].kind, ArtworkKind::ClearArt);
        assert_eq!(tv[2].kind, ArtworkKind::Backdrop);
        assert_eq!(tv[3].kind, ArtworkKind::Backdrop);

        let reqs = http.requests();
        assert!(reqs[0].url.contains("?api_key=PROJECT_SECRET"));
        assert!(reqs[0].url.contains("&client_key=PERSONAL_SECRET"));
        // Cached hit skips HTTP.
        assert_eq!(
            client
                .fetch_movie_artwork("tt0011223", &Interrupt::new())
                .unwrap()
                .len(),
            4
        );
        assert_eq!(http.requests().len(), 2);
        drop(cache);
        drop(dir);
    }

    #[test]
    fn rejects_invalid_ids_missing_keys_and_bad_json() {
        let http = FakeHttpClient::new();
        let no_key = FanartClient::new(&http, ApiKeys::default());
        assert_eq!(
            no_key.fetch_movie_artwork("42", &Interrupt::new()),
            Err(MetadataError::MissingKey)
        );
        assert_eq!(
            no_key.fetch_tv_artwork(42, &Interrupt::new()),
            Err(MetadataError::MissingKey)
        );
        assert_eq!(
            no_key.fetch_movie_artwork("../bad", &Interrupt::new()),
            Err(MetadataError::InvalidResponse)
        );
        assert_eq!(
            no_key.fetch_movie_artwork("", &Interrupt::new()),
            Err(MetadataError::InvalidResponse)
        );

        http.push_ok("https://webservice.fanart.tv/v3.2/movies/42", b"{bad");
        http.push_ok("https://webservice.fanart.tv/v3.2/tv/42", b"{bad");
        let client = FanartClient::new(&http, ApiKeys::with_built_in(None, Some("PROJ_KEY")));
        assert_eq!(
            client.fetch_movie_artwork("42", &Interrupt::new()),
            Err(MetadataError::InvalidResponse)
        );
        assert_eq!(
            client.fetch_tv_artwork(42, &Interrupt::new()),
            Err(MetadataError::InvalidResponse)
        );
    }
}
