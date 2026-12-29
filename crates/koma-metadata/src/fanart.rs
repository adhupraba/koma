//! Fanart.tv v3.2 artwork client over `koma-net::HttpClient`.

use std::fmt;
use std::time::Duration;

use koma_core::Interrupt;
use koma_net::{DiskCache, HttpClient, ProviderId};
use serde::Deserialize;
use url::Url;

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
        Ok(out)
    }

    fn get_json(&self, path: &str, interrupt: &Interrupt) -> Result<Vec<u8>, MetadataError> {
        let Some(api_key) = self.keys.fanart_project().as_str().map(str::to_owned) else {
            return Err(MetadataError::MissingKey);
        };
        let personal = self.keys.fanart_personal().as_str().map(str::to_owned);
        let mut auth = vec![("api_key", api_key.as_str())];
        let cache_suffix = if let Some(ref client_key) = personal {
            auth.push(("client_key", client_key.as_str()));
            ":personal"
        } else {
            ":public"
        };
        cached_get(
            self.http,
            self.cache,
            ProviderId::Fanart,
            FANART_API_BASE,
            path,
            &[],
            &auth,
            cache_suffix,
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
    if id.is_empty() {
        return false;
    }
    if id.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    let bytes = id.as_bytes();
    bytes.len() >= 3
        && bytes[..2].eq_ignore_ascii_case(b"tt")
        && bytes[2..].iter().all(u8::is_ascii_digit)
}

fn is_safe_https_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    parsed.scheme() == "https"
        && parsed.host_str().is_some()
        && parsed.username().is_empty()
        && parsed.password().is_none()
}

fn push_bucket(
    out: &mut Vec<ArtworkCandidate>,
    kind: ArtworkKind,
    items: Option<Vec<FanartImage>>,
) {
    for item in items.unwrap_or_default() {
        let url = item.url.trim();
        if !is_safe_https_url(url) {
            continue;
        }
        let language = item
            .lang
            .map(|s| s.trim().to_owned())
            // [Call] `00` stands for no language.
            .filter(|s| !s.is_empty() && s != "00");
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
    hdmovielogo: Option<Vec<FanartImage>>,
    movielogo: Option<Vec<FanartImage>>,
    hdmovieclearart: Option<Vec<FanartImage>>,
    movieart: Option<Vec<FanartImage>>,
    movieposter: Option<Vec<FanartImage>>,
    moviebackground: Option<Vec<FanartImage>>,
}

#[derive(Deserialize)]
struct FanartTv {
    hdtvlogo: Option<Vec<FanartImage>>,
    clearlogo: Option<Vec<FanartImage>>,
    hdclearart: Option<Vec<FanartImage>>,
    clearart: Option<Vec<FanartImage>>,
    tvposter: Option<Vec<FanartImage>>,
    showbackground: Option<Vec<FanartImage>>,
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
                "movielogo": [
                    {"url": "http://insecure.example/logo.png", "lang": "en", "likes": "1"},
                    {"url": "https://", "lang": "en", "likes": "1"},
                    {"url": "https://user:pass@assets.fanart.tv/logo.png", "lang": "en", "likes": "1"}
                ],
                "hdmovieclearart": [{"url": "https://assets.fanart.tv/clear.png", "lang": "", "likes": 3}],
                "movieart": null,
                "movieposter": [{"url": "https://assets.fanart.tv/poster.jpg", "lang": "en", "likes": "5", "width": true, "height": -1}],
                "moviebackground": [{"url": "https://assets.fanart.tv/bg.jpg", "lang": "00", "likes": "7"}]
            }"#,
        );
        http.push_ok(
            "https://webservice.fanart.tv/v3.2/tv/81189",
            br#"{
                "hdtvlogo": [{"url": "https://assets.fanart.tv/tvlogo.png", "lang": "en", "likes": "9"}],
                "clearart": [{"url": "https://assets.fanart.tv/tvart.png", "lang": "en", "likes": "2"}],
                "showbackground": [{"url": "https://assets.fanart.tv/tvbg.jpg", "lang": "", "likes": "4"}]
            }"#,
        );
        http.push_ok(
            "https://webservice.fanart.tv/v3.2/movies/tt0011223",
            br#"{"hdmovielogo": [{"url": "https://assets.fanart.tv/public.png", "lang": "en", "likes": "1"}]}"#,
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
        // `00` stands for no language.
        assert_eq!(movie[3].kind, ArtworkKind::Backdrop);
        assert_eq!(movie[3].language, None);

        let tv = client.fetch_tv_artwork(81189, &Interrupt::new()).unwrap();
        assert_eq!(tv.len(), 3);
        assert_eq!(tv[0].kind, ArtworkKind::ClearLogo);
        assert_eq!(tv[1].kind, ArtworkKind::ClearArt);
        assert_eq!(tv[2].kind, ArtworkKind::Backdrop);

        // Personal-tier cache hit skips HTTP.
        assert_eq!(
            client
                .fetch_movie_artwork("tt0011223", &Interrupt::new())
                .unwrap()
                .len(),
            4
        );
        // Public-tier client uses its own cache key and omits `client_key`.
        let public = FanartClient::new(&http, ApiKeys::with_built_in(None, Some("PROJECT_SECRET")))
            .with_cache(&cache);
        assert_eq!(
            public
                .fetch_movie_artwork("tt0011223", &Interrupt::new())
                .unwrap()
                .len(),
            1
        );

        let reqs = http.requests();
        assert_eq!(reqs.len(), 3);
        assert!(reqs[0].url.contains("?api_key=PROJECT_SECRET"));
        assert!(reqs[0].url.contains("&client_key=PERSONAL_SECRET"));
        assert!(reqs[2].url.contains("?api_key=PROJECT_SECRET"));
        assert!(!reqs[2].url.contains("client_key="));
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
        for bad in ["", "abc", "tt", "tt12a", "../bad"] {
            assert_eq!(
                no_key.fetch_movie_artwork(bad, &Interrupt::new()),
                Err(MetadataError::InvalidResponse),
                "{bad:?}"
            );
        }
        assert!(is_valid_movie_id("42"));
        assert!(is_valid_movie_id("TT123"));
        assert!(!is_safe_https_url("https://user@assets.fanart.tv/a.png"));
        assert!(!is_safe_https_url("https://:pass@assets.fanart.tv/a.png"));

        http.push_ok("https://webservice.fanart.tv/v3.2/movies/42", b"{bad");
        http.push_ok("https://webservice.fanart.tv/v3.2/tv/42", b"{bad");
        http.push(Err(koma_net::NetError::Offline));
        http.push(Ok(koma_net::HttpResponse {
            status: 429,
            headers: Vec::new(),
            body: Vec::new(),
            final_url: "https://webservice.fanart.tv/v3.2/movies/42".to_owned(),
        }));
        let client = FanartClient::new(&http, ApiKeys::with_built_in(None, Some("PROJ_KEY")));
        assert_eq!(
            client.fetch_movie_artwork("42", &Interrupt::new()),
            Err(MetadataError::InvalidResponse)
        );
        assert_eq!(
            client.fetch_tv_artwork(42, &Interrupt::new()),
            Err(MetadataError::InvalidResponse)
        );
        assert_eq!(
            client.fetch_movie_artwork("42", &Interrupt::new()),
            Err(MetadataError::Network(koma_net::NetError::Offline))
        );
        assert_eq!(
            client.fetch_movie_artwork("42", &Interrupt::new()),
            Err(MetadataError::HttpStatus(429))
        );
        let stop = Interrupt::new();
        stop.trigger();
        assert_eq!(
            client.fetch_movie_artwork("42", &stop),
            Err(MetadataError::Network(koma_net::NetError::Interrupted))
        );
    }
}
