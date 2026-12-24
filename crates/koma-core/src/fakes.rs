//! In-memory fakes of `koma-core`'s traits, for tests in this crate and, behind the `fakes` feature, in others.

use std::collections::BTreeMap;
use std::num::NonZeroUsize;

use crate::{
    Entry, FileStat, Interrupt, MediaProbe, MediaSource, ProbeError, ProbeInfo, RandomAccess,
    SearchCandidate, SearchError, SearchKind, SourceError, TitleSearch, VPath,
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
