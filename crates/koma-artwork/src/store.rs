//! The store of pictures: fetched, checked, made small enough and kept (ADR-0026, ADR-0029, ADR-0071).

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use koma_core::{Interrupt, KEEP_DETAILS_FOR, Picture, PictureError, PictureStore};
use koma_net::{
    CacheError, DiskCache, HttpClient, HttpRequest, MAX_IMAGE_BYTES, NetError, ProviderId,
};
use url::Url;

use crate::ArtworkError;
use crate::blurhash::encode_blurhash;
use crate::colour::extract_wash_rgb;
use crate::decode::{DecodedImage, decode_whole, shrink};

/// How much the store holds (ADR-0071).
pub const STORE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// A picture of the network that was stored less than this ago is not loaded again.
const RECENT: Duration = Duration::from_hours(24);

/// How long a host that could not be reached is left alone.
const PAUSE: Duration = Duration::from_mins(5);

/// A whole picture, scaled down, with its placeholder and colour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtworkAsset {
    /// The whole picture as RGBA8, at most 200 x 300.
    pub image: DecodedImage,
    /// Compact `BlurHash` placeholder string.
    pub blurhash: String,
    /// Clamped room wash colour (V-28).
    pub wash_rgb: [u8; 3],
}

/// Decodes raw image bytes and takes the placeholder and colour of the whole picture, not of what a card crops.
///
/// Downscales to at most `32 × 32` before computing the `BlurHash` placeholder so large backdrops stay cheap.
///
/// # Errors
/// Returns [`ArtworkError`] when decoding fails or exceeds ADR-0026 limits.
///
/// # Panics
/// Never panics in practice: relies on the invariant that `decode_whole` yields non-empty RGBA8 matching
/// `width * height * 4`.
pub fn process_bytes(bytes: &[u8]) -> Result<ArtworkAsset, ArtworkError> {
    let image = decode_whole(bytes)?;
    let wash_rgb = extract_wash_rgb(&image);
    let thumb = blurhash_thumbnail(&image);
    #[allow(clippy::expect_used)]
    // Invariant: `decode_whole` and `blurhash_thumbnail` yield non-empty RGBA8 matching `width * height * 4`.
    let blurhash = encode_blurhash(&thumb).expect("invariant: decoded RGBA8 encodes to blurhash");
    Ok(ArtworkAsset {
        image,
        blurhash,
        wash_rgb,
    })
}

/// Fetches, checks and keeps pictures (ADR-0026, ADR-0029, ADR-0071).
pub struct Pictures<'a> {
    http: &'a dyn HttpClient,
    store: &'a DiskCache,
    /// How long a host that could not be reached is left alone.
    pause: Duration,
    silent_since: Mutex<HashMap<ProviderId, Instant>>,
}

impl<'a> Pictures<'a> {
    /// Pictures that are loaded with `http` and kept in `store`, which holds [`STORE_BYTES`] in its own folder.
    #[must_use]
    pub fn new(http: &'a dyn HttpClient, store: &'a DiskCache) -> Self {
        Self {
            http,
            store,
            pause: PAUSE,
            silent_since: Mutex::default(),
        }
    }

    #[cfg(test)]
    fn with_pause(mut self, pause: Duration) -> Self {
        self.pause = pause;
        self
    }

    fn silent(&self) -> MutexGuard<'_, HashMap<ProviderId, Instant>> {
        self.silent_since
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Loads from the network, unless the host could not be reached a short time ago.
    fn load(
        &self,
        provider: ProviderId,
        address: &str,
        interrupt: &Interrupt,
    ) -> Result<Vec<u8>, PictureError> {
        if self
            .silent()
            .get(&provider)
            .is_some_and(|since| is_silent(*since, Instant::now(), self.pause))
        {
            return Err(PictureError::Unavailable);
        }
        let request = HttpRequest::get(provider, address).with_max_bytes(MAX_IMAGE_BYTES);
        // Besides the answer: whether the host itself cannot be reached, and not only this picture.
        let (answer, unreachable) = match self.http.send(&request, interrupt) {
            Ok(response) if response.status == 200 => (Ok(response.body), false),
            Ok(response) => {
                let gateway = matches!(response.status, 429 | 502..=504);
                (Err(of_status(response.status)), gateway)
            }
            // The switch for offline mode answers at once: no host was tried.
            Err(NetError::Offline) => return Err(PictureError::Unavailable),
            Err(error) => {
                let kind = of_net(&error);
                let unreachable = kind == PictureError::Unavailable;
                (Err(kind), unreachable)
            }
        };
        if answer.is_ok() {
            self.silent().remove(&provider);
        } else if unreachable {
            self.silent().insert(provider, Instant::now());
        }
        answer
    }
}

impl PictureStore for Pictures<'_> {
    fn keep_url(&self, url: &str, interrupt: &Interrupt) -> Result<Picture, PictureError> {
        if interrupt.is_triggered() {
            return Err(PictureError::Interrupted);
        }
        let (provider, address) = picture_address(url).ok_or(PictureError::Unusable)?;
        let now = SystemTime::now();
        let key = DiskCache::name_of(url);
        // A stored picture that cannot be read any more counts as none.
        let stored = self.store.get_named(&key, now).and_then(|entry| {
            let asset = describe(&entry.body).ok()?;
            Some((picture(key.clone(), asset), entry.stored))
        });
        if let Some((kept, at)) = &stored
            && is_recent(*at, now)
        {
            return Ok(kept.clone());
        }
        let loaded = self
            .load(provider, address.as_str(), interrupt)
            .and_then(|bytes| {
                let (bytes, asset) = prepare(&bytes)?;
                self.store
                    .put(url, 200, &bytes, KEEP_DETAILS_FOR, now)
                    .map_err(|error| unwritten(&error))?;
                Ok(picture(key, asset))
            });
        // A picture that cannot be loaded or written now is still the stored one.
        match loaded {
            Err(PictureError::Unavailable) => stored
                .map(|(kept, _)| kept)
                .ok_or(PictureError::Unavailable),
            answer => answer,
        }
    }

    fn keep_file(&self, bytes: &[u8]) -> Result<Picture, PictureError> {
        if bytes.len() as u64 > MAX_IMAGE_BYTES {
            return Err(PictureError::Unusable);
        }
        let (bytes, asset) = prepare(bytes)?;
        let key = self
            .store
            .put_content(&bytes, Duration::MAX, SystemTime::now())
            .map_err(|error| unwritten(&error))?;
        Ok(picture(key, asset))
    }
}

/// Whose picture an address is, with the address as it was read. Only the two picture hosts are accepted, with `https`
/// and without a user name, password or port: what a file or a server says never chooses another host that is asked
/// first. Only that first address is checked: the HTTP client follows a redirect of the host to any `https` address.
fn picture_address(address: &str) -> Option<(ProviderId, Url)> {
    let url = Url::parse(address).ok()?;
    let provider = match url.host_str()? {
        "image.tmdb.org" => ProviderId::Tmdb,
        "assets.fanart.tv" => ProviderId::Fanart,
        _ => return None,
    };
    let plain = url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none();
    plain.then_some((provider, url))
}

fn is_recent(stored: SystemTime, now: SystemTime) -> bool {
    // An age that cannot be computed counts as old.
    now.duration_since(stored).is_ok_and(|age| age < RECENT)
}

fn is_silent(since: Instant, now: Instant, pause: Duration) -> bool {
    now.saturating_duration_since(since) < pause
}

/// What is stored of a picture, and what stands in for it until it is shown.
fn prepare(bytes: &[u8]) -> Result<(Cow<'_, [u8]>, ArtworkAsset), PictureError> {
    let kept = shrink(bytes)
        .map_err(|_| PictureError::Unusable)?
        .map_or(Cow::Borrowed(bytes), Cow::Owned);
    describe(&kept).map(|asset| (kept, asset))
}

fn describe(bytes: &[u8]) -> Result<ArtworkAsset, PictureError> {
    process_bytes(bytes).map_err(|_| PictureError::Unusable)
}

fn picture(key: String, asset: ArtworkAsset) -> Picture {
    Picture {
        key,
        blurhash: asset.blurhash,
        wash_rgb: asset.wash_rgb,
    }
}

fn unwritten(error: &CacheError) -> PictureError {
    tracing::warn!(error = ?error, "failed to write the picture store");
    PictureError::Unavailable
}

fn of_net(error: &NetError) -> PictureError {
    match error {
        NetError::Interrupted => PictureError::Interrupted,
        NetError::InvalidUrl
        | NetError::SchemeRejected
        | NetError::RedirectDowngrade
        | NetError::TooManyRedirects
        | NetError::BodyTooLarge { .. } => PictureError::Unusable,
        _ => PictureError::Unavailable,
    }
}

fn of_status(status: u16) -> PictureError {
    if status == 429 || (500..600).contains(&status) {
        PictureError::Unavailable
    } else {
        PictureError::Unusable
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::tests::{make_png, padded};
    use image::{ImageBuffer, ImageFormat, Rgba};
    use koma_net::HttpResponse;
    use koma_net::fake::FakeHttpClient;
    use std::io::Cursor;
    use tempfile::TempDir;

    const POSTER: &str = "https://image.tmdb.org/t/p/w780/poster.png";
    const OTHER: &str = "https://image.tmdb.org/t/p/w780/other.png";
    const LOGO: &str = "https://assets.fanart.tv/fanart/logo.png";

    const RED: [u8; 4] = [90, 10, 10, 255];
    const BLUE: [u8; 4] = [10, 10, 90, 255];

    struct Rig {
        dir: TempDir,
        store: DiskCache,
        http: FakeHttpClient,
    }

    fn rig() -> Rig {
        let dir = TempDir::new().unwrap();
        let store = DiskCache::open(&dir.path().join("artwork"), 64 * 1024 * 1024).unwrap();
        Rig {
            dir,
            store,
            http: FakeHttpClient::new(),
        }
    }

    fn png(colour: [u8; 4]) -> Vec<u8> {
        make_png(32, 48, colour)
    }

    fn answer(status: u16, body: Vec<u8>) -> HttpResponse {
        HttpResponse {
            status,
            headers: Vec::new(),
            body,
            final_url: String::new(),
        }
    }

    fn hours_ago(hours: u64) -> SystemTime {
        SystemTime::now() - Duration::from_hours(hours)
    }

    impl Rig {
        fn pictures(&self) -> Pictures<'_> {
            Pictures::new(&self.http, &self.store)
        }

        /// Puts a picture into the store as if it had been loaded `hours` ago.
        fn stored(&self, url: &str, body: &[u8], hours: u64) {
            self.store
                .put(url, 200, body, KEEP_DETAILS_FOR, hours_ago(hours))
                .unwrap();
        }

        fn body_of(&self, url: &str) -> Option<Vec<u8>> {
            self.store
                .get_named(&DiskCache::name_of(url), SystemTime::now())
                .map(|entry| entry.body)
        }

        fn asked(&self) -> Vec<String> {
            self.http.requests().into_iter().map(|r| r.url).collect()
        }

        fn entries(&self) -> usize {
            std::fs::read_dir(self.dir.path().join("artwork"))
                .unwrap()
                .count()
        }
    }

    /// The picture that keeping these bytes under `key` gives.
    fn picture_of(key: String, bytes: &[u8]) -> Picture {
        let asset = process_bytes(bytes).unwrap();
        Picture {
            key,
            blurhash: asset.blurhash,
            wash_rgb: asset.wash_rgb,
        }
    }

    fn of_url(url: &str, bytes: &[u8]) -> Picture {
        picture_of(DiskCache::name_of(url), bytes)
    }

    #[test]
    fn the_store_holds_2_gib() {
        assert_eq!(STORE_BYTES, 2_147_483_648);
    }

    #[test]
    fn a_picture_is_kept_under_its_key() {
        let rig = rig();
        for (url, colour, provider) in [
            (POSTER, RED, ProviderId::Tmdb),
            (LOGO, BLUE, ProviderId::Fanart),
        ] {
            rig.http.push_ok(url, png(colour));
            let picture = rig.pictures().keep_url(url, &Interrupt::new()).unwrap();
            assert_eq!(picture, of_url(url, &png(colour)));
            assert_eq!(rig.body_of(url), Some(png(colour)));
            let request = rig.http.requests().pop().unwrap();
            assert_eq!(
                (request.url.as_str(), request.provider, request.max_bytes),
                (url, provider, MAX_IMAGE_BYTES)
            );
        }
        assert_ne!(of_url(POSTER, &png(RED)).wash_rgb, [10, 10, 90]);
    }

    #[test]
    fn a_picture_from_the_network_is_kept_as_long_as_details() {
        let rig = rig();
        rig.http.push_ok(POSTER, png(RED));
        let key = rig
            .pictures()
            .keep_url(POSTER, &Interrupt::new())
            .unwrap()
            .key;
        let days = |days: u64| SystemTime::now() + Duration::from_hours(days * 24);
        assert!(rig.store.get_named(&key, days(179)).is_some());
        assert!(rig.store.get_named(&key, days(181)).is_none());
    }

    #[test]
    fn a_picture_of_today_is_not_loaded_again() {
        let rig = rig();
        rig.stored(POSTER, &png(RED), 23);
        let kept = rig.pictures().keep_url(POSTER, &Interrupt::new());
        assert_eq!(kept, Ok(of_url(POSTER, &png(RED))));
        assert!(rig.asked().is_empty());
    }

    #[test]
    fn a_picture_of_yesterday_is_loaded_again() {
        // Also one from a clock that ran ahead: its age cannot be told.
        for stored in [hours_ago(25), SystemTime::now() + Duration::from_hours(2)] {
            let rig = rig();
            rig.store
                .put(POSTER, 200, &png(RED), KEEP_DETAILS_FOR, stored)
                .unwrap();
            rig.http.push_ok(POSTER, png(BLUE));
            let kept = rig.pictures().keep_url(POSTER, &Interrupt::new());
            assert_eq!(kept, Ok(of_url(POSTER, &png(BLUE))));
            assert_eq!(rig.body_of(POSTER), Some(png(BLUE)));
        }
    }

    #[test]
    fn a_day_is_the_age_at_which_a_picture_is_loaded_again() {
        let stored = SystemTime::UNIX_EPOCH + Duration::from_hours(1000);
        let after = |secs| stored + Duration::from_secs(secs);
        assert!(is_recent(stored, after(0)));
        assert!(is_recent(stored, after(86_399)));
        assert!(!is_recent(stored, after(86_400)));
        assert!(!is_recent(stored, stored - Duration::from_secs(1)));
    }

    #[test]
    fn an_old_picture_stays_when_loading_fails() {
        for failure in [
            Err(NetError::Offline),
            Err(NetError::Timeout),
            Ok(answer(503, Vec::new())),
        ] {
            let rig = rig();
            rig.stored(POSTER, &png(RED), 48);
            rig.http.push(failure);
            let kept = rig.pictures().keep_url(POSTER, &Interrupt::new());
            assert_eq!(kept, Ok(of_url(POSTER, &png(RED))));
            assert_eq!(rig.asked(), [POSTER]);
        }
        // Not when the picture itself is gone or broken.
        for failure in [
            Ok(answer(404, Vec::new())),
            Ok(answer(200, b"<html>".to_vec())),
            Err(NetError::Interrupted),
        ] {
            let rig = rig();
            rig.stored(POSTER, &png(RED), 48);
            let expected = if failure == Err(NetError::Interrupted) {
                PictureError::Interrupted
            } else {
                PictureError::Unusable
            };
            rig.http.push(failure);
            let kept = rig.pictures().keep_url(POSTER, &Interrupt::new());
            assert_eq!(kept, Err(expected));
            assert_eq!(rig.body_of(POSTER), Some(png(RED)));
        }
    }

    #[test]
    fn a_stored_picture_that_is_broken_counts_as_none() {
        let rig = rig();
        rig.stored(POSTER, &png(RED)[..40], 1);
        rig.http.push_ok(POSTER, png(BLUE));
        let pictures = rig.pictures();
        let kept = pictures.keep_url(POSTER, &Interrupt::new());
        assert_eq!(kept, Ok(of_url(POSTER, &png(BLUE))));
        rig.stored(OTHER, b"not a picture", 48);
        rig.http.push(Err(NetError::Timeout));
        assert_eq!(
            pictures.keep_url(OTHER, &Interrupt::new()),
            Err(PictureError::Unavailable)
        );
    }

    #[test]
    fn only_the_two_picture_hosts_are_asked() {
        let rig = rig();
        let pictures = rig.pictures();
        for bad in [
            "",
            "not a url",
            "data:,x",
            "file:///tmp/poster.png",
            "https://",
            "http://image.tmdb.org/a.png",
            "https://user@image.tmdb.org/a.png",
            "https://:secret@image.tmdb.org/a.png",
            "https://image.tmdb.org:8443/a.png",
            "https://image.tmdb.org.example.test/a.png",
            "https://image.tmdb.org./a.png",
            "https://example.test/a.png",
            "https://api.themoviedb.org/3/movie/1",
            "https://fanart.tv/a.png",
            "https://example.test\\@image.tmdb.org/a.png",
            "https://127.0.0.1/a.png",
        ] {
            // A stored picture does not make a refused address usable.
            rig.stored(bad, &png(RED), 1);
            assert_eq!(
                pictures.keep_url(bad, &Interrupt::new()),
                Err(PictureError::Unusable),
                "{bad:?}"
            );
        }
        assert!(rig.asked().is_empty());
    }

    #[test]
    fn what_is_asked_for_is_what_was_checked() {
        let rig = rig();
        // Other readers of addresses could take the host after the `@`.
        let odd = "https://image.tmdb.org\\@example.test/a.png";
        rig.http.push_ok(odd, png(RED));
        let kept = rig.pictures().keep_url(odd, &Interrupt::new()).unwrap();
        assert_eq!(kept.key, DiskCache::name_of(odd));
        assert_eq!(rig.asked(), ["https://image.tmdb.org/@example.test/a.png"]);
    }

    #[test]
    fn what_is_no_picture_is_not_stored() {
        let mut too_wide = Cursor::new(Vec::new());
        ImageBuffer::from_pixel(8193, 1, Rgba(RED))
            .write_to(&mut too_wide, ImageFormat::Png)
            .unwrap();
        for body in [
            Vec::new(),
            b"<html>not found</html>".to_vec(),
            b"BM\x3a\x00\x00\x00\x00\x00\x00\x00\x36\x00\x00\x00".to_vec(),
            png(RED)[..40].to_vec(),
            too_wide.into_inner(),
        ] {
            let rig = rig();
            rig.http.push_ok(POSTER, body);
            assert_eq!(
                rig.pictures().keep_url(POSTER, &Interrupt::new()),
                Err(PictureError::Unusable)
            );
            assert_eq!(rig.entries(), 0);
        }
    }

    #[test]
    fn each_failure_has_its_kind() {
        let status = |code| Ok(answer(code, png(RED)));
        let unusable = PictureError::Unusable;
        let unavailable = PictureError::Unavailable;
        let text = || "redacted".to_owned();
        let cases = [
            (Err(NetError::Interrupted), PictureError::Interrupted),
            (Err(NetError::InvalidUrl), unusable),
            (Err(NetError::SchemeRejected), unusable),
            (Err(NetError::RedirectDowngrade), unusable),
            (Err(NetError::TooManyRedirects), unusable),
            (Err(NetError::BodyTooLarge { limit: 1 }), unusable),
            (Err(NetError::Offline), unavailable),
            (
                Err(NetError::RateLimited { retry_after: None }),
                unavailable,
            ),
            (Err(NetError::Timeout), unavailable),
            (Err(NetError::Tls), unavailable),
            (Err(NetError::Protocol(text())), unavailable),
            (Err(NetError::Transport(text())), unavailable),
            (status(201), unusable),
            (status(204), unusable),
            (status(302), unusable),
            (status(304), unusable),
            (status(400), unusable),
            (status(401), unusable),
            (status(403), unusable),
            (status(404), unusable),
            (status(428), unusable),
            (status(429), unavailable),
            (status(499), unusable),
            (status(500), unavailable),
            (status(503), unavailable),
            (status(599), unavailable),
            (status(600), unusable),
        ];
        for (failure, expected) in cases {
            let rig = rig();
            let shown = format!("{failure:?}");
            rig.http.push(failure);
            assert_eq!(
                rig.pictures().keep_url(POSTER, &Interrupt::new()),
                Err(expected),
                "{shown}"
            );
            assert_eq!(rig.entries(), 0);
        }
    }

    #[test]
    fn an_interrupt_asks_nobody() {
        let rig = rig();
        rig.stored(POSTER, &png(RED), 1);
        let stop = Interrupt::new();
        stop.trigger();
        for url in [POSTER, OTHER] {
            assert_eq!(
                rig.pictures().keep_url(url, &stop),
                Err(PictureError::Interrupted)
            );
        }
        assert!(rig.asked().is_empty());
    }

    #[test]
    fn a_local_picture_is_kept_by_its_content() {
        let rig = rig();
        let bytes = png(RED);
        let picture = rig.pictures().keep_file(&bytes).unwrap();
        let entry = rig
            .store
            .get_named(&picture.key, SystemTime::now())
            .unwrap();
        assert_eq!(entry.body, bytes);
        // The name is that of the bytes, as the store itself gives it.
        let name = rig
            .store
            .put_content(&bytes, Duration::MAX, SystemTime::now())
            .unwrap();
        assert_eq!(picture, picture_of(name, &bytes));
        assert_eq!(rig.entries(), 1);
        assert!(rig.asked().is_empty());
    }

    #[test]
    fn a_local_picture_does_not_expire() {
        let rig = rig();
        let key = rig.pictures().keep_file(&png(RED)).unwrap().key;
        let later = SystemTime::now() + Duration::from_hours(200 * 24);
        rig.store.sweep(later, &Interrupt::new()).unwrap();
        assert!(rig.store.get_named(&key, later).is_some());
    }

    #[test]
    fn a_local_file_that_is_no_picture_is_not_stored() {
        let rig = rig();
        let limit = usize::try_from(MAX_IMAGE_BYTES).unwrap();
        for bytes in [
            Vec::new(),
            b"<movie/>".to_vec(),
            png(RED)[..40].to_vec(),
            padded(png(RED), limit + 1),
        ] {
            assert_eq!(
                rig.pictures().keep_file(&bytes),
                Err(PictureError::Unusable)
            );
        }
        assert_eq!(rig.entries(), 0);
        // At the limit it is a picture, and it is made smaller.
        let kept = rig.pictures().keep_file(&padded(png(RED), limit)).unwrap();
        let entry = rig.store.get_named(&kept.key, SystemTime::now()).unwrap();
        assert!(entry.body.len() < 2048);
    }

    #[test]
    fn a_large_picture_is_stored_smaller() {
        let large = padded(make_png(1921, 16, RED), 4096 * 4);
        let smaller = shrink(&large).unwrap().unwrap();
        let rig = rig();
        rig.http.push_ok(POSTER, large.clone());
        let loaded = rig.pictures().keep_url(POSTER, &Interrupt::new()).unwrap();
        assert_eq!(rig.body_of(POSTER), Some(smaller.clone()));
        assert_eq!(loaded, of_url(POSTER, &smaller));
        let local = rig.pictures().keep_file(&large).unwrap();
        let entry = rig.store.get_named(&local.key, SystemTime::now()).unwrap();
        assert_eq!(entry.body, smaller);
        assert_eq!(local.key, {
            let name = rig
                .store
                .put_content(&smaller, Duration::MAX, SystemTime::now());
            name.unwrap()
        });
    }

    #[test]
    fn a_host_that_timed_out_is_left_alone() {
        let rig = rig();
        let pictures = rig.pictures();
        assert_eq!(pictures.pause, Duration::from_mins(5));
        rig.stored(LOGO, &png(BLUE), 48);
        rig.http.push(Err(NetError::Timeout));
        for url in [POSTER, OTHER] {
            assert_eq!(
                pictures.keep_url(url, &Interrupt::new()),
                Err(PictureError::Unavailable)
            );
        }
        assert_eq!(rig.asked(), [POSTER]);
        // The other host is still asked, and then it is silent too.
        rig.http.push(Ok(answer(503, Vec::new())));
        assert_eq!(
            pictures.keep_url(LOGO, &Interrupt::new()),
            Ok(of_url(LOGO, &png(BLUE)))
        );
        assert_eq!(
            pictures.keep_url(LOGO, &Interrupt::new()),
            Ok(of_url(LOGO, &png(BLUE)))
        );
        assert_eq!(rig.asked(), [POSTER, LOGO]);
        // What the store has is still used.
        rig.stored(OTHER, &png(RED), 48);
        assert_eq!(
            pictures.keep_url(OTHER, &Interrupt::new()),
            Ok(of_url(OTHER, &png(RED)))
        );
        assert_eq!(rig.asked(), [POSTER, LOGO]);
    }

    #[test]
    fn after_the_pause_it_is_asked_again() {
        let rig = rig();
        let pictures = rig.pictures().with_pause(Duration::ZERO);
        rig.http.push(Err(NetError::Timeout));
        rig.http.push_ok(POSTER, png(RED));
        assert_eq!(
            pictures.keep_url(POSTER, &Interrupt::new()),
            Err(PictureError::Unavailable)
        );
        assert!(pictures.silent().contains_key(&ProviderId::Tmdb));
        assert!(pictures.keep_url(POSTER, &Interrupt::new()).is_ok());
        assert!(pictures.silent().is_empty(), "a success removes the note");
    }

    #[test]
    fn the_pause_ends_at_its_length() {
        let since = Instant::now();
        let pause = Duration::from_mins(5);
        let after = |millis| since + Duration::from_millis(millis);
        assert!(is_silent(since, after(0), pause));
        assert!(is_silent(since, after(299_999), pause));
        assert!(!is_silent(since, after(300_000), pause));
    }

    #[test]
    fn what_tells_nothing_about_the_host_silences_none() {
        for failure in [
            Ok(answer(404, Vec::new())),
            Ok(answer(200, b"<html>".to_vec())),
            Err(NetError::TooManyRedirects),
            Err(NetError::Offline),
            Err(NetError::Interrupted),
        ] {
            let rig = rig();
            let pictures = rig.pictures();
            rig.http.push(failure);
            rig.http.push_ok(OTHER, png(RED));
            assert!(pictures.keep_url(POSTER, &Interrupt::new()).is_err());
            assert!(pictures.keep_url(OTHER, &Interrupt::new()).is_ok());
        }
    }

    /// Puts a folder where the stored picture of `target` is while it is asked for, so that it cannot be written.
    struct Blocking<'a> {
        inner: &'a FakeHttpClient,
        target: std::path::PathBuf,
    }

    impl HttpClient for Blocking<'_> {
        fn send(
            &self,
            request: &HttpRequest,
            interrupt: &Interrupt,
        ) -> Result<HttpResponse, NetError> {
            std::fs::remove_file(&self.target).unwrap();
            std::fs::create_dir(&self.target).unwrap();
            self.inner.send(request, interrupt)
        }
    }

    #[test]
    fn a_picture_that_cannot_be_written_again_stays_the_stored_one() {
        let rig = rig();
        rig.stored(POSTER, &png(BLUE), 48);
        rig.http.push_ok(POSTER, png(RED));
        let name = format!("{}.cache", DiskCache::name_of(POSTER));
        let http = Blocking {
            inner: &rig.http,
            target: rig.dir.path().join("artwork").join(name),
        };
        let pictures = Pictures::new(&http, &rig.store);
        assert_eq!(
            pictures.keep_url(POSTER, &Interrupt::new()),
            Ok(of_url(POSTER, &png(BLUE)))
        );
        assert_eq!(rig.asked(), [POSTER]);
    }

    #[test]
    fn only_some_answers_leave_a_host_alone() {
        for (status, alone) in [
            (428, false),
            (429, true),
            (500, false),
            (501, false),
            (502, true),
            (503, true),
            (504, true),
            (505, false),
            (599, false),
        ] {
            let rig = rig();
            let pictures = rig.pictures();
            rig.http.push(Ok(answer(status, Vec::new())));
            rig.http.push_ok(OTHER, png(RED));
            assert!(pictures.keep_url(POSTER, &Interrupt::new()).is_err());
            let next = pictures.keep_url(OTHER, &Interrupt::new());
            assert_eq!(next.is_err(), alone, "{status}");
            assert_eq!(rig.asked().len(), if alone { 1 } else { 2 }, "{status}");
        }
    }

    #[test]
    fn a_full_disk_is_unavailable() {
        let rig = rig();
        let pictures = rig.pictures();
        // A file in the place of the folder: nothing can be written there.
        let folder = rig.dir.path().join("artwork");
        std::fs::remove_dir_all(&folder).unwrap();
        std::fs::write(&folder, b"x").unwrap();
        for _ in 0..2 {
            rig.http.push_ok(POSTER, png(RED));
            assert_eq!(
                pictures.keep_url(POSTER, &Interrupt::new()),
                Err(PictureError::Unavailable)
            );
        }
        assert_eq!(rig.asked(), [POSTER, POSTER]);
        assert_eq!(
            pictures.keep_file(&png(RED)),
            Err(PictureError::Unavailable)
        );
    }

    #[test]
    fn the_placeholder_and_colour_see_the_whole_picture() {
        // A backdrop with coloured outer thirds. A poster's box would show the green middle only.
        let wide = ImageBuffer::from_fn(480, 270, |x, _| {
            Rgba(match x / 160 {
                0 => [90u8, 0, 0, 255],
                1 => [0, 90, 0, 255],
                _ => [0, 0, 90, 255],
            })
        });
        let mut bytes = Cursor::new(Vec::new());
        wide.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let rig = rig();
        let picture = rig.pictures().keep_file(&bytes.into_inner()).unwrap();
        for channel in picture.wash_rgb {
            assert!((28..=32).contains(&channel), "{:?}", picture.wash_rgb);
        }
        let blur = crate::blurhash::decode_blurhash(&picture.blurhash, 3, 1).unwrap();
        let (left, right) = (&blur.rgba[0..4], &blur.rgba[8..12]);
        assert!(left[0] > left[2], "red on the left: {left:?} {right:?}");
        assert!(right[2] > right[0], "blue on the right: {left:?} {right:?}");
    }

    #[test]
    fn blurhash_thumbnail_downscales_cleanly() {
        // Small image (<= 32x32) skips thumbnail downscaling; wide 64x32 image samples cleanly to 32x16.
        let mut small_png = Cursor::new(Vec::new());
        ImageBuffer::from_pixel(16, 16, Rgba([10u8, 20, 30, 255]))
            .write_to(&mut small_png, ImageFormat::Png)
            .unwrap();
        assert_eq!(
            process_bytes(&small_png.into_inner()).unwrap().image.width,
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
}
