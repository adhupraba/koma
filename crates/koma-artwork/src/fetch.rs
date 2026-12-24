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
    /// Downscales to at most `32 × 32` before computing the `BlurHash` placeholder so large backdrops stay cheap.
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
        let wash_rgb = extract_wash_rgb(&image);
        let thumb = blurhash_thumbnail(&image);
        #[allow(clippy::expect_used)]
        // Invariant: `decode_and_resize` and `blurhash_thumbnail` yield non-empty RGBA8 matching `width * height * 4`.
        let blurhash =
            encode_blurhash(&thumb).expect("invariant: decoded RGBA8 encodes to blurhash");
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
        let asset = Self::process_bytes(&response.body, bucket, scale)?;
        if let Some(disk) = self.cache
            && let Err(err) = disk.put(url, response.status, &response.body, ARTWORK_CACHE_TTL, now)
        {
            tracing::warn!(error = ?err, "failed to write artwork cache entry");
        }
        Ok(asset)
    }
}

const BLURHASH_MAX_DIM: u32 = 32;

fn blurhash_thumbnail(image: &DecodedImage) -> DecodedImage {
    if image.width.saturating_sub(BLURHASH_MAX_DIM) == 0
        && image.height.saturating_sub(BLURHASH_MAX_DIM) == 0
    {
        return image.clone();
    }
    let scale = f64::from(BLURHASH_MAX_DIM) / f64::from(image.width.max(image.height));
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    // Guarded: `scale` lies in `(0.0, 1.0]` and max dimension is at most `MAX_IMAGE_DIM`.
    let tw = ((f64::from(image.width) * scale).round() as u32).clamp(1, BLURHASH_MAX_DIM);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    // Guarded: `scale` lies in `(0.0, 1.0]` and max dimension is at most `MAX_IMAGE_DIM`.
    let th = ((f64::from(image.height) * scale).round() as u32).clamp(1, BLURHASH_MAX_DIM);
    let total = usize::try_from(tw)
        .ok()
        .and_then(|w| usize::try_from(th).ok().and_then(|h| w.checked_mul(h)))
        .and_then(|px| px.checked_mul(4))
        .unwrap_or(0);
    let mut rgba = vec![0u8; total];
    for ty in 0..th {
        let sy = (u64::from(ty) * u64::from(image.height)) / u64::from(th);
        for tx in 0..tw {
            let sx = (u64::from(tx) * u64::from(image.width)) / u64::from(tw);
            let src = usize::try_from((sy * u64::from(image.width) + sx) * 4).unwrap_or(0);
            let dst =
                usize::try_from((u64::from(ty) * u64::from(tw) + u64::from(tx)) * 4).unwrap_or(0);
            rgba[dst..dst + 4].copy_from_slice(&image.rgba[src..src + 4]);
        }
    }
    DecodedImage {
        width: tw,
        height: th,
        rgba,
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

        // Invalid HTTP 200 body must NOT be cached; next fetch retries and succeeds.
        let poison = "https://image.tmdb.org/t/p/w780/retry.png";
        http.push_ok(poison, b"<html>error</html>");
        http.push_ok(poison, png);
        assert_eq!(
            pipe.fetch_remote(
                ProviderId::Tmdb,
                poison,
                SizeBucket::Shelf,
                1.0,
                &Interrupt::new()
            ),
            Err(ArtworkError::InvalidImage)
        );
        assert!(
            pipe.fetch_remote(
                ProviderId::Tmdb,
                poison,
                SizeBucket::Shelf,
                1.0,
                &Interrupt::new()
            )
            .is_ok()
        );
        assert_eq!(http.requests().len(), 3);
        drop(cache);
        drop(dir);
    }

    #[test]
    fn blurhash_thumbnail_downscales_cleanly() {
        // Small image (<= 32x32) skips thumbnail downscaling; wide 64x32 image samples cleanly to 32x16.
        let mut small_png = Cursor::new(Vec::new());
        ImageBuffer::from_pixel(16, 16, Rgba([10u8, 20, 30, 255]))
            .write_to(&mut small_png, ImageFormat::Png)
            .unwrap();
        assert_eq!(
            ArtworkPipeline::process_bytes(&small_png.into_inner(), SizeBucket::Shelf, 1.0)
                .unwrap()
                .image
                .width,
            16
        );
        let wide_img = DecodedImage {
            width: 64,
            height: 32,
            rgba: (0..32)
                .flat_map(|y| {
                    (0..64).flat_map(move |x| {
                        let v = if x < 32 { 0 } else { 200 };
                        let g = if y < 16 { 0 } else { 150 };
                        [v, g, 50, 255]
                    })
                })
                .collect(),
        };
        let thumb = blurhash_thumbnail(&wide_img);
        assert_eq!((thumb.width, thumb.height), (32, 16));
        assert_eq!(&thumb.rgba[0..4], &[0, 0, 50, 255]);
        assert_eq!(&thumb.rgba[31 * 4..32 * 4], &[200, 0, 50, 255]);
        let row_end = 15 * 32 * 4;
        assert_eq!(&thumb.rgba[row_end..row_end + 4], &[0, 150, 50, 255]);
        let tall_img = DecodedImage {
            width: 16,
            height: 64,
            rgba: vec![40; 16 * 64 * 4],
        };
        let tall_thumb = blurhash_thumbnail(&tall_img);
        assert_eq!((tall_thumb.width, tall_thumb.height), (8, 32));
        assert_eq!(
            blurhash_thumbnail(&DecodedImage {
                width: 32,
                height: 16,
                rgba: vec![0; 32 * 16 * 4]
            })
            .width,
            32
        );
    }

    #[test]
    fn validates_urls_interrupts_and_http_errors() {
        let http = FakeHttpClient::new();
        let pipe = ArtworkPipeline::new(&http);
        let url = "https://image.tmdb.org/t/p/w780/poster.png";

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
