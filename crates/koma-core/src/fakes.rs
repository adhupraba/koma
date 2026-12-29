//! In-memory fakes of `koma-core`'s traits, for tests in this crate and, behind the `fakes` feature, in others.

use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::sync::{Mutex, MutexGuard, PoisonError};

use sha2::{Digest, Sha256};

use crate::{
    Details, DetailsRequest, DetailsSource, Entry, FileStat, Interrupt, MatchItemKind, MediaProbe,
    MediaSource, NfoHint, Picture, PictureError, PictureStore, ProbeError, ProbeInfo, RandomAccess,
    SearchCandidate, SearchError, SearchKind, SourceError, TitleSearch, TmdbId, VPath,
};

/// A [`RandomAccess`] over bytes in memory, with optional short reads and an injected failure.
#[derive(Debug)]
pub struct MemoryRandomAccess {
    data: Vec<u8>,
    interrupt: Interrupt,
    max_read: Option<NonZeroUsize>,
    failure: Option<(u64, SourceError)>,
}

impl MemoryRandomAccess {
    /// A stream over `data` that stops while `interrupt` is triggered.
    #[must_use]
    pub fn new(data: Vec<u8>, interrupt: Interrupt) -> MemoryRandomAccess {
        MemoryRandomAccess {
            data,
            interrupt,
            max_read: None,
            failure: None,
        }
    }

    /// Returns at most `max` bytes per read, to exercise short reads.
    #[must_use]
    pub fn with_max_read(self, max: NonZeroUsize) -> MemoryRandomAccess {
        MemoryRandomAccess {
            max_read: Some(max),
            ..self
        }
    }

    /// Fails a read that starts at `offset` with `error`; a read that would cross `offset` stops just before it.
    #[must_use]
    pub fn failing_at(self, offset: u64, error: SourceError) -> MemoryRandomAccess {
        MemoryRandomAccess {
            failure: Some((offset, error)),
            ..self
        }
    }
}

impl RandomAccess for MemoryRandomAccess {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
        if self.interrupt.is_triggered() {
            return Err(SourceError::Interrupted);
        }
        let Some(rest) = usize::try_from(offset)
            .ok()
            .and_then(|start| self.data.get(start..))
        else {
            return Ok(0);
        };
        let mut count = buf.len().min(rest.len());
        if let Some(max) = self.max_read {
            count = count.min(max.get());
        }
        if let Some((at, error)) = self.failure {
            match at.checked_sub(offset) {
                Some(0) => return Err(error),
                Some(distance) => {
                    count = count.min(usize::try_from(distance).unwrap_or(usize::MAX));
                }
                None => {}
            }
        }
        for (target, byte) in buf.iter_mut().zip(rest).take(count) {
            *target = *byte;
        }
        Ok(count)
    }

    fn size(&self) -> Option<u64> {
        u64::try_from(self.data.len()).ok()
    }
}

type DirResult = Result<Vec<(Entry, Option<FileStat>)>, SourceError>;

/// An in-memory [`MediaSource`] for tests.
#[derive(Clone, Debug, Default)]
pub struct MemorySource {
    dirs: BTreeMap<Option<String>, DirResult>,
    files: BTreeMap<String, Vec<u8>>,
}

impl MemorySource {
    /// An empty source with no listed directories and no files.
    #[must_use]
    pub fn new() -> MemorySource {
        MemorySource::default()
    }

    /// Sets the listing returned for `dir` (`None` for the root).
    #[must_use]
    pub fn with_dir(
        mut self,
        dir: Option<&str>,
        entries: Vec<(Entry, Option<FileStat>)>,
    ) -> MemorySource {
        self.dirs.insert(dir.map(str::to_owned), Ok(entries));
        self
    }

    /// Makes listing `dir` (`None` for the root) fail with `error`.
    #[must_use]
    pub fn with_dir_error(mut self, dir: Option<&str>, error: SourceError) -> MemorySource {
        self.dirs.insert(dir.map(str::to_owned), Err(error));
        self
    }

    /// Adds a readable file at `path`.
    #[must_use]
    pub fn with_file(mut self, path: &str, data: Vec<u8>) -> MemorySource {
        self.files.insert(path.to_owned(), data);
        self
    }
}

impl MediaSource for MemorySource {
    fn list_with_stat(
        &self,
        dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError> {
        let key = dir.map(|path| path.path().to_owned());
        self.dirs
            .get(&key)
            .cloned()
            .unwrap_or(Err(SourceError::NotFound))
    }

    fn open(
        &self,
        path: &VPath,
        interrupt: Interrupt,
    ) -> Result<Box<dyn RandomAccess>, SourceError> {
        let data = self.files.get(path.path()).ok_or(SourceError::NotFound)?;
        Ok(Box::new(MemoryRandomAccess::new(data.clone(), interrupt)))
    }
}

/// An in-memory [`MediaProbe`] for tests. Keys entries by [`VPath::path`] only, ignoring [`VPath::source`].
#[derive(Clone, Debug, Default)]
pub struct FakeProbe {
    results: BTreeMap<String, Result<ProbeInfo, ProbeError>>,
}

impl FakeProbe {
    /// An empty fake probe that reports [`SourceError::NotFound`] for every path.
    #[must_use]
    pub fn new() -> FakeProbe {
        FakeProbe::default()
    }

    /// Configures a successful probe result for `path`.
    #[must_use]
    pub fn with_probe(mut self, path: &str, info: ProbeInfo) -> FakeProbe {
        self.results.insert(path.to_owned(), Ok(info));
        self
    }

    /// Configures a probe error for `path`.
    #[must_use]
    pub fn with_error(mut self, path: &str, error: ProbeError) -> FakeProbe {
        self.results.insert(path.to_owned(), Err(error));
        self
    }
}

impl MediaProbe for FakeProbe {
    fn probe(
        &self,
        _source: &dyn MediaSource,
        path: &VPath,
        interrupt: &Interrupt,
    ) -> Result<ProbeInfo, ProbeError> {
        if interrupt.is_triggered() {
            return Err(ProbeError::Source(SourceError::Interrupted));
        }
        self.results
            .get(path.path())
            .cloned()
            .unwrap_or(Err(ProbeError::Source(SourceError::NotFound)))
    }
}

type SearchKey = (String, Option<u16>, bool);

/// An in-memory [`TitleSearch`] for tests.
#[derive(Clone, Debug, Default)]
pub struct FakeSearch {
    results: BTreeMap<SearchKey, Result<Vec<SearchCandidate>, SearchError>>,
}

impl FakeSearch {
    /// An empty fake search that returns no candidates for every query.
    #[must_use]
    pub fn new() -> FakeSearch {
        FakeSearch::default()
    }

    /// Configures the candidates returned for `(title, year, kind)`.
    #[must_use]
    pub fn with_results(
        mut self,
        title: &str,
        year: Option<u16>,
        kind: SearchKind,
        candidates: Vec<SearchCandidate>,
    ) -> FakeSearch {
        self.results.insert(
            (title.to_owned(), year, kind == SearchKind::Show),
            Ok(candidates),
        );
        self
    }

    /// Configures an error returned for `(title, year, kind)`.
    #[must_use]
    pub fn with_error(
        mut self,
        title: &str,
        year: Option<u16>,
        kind: SearchKind,
        error: SearchError,
    ) -> FakeSearch {
        self.results.insert(
            (title.to_owned(), year, kind == SearchKind::Show),
            Err(error),
        );
        self
    }
}

impl TitleSearch for FakeSearch {
    fn search(
        &self,
        title: &str,
        year: Option<u16>,
        kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<Vec<SearchCandidate>, SearchError> {
        if interrupt.is_triggered() {
            return Err(SearchError::Interrupted);
        }
        let key = (title.to_owned(), year, kind == SearchKind::Show);
        self.results.get(&key).cloned().unwrap_or(Ok(Vec::new()))
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a [`FakeDetails`] was asked in one call of [`DetailsSource::details`]: every field of the request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeenRequest {
    /// The kind of the item.
    pub kind: MatchItemKind,
    /// Its match.
    pub id: Option<TmdbId>,
    /// Whether the user chose the match.
    pub chosen: bool,
    /// Whether no provider was to be asked.
    pub local_only: bool,
    /// The content of the NFO file.
    pub nfo: Option<Vec<u8>>,
}

/// An in-memory [`DetailsSource`] for tests. A request that asks no provider, with `local_only` or without an id, is
/// answered by what was set for no id and fails only when interrupted, as the trait promises.
#[derive(Debug, Default)]
pub struct FakeDetails {
    answers: Vec<(MatchItemKind, Option<TmdbId>, Details)>,
    hints: Vec<(Vec<u8>, NfoHint)>,
    error: Option<SearchError>,
    requests: Mutex<Vec<SeenRequest>>,
    hints_asked: Mutex<Vec<(Vec<u8>, SearchKind)>>,
}

impl FakeDetails {
    /// A fake that knows nothing.
    #[must_use]
    pub fn new() -> FakeDetails {
        FakeDetails::default()
    }

    /// Answers with `details` for an item of `kind` with the match `id`.
    #[must_use]
    pub fn with_details(
        mut self,
        kind: MatchItemKind,
        id: Option<TmdbId>,
        details: Details,
    ) -> FakeDetails {
        self.answers.push((kind, id, details));
        self
    }

    /// Answers with `hint` for an NFO file of these bytes.
    #[must_use]
    pub fn with_hint(mut self, nfo: &[u8], hint: NfoHint) -> FakeDetails {
        self.hints.push((nfo.to_vec(), hint));
        self
    }

    /// Fails every hint, and every request that asks a provider, with `error`.
    #[must_use]
    pub fn with_error(mut self, error: SearchError) -> FakeDetails {
        self.error = Some(error);
        self
    }

    /// The calls of [`DetailsSource::details`], in their order.
    #[must_use]
    pub fn requests(&self) -> Vec<SeenRequest> {
        locked(&self.requests).clone()
    }

    /// The calls of [`DetailsSource::hint`], in their order.
    #[must_use]
    pub fn hints_asked(&self) -> Vec<(Vec<u8>, SearchKind)> {
        locked(&self.hints_asked).clone()
    }
}

impl DetailsSource for FakeDetails {
    fn hint(
        &self,
        nfo: &[u8],
        kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<NfoHint, SearchError> {
        if interrupt.is_triggered() {
            return Err(SearchError::Interrupted);
        }
        locked(&self.hints_asked).push((nfo.to_vec(), kind));
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        let set = self.hints.iter().find(|(bytes, _)| bytes == nfo);
        Ok(set.map(|(_, hint)| hint.clone()).unwrap_or_default())
    }

    fn details(
        &self,
        request: &DetailsRequest<'_>,
        interrupt: &Interrupt,
    ) -> Result<Details, SearchError> {
        if interrupt.is_triggered() {
            return Err(SearchError::Interrupted);
        }
        locked(&self.requests).push(SeenRequest {
            kind: request.kind,
            id: request.id,
            chosen: request.chosen,
            local_only: request.local_only,
            nfo: request.nfo.map(<[u8]>::to_vec),
        });
        let asked = request.id.filter(|_| !request.local_only);
        if asked.is_some()
            && let Some(error) = &self.error
        {
            return Err(error.clone());
        }
        let set = self
            .answers
            .iter()
            .find(|(kind, id, _)| *kind == request.kind && *id == asked);
        Ok(set
            .map(|(_, _, details)| details.clone())
            .unwrap_or_default())
    }
}

/// What a [`FakePictures`] was asked to keep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AskedPicture {
    /// A picture at an address.
    Url(String),
    /// A picture of the user, by the bytes of its file.
    File(Vec<u8>),
}

/// An in-memory [`PictureStore`] for tests. Every address and file succeeds, except those set to an error. The key is
/// that of the real store, the SHA-256 of the address or of the bytes; the placeholder and the colour follow from it.
#[derive(Debug, Default)]
pub struct FakePictures {
    failing: Vec<(AskedPicture, PictureError)>,
    asked: Mutex<Vec<AskedPicture>>,
}

impl FakePictures {
    /// A store that takes everything.
    #[must_use]
    pub fn new() -> FakePictures {
        FakePictures::default()
    }

    /// Fails to keep the picture at `url` with `error`.
    #[must_use]
    pub fn with_url_error(mut self, url: &str, error: PictureError) -> FakePictures {
        self.failing
            .push((AskedPicture::Url(url.to_owned()), error));
        self
    }

    /// Fails to keep a file of these bytes with `error`.
    #[must_use]
    pub fn with_file_error(mut self, bytes: &[u8], error: PictureError) -> FakePictures {
        self.failing
            .push((AskedPicture::File(bytes.to_vec()), error));
        self
    }

    /// What was asked for, in its order.
    #[must_use]
    pub fn asked(&self) -> Vec<AskedPicture> {
        locked(&self.asked).clone()
    }
}

impl FakePictures {
    fn keep(&self, what: &AskedPicture) -> Result<Picture, PictureError> {
        locked(&self.asked).push(what.clone());
        if let Some((_, error)) = self.failing.iter().find(|(failing, _)| failing == what) {
            return Err(*error);
        }
        let bytes = match what {
            AskedPicture::Url(url) => url.as_bytes(),
            AskedPicture::File(bytes) => bytes,
        };
        let digest = Sha256::digest(bytes);
        let key = digest
            .iter()
            .fold(String::new(), |key, byte| key + &format!("{byte:02x}"));
        Ok(Picture {
            blurhash: format!("blur:{}", &key[..8]),
            wash_rgb: [digest[0], digest[1], digest[2]],
            key,
        })
    }
}

impl PictureStore for FakePictures {
    fn keep_url(&self, url: &str, interrupt: &Interrupt) -> Result<Picture, PictureError> {
        if interrupt.is_triggered() {
            return Err(PictureError::Interrupted);
        }
        self.keep(&AskedPicture::Url(url.to_owned()))
    }

    fn keep_file(&self, bytes: &[u8]) -> Result<Picture, PictureError> {
        self.keep(&AskedPicture::File(bytes.to_vec()))
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;
    use crate::{EntryKind, SourceId};

    fn ten() -> Vec<u8> {
        (0..10).collect()
    }

    #[test]
    fn reads_copy_bytes_and_stop_at_the_end() {
        let mut fake = MemoryRandomAccess::new(ten(), Interrupt::new());
        let mut buf = [0u8; 4];
        assert_eq!(fake.size(), Some(10));
        assert_eq!(fake.read_at(2, &mut buf), Ok(4));
        assert_eq!(buf, [2, 3, 4, 5]);
        assert_eq!(fake.read_at(8, &mut buf), Ok(2));
        assert_eq!(&buf[..2], &[8, 9]);
        assert_eq!(fake.read_at(10, &mut buf), Ok(0));
        assert_eq!(fake.read_at(u64::MAX, &mut buf), Ok(0));
        assert_eq!(fake.read_at(0, &mut []), Ok(0));
    }

    #[test]
    fn reads_are_capped() {
        let mut fake = MemoryRandomAccess::new(ten(), Interrupt::new())
            .with_max_read(NonZeroUsize::new(3).unwrap());
        assert_eq!(fake.read_at(0, &mut [0u8; 8]), Ok(3));
    }

    #[test]
    fn interrupt_fails_reads_until_cleared() {
        let interrupt = Interrupt::new();
        let mut fake = MemoryRandomAccess::new(ten(), interrupt.clone());
        interrupt.trigger();
        assert_eq!(
            fake.read_at(0, &mut [0u8; 4]),
            Err(SourceError::Interrupted)
        );
        interrupt.clear();
        assert_eq!(fake.read_at(0, &mut [0u8; 4]), Ok(4));
    }

    #[test]
    fn reads_stop_before_and_fail_at_the_failure_offset() {
        let mut fake =
            MemoryRandomAccess::new(ten(), Interrupt::new()).failing_at(5, SourceError::TimedOut);
        assert_eq!(fake.read_at(2, &mut [0u8; 8]), Ok(3));
        assert_eq!(fake.read_at(5, &mut [0u8; 8]), Err(SourceError::TimedOut));
        assert_eq!(fake.read_at(6, &mut [0u8; 8]), Ok(4));
    }

    #[test]
    fn memory_source_lists_dirs_and_opens_files() {
        let stat = FileStat {
            size: 3,
            modified: SystemTime::UNIX_EPOCH,
        };
        let root_entries = vec![(
            Entry {
                name: "a.mkv".to_owned(),
                kind: EntryKind::File,
            },
            Some(stat),
        )];
        let sub_entries = vec![(
            Entry {
                name: "b.mkv".to_owned(),
                kind: EntryKind::File,
            },
            None,
        )];
        let source = MemorySource::new()
            .with_dir(None, root_entries.clone())
            .with_dir(Some("Sub"), sub_entries.clone())
            .with_dir_error(Some("Bad"), SourceError::PermissionDenied)
            .with_file("a.mkv", vec![1, 2, 3]);
        let path = |p: &str| VPath::new(SourceId(1), p).unwrap();

        assert_eq!(source.list_with_stat(None), Ok(root_entries));
        assert_eq!(source.list_with_stat(Some(&path("Sub"))), Ok(sub_entries));
        assert_eq!(
            source.list_with_stat(Some(&path("Missing"))),
            Err(SourceError::NotFound)
        );
        assert_eq!(
            source.list_with_stat(Some(&path("Bad"))),
            Err(SourceError::PermissionDenied)
        );

        let interrupt = Interrupt::new();
        let mut file = source.open(&path("a.mkv"), interrupt.clone()).unwrap();
        let mut buf = [0u8; 4];
        assert_eq!(file.read_at(0, &mut buf), Ok(3));
        assert_eq!(&buf[..3], &[1, 2, 3]);
        interrupt.trigger();
        assert_eq!(file.read_at(0, &mut buf), Err(SourceError::Interrupted));
        assert!(source.open(&path("missing.mkv"), interrupt).is_err());
    }

    #[test]
    fn fake_probe_returns_configured_results_and_respects_interrupt() {
        let info = ProbeInfo {
            duration: crate::MediaTime::from_millis(500),
            width: Some(1280),
            height: Some(720),
            video_codec: Some("h264".to_owned()),
            hdr: crate::HdrKind::Sdr,
            details_json: None,
        };
        let probe = FakeProbe::new()
            .with_probe("ok.mkv", info.clone())
            .with_error("bad.mkv", ProbeError::Unreadable("corrupt".to_owned()));
        let source = MemorySource::new();
        let path = |p: &str| VPath::new(SourceId(1), p).unwrap();
        let interrupt = Interrupt::new();

        assert_eq!(probe.probe(&source, &path("ok.mkv"), &interrupt), Ok(info));
        assert_eq!(
            probe.probe(&source, &path("bad.mkv"), &interrupt),
            Err(ProbeError::Unreadable("corrupt".to_owned()))
        );
        assert_eq!(
            probe.probe(&source, &path("missing.mkv"), &interrupt),
            Err(ProbeError::Source(SourceError::NotFound))
        );
        interrupt.trigger();
        assert_eq!(
            probe.probe(&source, &path("ok.mkv"), &interrupt),
            Err(ProbeError::Source(SourceError::Interrupted))
        );
    }

    #[test]
    fn fake_details_answers_by_kind_and_id_and_records_requests() {
        let of = |title: &str| Details {
            posters: vec![title.to_owned()],
            ..Details::default()
        };
        let film = Some(TmdbId::Movie(11));
        let hint = NfoHint {
            year: Some(1994),
            ..NfoHint::default()
        };
        let fake = FakeDetails::new()
            .with_details(MatchItemKind::Show, film, of("show"))
            .with_details(MatchItemKind::Film, None, of("local"))
            .with_details(MatchItemKind::Film, film, of("provider"))
            .with_hint(b"other", NfoHint::default())
            .with_hint(b"nfo", hint.clone());
        let interrupt = Interrupt::new();
        let request = |id, chosen, local_only, nfo| DetailsRequest {
            kind: MatchItemKind::Film,
            id,
            chosen,
            local_only,
            nfo,
        };

        let nfo: &[u8] = b"nfo";
        let asked = [
            (request(film, true, false, Some(nfo)), of("provider")),
            (request(film, false, true, None), of("local")),
            (request(None, false, false, None), of("local")),
            (
                request(Some(TmdbId::Movie(12)), false, false, None),
                Details::default(),
            ),
        ];
        for (request, answer) in &asked {
            assert_eq!(
                fake.details(request, &interrupt).as_ref(),
                Ok(answer),
                "{request:?}"
            );
        }
        let seen = |id, chosen, local_only, nfo: Option<&[u8]>| SeenRequest {
            kind: MatchItemKind::Film,
            id,
            chosen,
            local_only,
            nfo: nfo.map(<[u8]>::to_vec),
        };
        assert_eq!(
            fake.requests(),
            vec![
                seen(film, true, false, Some(nfo)),
                seen(film, false, true, None),
                seen(None, false, false, None),
                seen(Some(TmdbId::Movie(12)), false, false, None),
            ]
        );

        assert_eq!(fake.hint(b"nfo", SearchKind::Film, &interrupt), Ok(hint));
        assert_eq!(
            fake.hint(b"new", SearchKind::Show, &interrupt),
            Ok(NfoHint::default())
        );
        assert_eq!(
            fake.hints_asked(),
            vec![
                (b"nfo".to_vec(), SearchKind::Film),
                (b"new".to_vec(), SearchKind::Show),
            ]
        );
    }

    #[test]
    fn fake_details_fails_where_a_provider_is_asked_and_on_an_interrupt() {
        let fake = FakeDetails::new().with_error(SearchError::Unavailable);
        let interrupt = Interrupt::new();
        let request = |id, local_only| DetailsRequest {
            kind: MatchItemKind::Film,
            id,
            chosen: false,
            local_only,
            nfo: None,
        };
        let film = Some(TmdbId::Movie(11));
        assert_eq!(
            fake.details(&request(film, false), &interrupt),
            Err(SearchError::Unavailable)
        );
        assert_eq!(
            fake.details(&request(film, true), &interrupt),
            Ok(Details::default())
        );
        assert_eq!(
            fake.details(&request(None, false), &interrupt),
            Ok(Details::default())
        );
        assert_eq!(
            fake.hint(b"nfo", SearchKind::Film, &interrupt),
            Err(SearchError::Unavailable)
        );
        interrupt.trigger();
        assert_eq!(
            fake.details(&request(None, true), &interrupt),
            Err(SearchError::Interrupted)
        );
        assert_eq!(
            fake.hint(b"nfo", SearchKind::Film, &interrupt),
            Err(SearchError::Interrupted)
        );
    }

    #[test]
    fn fake_pictures_names_what_it_keeps_and_records_it() {
        let fake = FakePictures::new()
            .with_url_error("https://example.test/gone", PictureError::Unusable)
            .with_url_error("https://example.test/away", PictureError::Unavailable)
            .with_file_error(b"broken", PictureError::Unusable);
        let interrupt = Interrupt::new();
        let url = "https://example.test/a";

        // SHA-256 of "abc", from FIPS 180-2.
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(
            fake.keep_file(b"abc"),
            Ok(Picture {
                key: abc.to_owned(),
                blurhash: "blur:ba7816bf".to_owned(),
                wash_rgb: [0xBA, 0x78, 0x16],
            })
        );
        let kept = fake.keep_url(url, &interrupt).unwrap();
        assert_eq!(kept.key.len(), 64);
        assert_ne!(kept.key, abc);
        assert_eq!(fake.keep_url(url, &interrupt), Ok(kept));
        assert_eq!(
            fake.keep_url("https://example.test/away", &interrupt),
            Err(PictureError::Unavailable)
        );
        assert_eq!(
            fake.keep_url("https://example.test/gone", &interrupt),
            Err(PictureError::Unusable)
        );
        assert_eq!(fake.keep_file(b"broken"), Err(PictureError::Unusable));
        interrupt.trigger();
        assert_eq!(
            fake.keep_url(url, &interrupt),
            Err(PictureError::Interrupted)
        );
        let asked = |url: &str| AskedPicture::Url(url.to_owned());
        assert_eq!(
            fake.asked(),
            vec![
                AskedPicture::File(b"abc".to_vec()),
                asked(url),
                asked(url),
                asked("https://example.test/away"),
                asked("https://example.test/gone"),
                AskedPicture::File(b"broken".to_vec()),
            ]
        );
    }

    #[test]
    fn fake_search_returns_configured_results_and_respects_interrupt() {
        let candidate = SearchCandidate {
            key: crate::ItemKey::movie(11),
            title: "Glass Harbour".to_owned(),
            original_title: None,
            year: Some(1994),
            kind: SearchKind::Film,
        };
        let search = FakeSearch::new()
            .with_results(
                "Glass Harbour",
                Some(1994),
                SearchKind::Film,
                vec![candidate.clone()],
            )
            .with_error("Signal", None, SearchKind::Show, SearchError::RateLimited);
        let interrupt = Interrupt::new();

        assert_eq!(
            search.search("Glass Harbour", Some(1994), SearchKind::Film, &interrupt),
            Ok(vec![candidate])
        );
        assert_eq!(
            search.search("Signal", None, SearchKind::Show, &interrupt),
            Err(SearchError::RateLimited)
        );
        assert_eq!(
            search.search("Unknown", None, SearchKind::Film, &interrupt),
            Ok(Vec::new())
        );
        interrupt.trigger();
        assert_eq!(
            search.search("Glass Harbour", Some(1994), SearchKind::Film, &interrupt),
            Err(SearchError::Interrupted)
        );
    }
}
