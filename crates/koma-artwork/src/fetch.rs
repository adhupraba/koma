//! Cached HTTPS artwork pipeline combining fetch, bounded decode/resize, `BlurHash`, and wash colour extraction.

use std::time::{Duration, SystemTime};

use koma_core::Interrupt;
use koma_net::{DiskCache, HttpClient, HttpRequest, MAX_IMAGE_BYTES, NetError, ProviderId};
use url::Url;

use crate::ArtworkError;
use crate::blurhash::encode_blurhash;
use crate::colour::extract_wash_rgb;
use crate::decode::{DecodedImage, SizeBucket, decode_and_resize};

/// Default disk-cache TTL for remote artwork bytes (7 days).
pub const ARTWORK_CACHE_TTL: Duration = Duration::from_hours(168);

/// Fully processed artwork ready for GPU upload and placeholder display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtworkAsset {
    /// Decoded and downscaled RGBA8 image.
    pub image: DecodedImage,
    /// Compact `BlurHash` placeholder string.
    pub blurhash: String,
    /// Clamped dominant artwork colour for room wash mixing (V-28).
    pub wash_rgb: [u8; 3],
}

/// Fetches, caches, decodes, and summarises artwork over [`koma_net::HttpClient`] (ADR-0026, ADR-0029).
pub struct ArtworkPipeline<'a> {
    http: &'a dyn HttpClient,
    cache: Option<&'a DiskCache>,
}

impl<'a> ArtworkPipeline<'a> {
    /// Creates a pipeline without a disk cache.
    #[must_use]
    pub fn new(http: &'a dyn HttpClient) -> Self {
        Self { http, cache: None }
    }

    /// Attaches an on-disk cache storing raw image bytes under SHA-256 keys.
    #[must_use]
    pub const fn with_cache(mut self, cache: &'a DiskCache) -> Self {
        self.cache = Some(cache);
        self
    }

    /// Processes raw image bytes (local file or cached download) into an [`ArtworkAsset`].
    ///
    /// # Errors
    /// Returns [`ArtworkError`] when decoding fails or exceeds ADR-0026 limits.
    ///
    /// # Panics
    /// Never panics in practice: relies on the invariant that `decode_and_resize` yields non-empty RGBA8 matching
    /// `width * height * 4`.
    pub fn process_bytes(
        bytes: &[u8],
        bucket: SizeBucket,
        scale: f32,
    ) -> Result<ArtworkAsset, ArtworkError> {
        let image = decode_and_resize(bytes, bucket, scale)?;
        #[allow(clippy::expect_used)]
        // Invariant: `decode_and_resize` returns non-empty RGBA8 matching `width * height * 4` and components are 4x3.
        let blurhash =
            encode_blurhash(&image).expect("invariant: decoded RGBA8 encodes to blurhash");
        let wash_rgb = extract_wash_rgb(&image);
        Ok(ArtworkAsset {
            image,
            blurhash,
            wash_rgb,
        })
    }

    /// Fetches a remote HTTPS artwork URL (or reads it from `cache`), then decodes, resizes, computes its
    /// `BlurHash`, and extracts its clamped room wash colour.
    ///
    /// # Errors
    /// Returns [`ArtworkError`] on invalid/non-HTTPS URL, interruption, network error, non-200 HTTP status, or
    /// invalid/oversized image data.
    pub fn fetch_remote(
        &self,
        provider: ProviderId,
        url: &str,
        bucket: SizeBucket,
        scale: f32,
        interrupt: &Interrupt,
    ) -> Result<ArtworkAsset, ArtworkError> {
        if interrupt.is_triggered() {
            return Err(ArtworkError::Network(NetError::Interrupted));
        }
        if !is_safe_https_url(url) {
            return Err(ArtworkError::InvalidUrl);
        }
        let now = SystemTime::now();
        if let Some(disk) = self.cache
            && let Some(entry) = disk.get(url, now)
        {
            return Self::process_bytes(&entry.body, bucket, scale);
        }
        let request = HttpRequest::get(provider, url).with_max_bytes(MAX_IMAGE_BYTES);
        let response = self.http.send(&request, interrupt)?;
        if response.status != 200 {
            return Err(ArtworkError::HttpStatus(response.status));
        }
        if let Some(disk) = self.cache
            && let Err(err) = disk.put(url, response.status, &response.body, ARTWORK_CACHE_TTL, now)
        {
            tracing::warn!(error = ?err, "failed to write artwork cache entry");
        }
        Self::process_bytes(&response.body, bucket, scale)
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, ImageFormat, Rgba};
    use koma_net::HttpResponse;
    use koma_net::fake::FakeHttpClient;
    use std::io::Cursor;
    use tempfile::TempDir;

    fn sample_png() -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        ImageBuffer::from_pixel(32, 48, Rgba([200u8, 100, 50, 255]))
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn fetches_caches_processes_and_validates_urls() {
        let dir = TempDir::new().unwrap();
        let cache = DiskCache::open(dir.path(), 4 * 1024 * 1024).unwrap();
        let http = FakeHttpClient::new();
        let url = "https://image.tmdb.org/t/p/w780/poster.png";
        let png = sample_png();
        http.push_ok(url, png.clone());

        let pipe = ArtworkPipeline::new(&http).with_cache(&cache);
        let asset = pipe
            .fetch_remote(
                ProviderId::Tmdb,
                url,
                SizeBucket::Shelf,
                1.0,
                &Interrupt::new(),
            )
            .unwrap();
        assert_eq!((asset.image.width, asset.image.height), (32, 48));
        assert!(!asset.blurhash.is_empty());

        // Second fetch hits disk cache.
        let cached = pipe
            .fetch_remote(
                ProviderId::Tmdb,
                url,
                SizeBucket::Shelf,
                1.0,
                &Interrupt::new(),
            )
            .unwrap();
        assert_eq!(cached, asset);
        assert_eq!(http.requests().len(), 1);
        assert_eq!(http.requests()[0].max_bytes, MAX_IMAGE_BYTES);

        // Unsafe URLs rejected before network.
        for bad in [
            "not-a-url",
            "http://image.tmdb.org/a.png",
            "https://",
            "https://user@image.tmdb.org/a.png",
            "https://:pass@image.tmdb.org/a.png",
        ] {
            assert_eq!(
                pipe.fetch_remote(
                    ProviderId::Tmdb,
                    bad,
                    SizeBucket::Shelf,
                    1.0,
                    &Interrupt::new()
                ),
                Err(ArtworkError::InvalidUrl),
                "{bad:?}"
            );
        }

        // Interrupt checked before URL/cache/network.
        let stop = Interrupt::new();
        stop.trigger();
        assert_eq!(
            pipe.fetch_remote(ProviderId::Tmdb, url, SizeBucket::Shelf, 1.0, &stop),
            Err(ArtworkError::Network(NetError::Interrupted))
        );

        // HTTP error and offline error propagation.
        http.push(Ok(HttpResponse {
            status: 404,
            headers: Vec::new(),
            body: Vec::new(),
            final_url: "https://image.tmdb.org/t/p/w780/missing.png".to_owned(),
        }));
        http.push(Err(NetError::Offline));
        let miss = "https://image.tmdb.org/t/p/w780/missing.png";
        assert_eq!(
            pipe.fetch_remote(
                ProviderId::Tmdb,
                miss,
                SizeBucket::Shelf,
                1.0,
                &Interrupt::new()
            ),
            Err(ArtworkError::HttpStatus(404))
        );
        assert_eq!(
            pipe.fetch_remote(
                ProviderId::Tmdb,
                miss,
                SizeBucket::Shelf,
                1.0,
                &Interrupt::new()
            ),
            Err(ArtworkError::Network(NetError::Offline))
        );
        assert_eq!(
            ArtworkPipeline::process_bytes(b"corrupt", SizeBucket::Shelf, 1.0),
            Err(ArtworkError::InvalidImage)
        );
        drop(cache);
        drop(dir);
    }

    #[test]
    fn tolerates_cache_write_error() {
        let dir = TempDir::new().unwrap();
        let sub = dir.path().join("cache");
        let cache = DiskCache::open(&sub, 4 * 1024 * 1024).unwrap();
        std::fs::remove_dir_all(&sub).unwrap();
        let http = FakeHttpClient::new();
        let url = "https://image.tmdb.org/t/p/w780/p.png";
        http.push_ok(url, sample_png());
        let pipe = ArtworkPipeline::new(&http).with_cache(&cache);
        assert!(
            pipe.fetch_remote(
                ProviderId::Tmdb,
                url,
                SizeBucket::Shelf,
                1.0,
                &Interrupt::new()
            )
            .is_ok()
        );
        drop(cache);
        drop(dir);
    }
}
