//! On-disk response cache with SHA-256 filenames, TTL expiry, atomic writes and LRU eviction.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use koma_core::{CLOCK_TOLERANCE, Interrupt};
use sha2::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"KMCACHE1";
const HEADER_LEN: usize = 8 + 8 + 8 + 4;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A valid entry loaded from [`DiskCache`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedEntry {
    /// Original HTTP status code.
    pub status: u16,
    /// Cached response bytes.
    pub body: Vec<u8>,
    /// When it was written, to the second. A read does not change it.
    pub stored: SystemTime,
}

/// Errors returned by [`DiskCache`]. Messages carry no file paths or cache keys (ADR-0028).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CacheError {
    /// A filesystem operation failed.
    #[error("cache io error: {0:?}")]
    Io(io::ErrorKind),
}

impl From<io::Error> for CacheError {
    fn from(err: io::Error) -> Self {
        Self::Io(err.kind())
    }
}

/// Directory-backed LRU cache keyed by SHA-256 digest so URLs, titles and API keys never appear in filenames.
#[derive(Clone, Debug)]
pub struct DiskCache {
    dir: PathBuf,
    max_bytes: u64,
    /// The bytes of the entries as far as this process knows; `None` before the first write and after a removal.
    size: Arc<Mutex<Option<u64>>>,
}

impl DiskCache {
    /// Opens or creates a cache directory capped at `max_bytes`. Clones share what is known about its size, so one
    /// folder is opened once and then cloned.
    ///
    /// # Errors
    /// Returns [`CacheError::Io`] if the directory cannot be created.
    pub fn open(dir: &Path, max_bytes: u64) -> Result<Self, CacheError> {
        let dir = dir.to_path_buf();
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            max_bytes,
            size: Arc::default(),
        })
    }

    /// The name under which `key` is stored: 64 hexadecimal digits.
    #[must_use]
    pub fn name_of(key: &str) -> String {
        digest_name(key.as_bytes())
    }

    /// Reads a cached entry if it exists, parses cleanly, and has not expired at `now`.
    /// Corrupt or expired entries are removed.
    #[must_use]
    pub fn get(&self, key: &str, now: SystemTime) -> Option<CachedEntry> {
        self.read(&self.entry_path(key), now)
    }

    /// Reads an entry by its name, as [`DiskCache::get`] does. Anything but 64 lower-case hexadecimal digits is not a
    /// name.
    #[must_use]
    pub fn get_named(&self, name: &str, now: SystemTime) -> Option<CachedEntry> {
        let is_name =
            name.len() == 64 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        is_name.then(|| self.read(&self.named_path(name), now))?
    }

    /// Stores `body` atomically under `key` with the given `ttl`, evicting the entries that were read longest ago when
    /// `max_bytes` is passed, down to nine tenths of it. Entries larger than `max_bytes` are ignored without error; one
    /// of more than nine tenths of it is stored, and goes again at once when the folder then passes the limit.
    /// A lifetime of [`Duration::MAX`] has no end.
    ///
    /// # Errors
    /// Returns [`CacheError::Io`] if writing or renaming the cache file fails, or making room for it.
    pub fn put(
        &self,
        key: &str,
        status: u16,
        body: &[u8],
        ttl: Duration,
        now: SystemTime,
    ) -> Result<(), CacheError> {
        self.write(&self.entry_path(key), status, body, ttl, now)
    }

    /// Stores bytes under the SHA-256 of themselves, with the status 200, and returns that name. As with
    /// [`DiskCache::put`], bytes that are larger than `max_bytes` are not stored.
    ///
    /// # Errors
    /// As [`DiskCache::put`].
    pub fn put_content(
        &self,
        body: &[u8],
        ttl: Duration,
        now: SystemTime,
    ) -> Result<String, CacheError> {
        let name = digest_name(body);
        self.write(&self.named_path(&name), 200, body, ttl, now)
            .map(|()| name)
    }

    /// Removes every expired entry, also what a write that was stopped half-way has left. It reads only the header of
    /// each file. Nothing else removes an expired entry that nobody asks for. It ends between two files once `interrupt`
    /// is triggered; what it has not looked at stays.
    ///
    /// # Errors
    /// Returns [`CacheError::Io`] if the directory cannot be read or a file cannot be removed.
    pub fn sweep(&self, now: SystemTime, interrupt: &Interrupt) -> Result<(), CacheError> {
        self.files(&["cache", "part"])
            .and_then(|files| {
                remove_dead(&mut files.into_iter().map(|(path, _)| path), now, interrupt)
            })
            .map_err(CacheError::from)
    }

    /// Removes all `.cache` files from the cache directory.
    ///
    /// # Errors
    /// Returns [`CacheError::Io`] if the directory cannot be read.
    pub fn clear(&self) -> Result<(), CacheError> {
        *self.size() = None;
        self.files(&["cache"])
            .map(|files| {
                for (path, _) in files {
                    let _ = fs::remove_file(path);
                }
            })
            .map_err(CacheError::from)
    }

    fn entry_path(&self, key: &str) -> PathBuf {
        self.named_path(&Self::name_of(key))
    }

    fn named_path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.cache"))
    }

    fn size(&self) -> MutexGuard<'_, Option<u64>> {
        self.size.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read(&self, path: &Path, now: SystemTime) -> Option<CachedEntry> {
        let raw = fs::read(path).ok()?;
        let entry = decode_entry(&raw).filter(|(stored, ttl, ..)| !is_expired(*stored, *ttl, now));
        let Some((stored, _, status, body)) = entry else {
            let _ = fs::remove_file(path);
            *self.size() = None;
            return None;
        };
        // Touch the file's mtime so LRU eviction keeps recently read entries.
        let _ = touch_mtime(path, now);
        Some(CachedEntry {
            status,
            body: body.to_vec(),
            stored,
        })
    }

    fn write(
        &self,
        target: &Path,
        status: u16,
        body: &[u8],
        ttl: Duration,
        now: SystemTime,
    ) -> Result<(), CacheError> {
        let encoded_len = (HEADER_LEN as u64).saturating_add(body.len() as u64);
        let ttl_secs = ttl.as_secs();
        if ttl_secs == 0 || encoded_len > self.max_bytes {
            return Ok(());
        }
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = self
            .dir
            .join(format!(".tmp-{}-{seq}.part", std::process::id()));
        let encoded = encode_entry(unix_secs(now), ttl_secs, status, body);
        // The folder can be removed while Koma runs, as cache folders are.
        let write_result = fs::create_dir_all(&self.dir)
            .and_then(|()| OpenOptions::new().write(true).create_new(true).open(&tmp))
            .and_then(|mut file| {
                file.write_all(&encoded)
                    .and_then(|()| file.set_modified(now))
                    .and_then(|()| file.sync_all())
            })
            .and_then(|()| fs::rename(&tmp, target));
        if let Err(err) = write_result {
            let _ = fs::remove_file(&tmp);
            return Err(CacheError::from(err));
        }
        self.make_room(encoded_len)
    }

    /// Counts a write of `added` bytes. The folder is listed only when its size is not known or the limit is passed. An
    /// entry that was replaced counts twice until then, which only lists earlier.
    fn make_room(&self, added: u64) -> Result<(), CacheError> {
        let mut size = self.size();
        let total = match size.take().map(|known| known.saturating_add(added)) {
            Some(total) if total <= self.max_bytes => total,
            _ => self.evict()?,
        };
        *size = Some(total);
        Ok(())
    }

    /// Lists the folder and, when the limit is passed, removes the oldest entries until no more than nine tenths of it
    /// are left. The entry that was just written is the newest unless the clock was set back, and goes too when it is
    /// longer than that. Returns the bytes that stay.
    fn evict(&self) -> Result<u64, CacheError> {
        self.files(&["cache"])
            .and_then(|mut entries| {
                let mut total = entries
                    .iter()
                    .fold(0u64, |sum, (_, meta)| sum.saturating_add(meta.len()));
                if total <= self.max_bytes {
                    return Ok(total);
                }
                let target = self.max_bytes - self.max_bytes / 10;
                entries.sort_by_key(|(_, meta)| meta.modified().unwrap_or(UNIX_EPOCH));
                entries
                    .into_iter()
                    .try_for_each(|(path, meta)| {
                        if total <= target {
                            Ok(())
                        } else {
                            total = total.saturating_sub(meta.len());
                            fs::remove_file(&path).or_else(ignore_not_found)
                        }
                    })
                    .map(|()| total)
            })
            .map_err(CacheError::from)
    }

    /// The files of the folder that have one of `extensions`, with what the file system says about them.
    fn files(&self, extensions: &[&str]) -> io::Result<Vec<(PathBuf, Metadata)>> {
        fs::read_dir(&self.dir).and_then(|mut iter| {
            iter.try_fold(Vec::new(), |mut acc, item| {
                item.and_then(|entry| {
                    let path = entry.path();
                    if path
                        .extension()
                        .is_some_and(|ext| extensions.iter().any(|wanted| ext == *wanted))
                    {
                        entry
                            .metadata()
                            .map(|meta| acc.push((path, meta)))
                            .or_else(ignore_not_found)
                    } else {
                        Ok(())
                    }
                })
                .map(|()| acc)
            })
        })
    }
}

/// Removes the dead files of `found` until `interrupt` is triggered.
fn remove_dead(
    found: &mut dyn Iterator<Item = PathBuf>,
    now: SystemTime,
    interrupt: &Interrupt,
) -> io::Result<()> {
    found
        .take_while(|_| !interrupt.is_triggered())
        .try_for_each(|path| {
            if is_dead(&path, now) {
                fs::remove_file(&path).or_else(ignore_not_found)
            } else {
                Ok(())
            }
        })
}

fn ignore_not_found(err: io::Error) -> io::Result<()> {
    if err.kind() == io::ErrorKind::NotFound {
        Ok(())
    } else {
        Err(err)
    }
}

fn digest_name(bytes: &[u8]) -> String {
    crate::redact::hex_lower(&Sha256::digest(bytes))
}

fn unix_secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Whether an entry that was stored at `stored` for `ttl` seconds has ended. A time that lies far in the future comes
/// from a clock that was wrong (ADR-0071); an entry without an end has none either way.
fn is_expired(stored: SystemTime, ttl: u64, now: SystemTime) -> bool {
    let (stored, now) = (unix_secs(stored), unix_secs(now));
    ttl != u64::MAX
        && (now.saturating_sub(stored) >= ttl
            || stored.saturating_sub(now) > CLOCK_TOLERANCE.as_secs())
}

/// Whether a file of the folder will never be read again, judged by its header.
fn is_dead(path: &Path, now: SystemTime) -> bool {
    let mut header = Vec::with_capacity(HEADER_LEN);
    let read =
        File::open(path).and_then(|file| file.take(HEADER_LEN as u64).read_to_end(&mut header));
    // A file that cannot be read now stays.
    read.is_ok()
        && match decode_entry(&header) {
            Some((stored, ttl, ..)) => is_expired(stored, ttl, now),
            // A write that is under way may not have its header yet; a finished entry without one is broken.
            None => path.extension().is_some_and(|ext| ext == "cache"),
        }
}

fn touch_mtime(path: &Path, now: SystemTime) -> io::Result<()> {
    File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(now))
}

fn encode_entry(created_secs: u64, ttl_secs: u64, status: u16, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + body.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&created_secs.to_le_bytes());
    out.extend_from_slice(&ttl_secs.to_le_bytes());
    out.extend_from_slice(&u32::from(status).to_le_bytes());
    out.extend_from_slice(body);
    out
}

/// The time of writing, the lifetime in seconds, the status and the body; `None` for anything that was not written by
/// [`encode_entry`] or holds a time that the system cannot.
fn decode_entry(raw: &[u8]) -> Option<(SystemTime, u64, u16, &[u8])> {
    let (header, body) = raw.split_at_checked(HEADER_LEN)?;
    if &header[..8] != MAGIC {
        return None;
    }
    let created = u64::from_le_bytes([
        header[8], header[9], header[10], header[11], header[12], header[13], header[14],
        header[15],
    ]);
    let stored = UNIX_EPOCH.checked_add(Duration::from_secs(created))?;
    let ttl = u64::from_le_bytes([
        header[16], header[17], header[18], header[19], header[20], header[21], header[22],
        header[23],
    ]);
    let status_u32 = u32::from_le_bytes([header[24], header[25], header[26], header[27]]);
    let status = u16::try_from(status_u32).ok()?;
    Some((stored, ttl, status, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_cache_round_trips_and_hashes_filenames() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(dir.path(), 1024).unwrap();
        let now = UNIX_EPOCH + Duration::from_secs(1000);
        let key = "https://api.example.test/search?api_key=SECRET_KEY&query=Secret";

        assert_eq!(cache.get(key, now), None);
        cache
            .put(key, 200, b"hello world", Duration::from_mins(1), now)
            .unwrap();

        let hit = cache.get(key, now + Duration::from_secs(59)).unwrap();
        assert_eq!(hit.status, 200);
        assert_eq!(hit.body, b"hello world");

        // Ensure no secret or title leaks into filenames on disk.
        let names: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 1);
        assert!(!names[0].contains("SECRET"));
        assert!(!names[0].contains("Secret"));
        assert!(
            Path::new(&names[0])
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("cache"))
        );

        // Expired at created + ttl.
        assert_eq!(cache.get(key, now + Duration::from_mins(1)), None);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn disk_cache_skips_zero_ttl_and_oversized_entries() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(dir.path(), 32).unwrap();
        let now = UNIX_EPOCH + Duration::from_secs(1000);

        // Zero TTL and sub-second TTL (which truncates to 0 s) are skipped.
        cache.put("a", 200, b"ok", Duration::ZERO, now).unwrap();
        cache
            .put("subsec", 200, b"ok", Duration::from_millis(500), now)
            .unwrap();
        // Exact max_bytes (HEADER_LEN 28 + 4 = 32) is stored.
        cache
            .put("exact", 200, b"1234", Duration::from_mins(1), now)
            .unwrap();
        // One byte over max_bytes and far over max_bytes are both skipped.
        cache
            .put("over1", 200, b"12345", Duration::from_mins(1), now)
            .unwrap();
        cache
            .put("b", 200, b"0123456789abcdef", Duration::from_mins(1), now)
            .unwrap();
        assert_eq!(cache.get("a", now), None);
        assert_eq!(cache.get("subsec", now), None);
        assert_eq!(cache.get("exact", now).unwrap().body, b"1234");
        assert_eq!(cache.get("over1", now), None);
        assert_eq!(cache.get("b", now), None);
    }

    #[test]
    fn disk_cache_drops_corrupt_entries() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(dir.path(), 1024).unwrap();
        let now = UNIX_EPOCH + Duration::from_secs(1000);
        let path = cache.entry_path("bad");

        fs::write(&path, b"short").unwrap();
        assert_eq!(cache.get("bad", now), None);
        assert!(!path.exists());

        let mut bad_status = encode_entry(1000, 60, 200, b"x");
        bad_status[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        fs::write(&path, bad_status).unwrap();
        assert_eq!(cache.get("bad", now), None);
        assert!(!path.exists());

        let mut bad_magic = encode_entry(1000, 60, 200, b"x");
        bad_magic[0] = b'X';
        fs::write(&path, bad_magic).unwrap();
        assert_eq!(cache.get("bad", now), None);
        assert!(!path.exists());
    }

    #[test]
    fn disk_cache_evicts_least_recently_used_and_clears() {
        let dir = tempfile::tempdir().unwrap();
        let entry_size = (HEADER_LEN + 10) as u64;
        // Nine tenths of two and a half entries hold two.
        let cache = DiskCache::open(dir.path(), entry_size * 5 / 2).unwrap();
        let t0 = UNIX_EPOCH + Duration::from_secs(1000);

        cache
            .put("k1", 200, b"0123456789", Duration::from_mins(10), t0)
            .unwrap();
        cache
            .put(
                "k2",
                200,
                b"abcdefghij",
                Duration::from_mins(10),
                t0 + Duration::from_secs(10),
            )
            .unwrap();
        // Force deterministic older mtime on k2 so touching k1 makes k1 newer.
        touch_mtime(&cache.entry_path("k1"), t0 + Duration::from_secs(50)).unwrap();
        touch_mtime(&cache.entry_path("k2"), t0 + Duration::from_secs(5)).unwrap();
        assert!(cache.get("k1", t0 + Duration::from_mins(1)).is_some());

        // Non-cache files are ignored by eviction and clear().
        let keep = dir.path().join("notes.txt");
        fs::write(&keep, b"keep").unwrap();
        cache
            .put(
                "k3",
                200,
                b"klmnopqrst",
                Duration::from_mins(10),
                t0 + Duration::from_secs(70),
            )
            .unwrap();
        assert!(cache.get("k1", t0 + Duration::from_secs(71)).is_some());
        assert_eq!(cache.get("k2", t0 + Duration::from_secs(71)), None);
        assert!(cache.get("k3", t0 + Duration::from_secs(71)).is_some());

        cache.clear().unwrap();
        assert_eq!(cache.get("k1", t0 + Duration::from_secs(71)), None);
        assert_eq!(cache.get("k3", t0 + Duration::from_secs(71)), None);
        assert!(keep.exists());
    }

    #[test]
    fn disk_cache_reports_io_error_when_target_is_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        let file_instead_of_dir = dir.path().join("not_a_dir");
        fs::write(&file_instead_of_dir, b"x").unwrap();
        let open_err = DiskCache::open(&file_instead_of_dir, 1024).unwrap_err();
        assert!(format!("{open_err:?}").starts_with("Io("), "{open_err:?}");

        let cache = DiskCache::open(&dir.path().join("ok"), 1024).unwrap();
        let blocker = cache.entry_path("blocked");
        fs::create_dir(&blocker).unwrap();
        let err = cache
            .put("blocked", 200, b"hi", Duration::from_mins(1), UNIX_EPOCH)
            .unwrap_err();
        assert!(format!("{err:?}").starts_with("Io("), "{err:?}");
        assert!(!err.to_string().contains("blocked"));

        ignore_not_found(io::Error::from(io::ErrorKind::NotFound)).unwrap();
        assert_eq!(
            ignore_not_found(io::Error::from(io::ErrorKind::PermissionDenied))
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    /// An entry of exactly 100 bytes: the header and 72 bytes.
    const BODY: [u8; 72] = [7; 72];

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn store(max_bytes: u64) -> (tempfile::TempDir, DiskCache) {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(dir.path(), max_bytes).unwrap();
        (dir, cache)
    }

    fn add(cache: &DiskCache, key: &str, secs: u64) {
        cache
            .put(key, 200, &BODY, Duration::from_hours(24), at(secs))
            .unwrap();
    }

    fn has(cache: &DiskCache, key: &str) -> bool {
        cache.entry_path(key).exists()
    }

    /// A file that no write of this process made, older or newer than others by `secs`.
    fn by_hand(cache: &DiskCache, name: &str, bytes: &[u8], secs: u64) -> PathBuf {
        let path = cache.dir.join(name);
        fs::write(&path, bytes).unwrap();
        touch_mtime(&path, at(secs)).unwrap();
        path
    }

    // SHA-256 of "abc", from FIPS 180-2.
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn a_name_finds_what_its_key_stored() {
        let (_dir, cache) = store(1000);
        cache
            .put("abc", 203, b"body", Duration::from_mins(1), at(100))
            .unwrap();
        assert_eq!(DiskCache::name_of("abc"), ABC);
        let entry = cache.get_named(ABC, at(101)).unwrap();
        assert_eq!((entry.status, entry.body.as_slice()), (203, &b"body"[..]));
        assert_eq!(cache.get("abc", at(101)), Some(entry));
        assert_eq!(cache.get_named(&DiskCache::name_of("abd"), at(101)), None);
    }

    #[test]
    fn other_names_are_refused() {
        let outer = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(&outer.path().join("store"), 4096).unwrap();
        let entry = encode_entry(100, 60, 200, b"x");
        let short = "a".repeat(63);
        let long = "a".repeat(65);
        let upper = "A".repeat(64);
        let letter = "g".repeat(64);
        // Sixty-four bytes, but not sixty-four digits.
        let wide = "\u{e9}".repeat(32);
        for name in [
            "../x",
            "",
            short.as_str(),
            long.as_str(),
            upper.as_str(),
            letter.as_str(),
            wide.as_str(),
        ] {
            // A file is there, so only the check of the name keeps it from being read.
            fs::write(cache.dir.join(format!("{name}.cache")), &entry).unwrap();
            assert_eq!(cache.get_named(name, at(101)), None, "{name:?}");
        }
        let digits = "09af".repeat(16);
        fs::write(cache.dir.join(format!("{digits}.cache")), &entry).unwrap();
        assert!(cache.get_named(&digits, at(101)).is_some());
    }

    #[test]
    fn content_is_stored_under_its_own_hash() {
        let (_dir, cache) = store(1000);
        let name = cache
            .put_content(b"abc", Duration::from_mins(1), at(100))
            .unwrap();
        assert_eq!(name, ABC);
        let entry = cache.get_named(&name, at(101)).unwrap();
        assert_eq!((entry.status, entry.body.as_slice()), (200, &b"abc"[..]));
        assert_eq!(cache.get_named(&name, at(160)), None);
        fs::create_dir(cache.dir.join(format!("{ABC}.cache"))).unwrap();
        let err = cache
            .put_content(b"abc", Duration::from_mins(1), at(100))
            .unwrap_err();
        assert!(format!("{err:?}").starts_with("Io("), "{err:?}");
    }

    #[test]
    fn an_entry_tells_when_it_was_stored_after_a_read() {
        let (_dir, cache) = store(1000);
        let written = at(100) + Duration::from_millis(900);
        cache
            .put("k", 200, b"x", Duration::from_hours(1), written)
            .unwrap();
        assert_eq!(cache.get("k", at(500)).unwrap().stored, at(100));
        // The read moved the time of the file, not that of the entry.
        assert_eq!(cache.get("k", at(900)).unwrap().stored, at(100));
    }

    #[test]
    fn eviction_leaves_nine_tenths() {
        let (_dir, cache) = store(1000);
        let ages = [5, 3, 9, 1, 7, 2, 8, 4, 6, 10];
        for age in ages {
            add(&cache, &age.to_string(), 100 + age);
        }
        assert!(ages.iter().all(|age| has(&cache, &age.to_string())));
        add(&cache, "11", 111);
        let left: Vec<u64> = (1..=11)
            .filter(|age| has(&cache, &age.to_string()))
            .collect();
        assert_eq!(left, [3, 4, 5, 6, 7, 8, 9, 10, 11]);
    }

    #[test]
    fn a_folder_at_the_limit_keeps_everything() {
        let (_dir, cache) = store(1000);
        let older = by_hand(&cache, "old.cache", &[0; 900], 10);
        add(&cache, "a", 100);
        assert!(older.exists() && has(&cache, "a"));
        let (_dir, cache) = store(1000);
        let older = by_hand(&cache, "old.cache", &[0; 901], 10);
        add(&cache, "a", 100);
        assert!(!older.exists() && has(&cache, "a"));
    }

    #[test]
    fn the_folder_is_listed_only_when_the_limit_is_passed() {
        let (_dir, cache) = store(1000);
        add(&cache, "0", 100);
        let unseen = by_hand(&cache, "old.cache", &[0; 5000], 10);
        for age in 1..10 {
            add(&cache, &age.to_string(), 100 + age);
        }
        assert!(unseen.exists(), "the counted size is at the limit");
        add(&cache, "10", 110);
        assert!(!unseen.exists());
        assert!(has(&cache, "10"));
    }

    #[test]
    fn an_entry_that_is_replaced_only_lists_earlier() {
        let (_dir, cache) = store(1000);
        for age in 0..10 {
            add(&cache, "same", 100 + age);
        }
        let unseen = by_hand(&cache, "old.cache", &[0; 901], 10);
        add(&cache, "same", 120);
        assert!(!unseen.exists() && has(&cache, "same"));
    }

    #[test]
    fn clones_share_the_size() {
        let (_dir, cache) = store(1000);
        let other = cache.clone();
        add(&cache, "0", 100);
        let unseen = by_hand(&cache, "old.cache", &[0; 5000], 10);
        for age in 1..11 {
            add(
                if age % 2 == 0 { &cache } else { &other },
                &age.to_string(),
                100 + age,
            );
        }
        assert!(!unseen.exists());
    }

    #[test]
    fn a_removal_makes_the_next_write_list_again() {
        let remove_by_get = |cache: &DiskCache| {
            cache
                .put("short", 200, b"x", Duration::from_secs(1), at(100))
                .unwrap();
            assert_eq!(cache.get("short", at(101)), None);
        };
        let remove_broken = |cache: &DiskCache| {
            fs::write(cache.entry_path("broken"), b"x").unwrap();
            assert_eq!(cache.get("broken", at(101)), None);
        };
        let clear = |cache: &DiskCache| cache.clear().unwrap();
        let removals: [&dyn Fn(&DiskCache); 3] = [&remove_by_get, &remove_broken, &clear];
        for removal in removals {
            let (_dir, cache) = store(1000);
            add(&cache, "a", 100);
            removal(&cache);
            let unseen = by_hand(&cache, "old.cache", &[0; 5000], 10);
            add(&cache, "b", 102);
            assert!(!unseen.exists());
        }
        // A read that finds its entry, or none, leaves the size known.
        let (_dir, cache) = store(1000);
        add(&cache, "a", 100);
        assert!(cache.get("a", at(101)).is_some());
        assert_eq!(cache.get("absent", at(101)), None);
        let unseen = by_hand(&cache, "old.cache", &[0; 5000], 10);
        add(&cache, "b", 102);
        assert!(unseen.exists());
    }

    #[test]
    fn a_failed_eviction_is_reported_and_tried_again() {
        let (_dir, cache) = store(100);
        // A folder cannot be removed as a file, and it is the oldest here.
        let blocker = cache.dir.join("blocker.cache");
        fs::create_dir(&blocker).unwrap();
        let later = SystemTime::now() + Duration::from_hours(1);
        let large = cache.dir.join("large.cache");
        fs::write(&large, [0; 500]).unwrap();
        touch_mtime(&large, later).unwrap();
        let put = |key: &str| cache.put(key, 200, b"x", Duration::from_hours(24), later);
        let err = put("a").unwrap_err();
        assert!(format!("{err:?}").starts_with("Io("), "{err:?}");
        fs::remove_dir(&blocker).unwrap();
        put("b").unwrap();
        assert!(!large.exists());
    }

    #[test]
    fn a_folder_that_was_removed_is_made_again() {
        let (_dir, cache) = store(1000);
        add(&cache, "first", 100);
        fs::remove_dir_all(&cache.dir).unwrap();
        add(&cache, "second", 200);
        assert!(cache.get("second", at(201)).is_some());
    }

    #[test]
    fn an_entry_that_was_read_counts_as_new() {
        let (_dir, cache) = store(1000);
        // Ten entries of 100 bytes, which is the limit. The lower the number, the older the entry.
        for n in [4, 0, 9, 2, 7, 1, 5, 8, 3, 6] {
            add(&cache, &n.to_string(), 100 + n);
        }
        assert!(cache.get("0", at(200)).is_some());
        add(&cache, "new", 300);
        assert!(has(&cache, "0"), "the entry that was read");
        assert!(!has(&cache, "1") && !has(&cache, "2"));
        assert!(has(&cache, "3"));
    }

    #[test]
    fn an_entry_of_more_than_nine_tenths_goes_with_the_write_that_passes_the_limit() {
        let (_dir, cache) = store(1000);
        // 950 bytes with the header. Alone it is under the limit.
        let large = [7; 922];
        let put = |key: &str, secs: u64| {
            cache
                .put(key, 200, &large, Duration::from_hours(24), at(secs))
                .unwrap();
        };
        put("alone", 100);
        assert!(has(&cache, "alone"));
        cache.clear().unwrap();
        add(&cache, "small", 200);
        put("large", 300);
        assert!(!has(&cache, "small") && !has(&cache, "large"));
    }

    #[test]
    fn a_write_that_fails_leaves_no_file() {
        let (_dir, cache) = store(1000);
        // The finished file cannot take the place of a folder.
        fs::create_dir(cache.entry_path("blocked")).unwrap();
        let written = cache.put("blocked", 200, b"x", Duration::from_mins(1), at(100));
        assert!(written.is_err());
        let left: Vec<PathBuf> = fs::read_dir(&cache.dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(left, [cache.entry_path("blocked")]);
    }

    #[test]
    fn sweep_removes_expired_entries_only() {
        let (_dir, cache) = store(4096);
        for (key, ttl) in [("live", 61), ("gone", 60), ("older", 1), ("fresh", 3600)] {
            cache
                .put(key, 200, b"body", Duration::from_secs(ttl), at(100))
                .unwrap();
        }
        let broken = by_hand(&cache, "broken.cache", b"short", 10);
        let foreign = by_hand(&cache, "foreign.cache", &[b'x'; 64], 10);
        cache.sweep(at(160), &Interrupt::new()).unwrap();
        assert!(has(&cache, "live") && has(&cache, "fresh"));
        assert!(!has(&cache, "gone") && !has(&cache, "older"));
        assert!(!broken.exists() && !foreign.exists());
    }

    #[test]
    fn sweep_removes_what_a_stopped_write_left_once_it_is_expired() {
        let (_dir, cache) = store(4096);
        let old = by_hand(
            &cache,
            ".tmp-1-1.part",
            &encode_entry(100, 60, 200, b"x"),
            10,
        );
        let young = by_hand(
            &cache,
            ".tmp-1-2.part",
            &encode_entry(150, 60, 200, b"x"),
            10,
        );
        // A write that is under way may not have its header yet.
        let begun = by_hand(&cache, ".tmp-1-3.part", b"KMCA", 10);
        cache.sweep(at(160), &Interrupt::new()).unwrap();
        assert!(!old.exists());
        assert!(young.exists() && begun.exists());
    }

    #[test]
    fn sweep_ignores_other_files() {
        let (_dir, cache) = store(4096);
        let notes = by_hand(&cache, "notes.txt", &encode_entry(0, 1, 200, b"x"), 10);
        let bare = by_hand(&cache, "cache", b"short", 10);
        let folder = cache.dir.join("folder.cache");
        fs::create_dir(&folder).unwrap();
        cache.sweep(at(1_000_000), &Interrupt::new()).unwrap();
        assert!(notes.exists() && bare.exists() && folder.exists());
        fs::remove_dir_all(&cache.dir).unwrap();
        assert_eq!(
            cache.sweep(at(1_000_000), &Interrupt::new()),
            Err(CacheError::Io(io::ErrorKind::NotFound))
        );
    }

    #[test]
    fn a_sweep_ends_when_it_is_stopped() {
        let (_dir, cache) = store(4096);
        for key in ["first", "second", "third"] {
            cache
                .put(key, 200, b"body", Duration::from_mins(1), at(100))
                .unwrap();
        }
        let stopped = Interrupt::new();
        stopped.trigger();
        cache.sweep(at(1_000), &stopped).unwrap();
        assert!(has(&cache, "first") && has(&cache, "second") && has(&cache, "third"));

        // Stopped between two files: what has not been looked at stays.
        let stop = Interrupt::new();
        let mut found = ["third", "first", "second"]
            .into_iter()
            .enumerate()
            .map(|(place, key)| {
                if place == 1 {
                    stop.trigger();
                }
                cache.entry_path(key)
            });
        remove_dead(&mut found, at(1_000), &stop).unwrap();
        assert!(!has(&cache, "third"));
        assert!(has(&cache, "first") && has(&cache, "second"));
    }

    #[test]
    fn an_entry_from_the_future_is_expired() {
        const DAY: u64 = 86_400;
        let (_dir, cache) = store(4096);
        let now = at(1_000_000);
        let put = |key: &str, secs: u64| {
            cache
                .put(key, 200, b"x", Duration::from_hours(48), at(secs))
                .unwrap();
        };
        let ahead = 1_000_000 + DAY;
        put("near", ahead);
        put("far", ahead + 1);
        assert!(cache.get("near", now).is_some());
        assert_eq!(cache.get("far", now), None);
        assert!(!has(&cache, "far"));
        put("far", ahead + 1);
        assert_eq!(cache.get_named(&DiskCache::name_of("far"), now), None);
        put("far", ahead + 1);
        cache.sweep(now, &Interrupt::new()).unwrap();
        assert!(has(&cache, "near") && !has(&cache, "far"));
    }

    #[test]
    fn an_entry_without_an_end_stays() {
        let (_dir, cache) = store(4096);
        cache
            .put("own", 200, b"x", Duration::MAX, at(10_000_000))
            .unwrap();
        // Long after, and before by a clock that was set back.
        for now in [at(u64::from(u32::MAX) * 4), at(100)] {
            assert!(cache.get("own", now).is_some());
            cache.sweep(now, &Interrupt::new()).unwrap();
            assert!(has(&cache, "own"));
        }
    }

    #[test]
    fn a_time_that_no_clock_can_hold_is_a_broken_entry() {
        let (_dir, cache) = store(4096);
        for ttl in [60, u64::MAX] {
            let header = encode_entry(u64::MAX, ttl, 200, b"x");
            fs::write(cache.entry_path("bad"), &header).unwrap();
            assert_eq!(cache.get("bad", at(100)), None);
            assert!(!has(&cache, "bad"));
            fs::write(cache.entry_path("bad"), &header).unwrap();
            cache.sweep(at(100), &Interrupt::new()).unwrap();
            assert!(!has(&cache, "bad"));
        }
    }
}
