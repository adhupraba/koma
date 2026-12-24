//! On-disk response cache with SHA-256 filenames, TTL expiry, atomic writes and LRU eviction.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
}

impl DiskCache {
    /// Opens or creates a cache directory capped at `max_bytes`.
    ///
    /// # Errors
    /// Returns [`CacheError::Io`] if the directory cannot be created.
    pub fn open(dir: &Path, max_bytes: u64) -> Result<Self, CacheError> {
        let dir = dir.to_path_buf();
        fs::create_dir_all(&dir)?;
        Ok(Self { dir, max_bytes })
    }

    /// Reads a cached entry if it exists, parses cleanly, and has not expired at `now`.
    /// Corrupt or expired entries are removed.
    #[must_use]
    pub fn get(&self, key: &str, now: SystemTime) -> Option<CachedEntry> {
        let path = self.entry_path(key);
        let raw = fs::read(&path).ok()?;
        let Some((created, ttl, status, body)) = decode_entry(&raw) else {
            let _ = fs::remove_file(&path);
            return None;
        };
        let now_secs = unix_secs(now);
        if now_secs.saturating_sub(created) >= ttl {
            let _ = fs::remove_file(&path);
            return None;
        }
        // Touch the file's mtime so LRU eviction keeps recently read entries.
        let _ = touch_mtime(&path, now);
        Some(CachedEntry {
            status,
            body: body.to_vec(),
        })
    }

    /// Stores `body` atomically under `key` with the given `ttl`, evicting the oldest entries to stay within
    /// `max_bytes`. Entries larger than `max_bytes` are ignored without error.
    ///
    /// # Errors
    /// Returns [`CacheError::Io`] if writing or renaming the cache file fails.
    pub fn put(
        &self,
        key: &str,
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
        let target = self.entry_path(key);
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = self
            .dir
            .join(format!(".tmp-{}-{seq}.part", std::process::id()));
        let encoded = encode_entry(unix_secs(now), ttl_secs, status, body);
        let write_result = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .and_then(|mut file| {
                file.write_all(&encoded)
                    .and_then(|()| file.set_modified(now))
                    .and_then(|()| file.sync_all())
            })
            .and_then(|()| fs::rename(&tmp, &target));
        if let Err(err) = write_result {
            let _ = fs::remove_file(&tmp);
            return Err(CacheError::from(err));
        }
        self.evict_if_needed()
    }

    /// Removes all `.cache` files from the cache directory.
    ///
    /// # Errors
    /// Returns [`CacheError::Io`] if the directory cannot be read.
    pub fn clear(&self) -> Result<(), CacheError> {
        fs::read_dir(&self.dir)
            .and_then(Iterator::collect::<io::Result<Vec<_>>>)
            .map_err(CacheError::from)
            .map(|entries| {
                for entry in entries {
                    let path = entry.path();
                    if path.extension().is_some_and(|ext| ext == "cache") {
                        let _ = fs::remove_file(path);
                    }
                }
            })
    }

    fn entry_path(&self, key: &str) -> PathBuf {
        let digest = Sha256::digest(key.as_bytes());
        let mut name = crate::redact::hex_lower(&digest);
        name.push_str(".cache");
        self.dir.join(name)
    }

    fn evict_if_needed(&self) -> Result<(), CacheError> {
        let read_entries = fs::read_dir(&self.dir).and_then(|mut iter| {
            iter.try_fold(Vec::new(), |mut acc, item| {
                item.and_then(|entry| {
                    let path = entry.path();
                    if path.extension().is_some_and(|ext| ext == "cache") {
                        entry
                            .metadata()
                            .map(|meta| {
                                let modified = meta.modified().unwrap_or(UNIX_EPOCH);
                                acc.push((path, meta.len(), modified));
                            })
                            .or_else(ignore_not_found)
                    } else {
                        Ok(())
                    }
                })
                .map(|()| acc)
            })
        });
        read_entries
            .and_then(|mut entries| {
                let mut total: u64 = entries
                    .iter()
                    .fold(0u64, |sum, (_, len, _)| sum.saturating_add(*len));
                if total <= self.max_bytes {
                    return Ok(());
                }
                entries.sort_by_key(|(_, _, modified)| *modified);
                entries.into_iter().try_for_each(|(path, len, _)| {
                    if total <= self.max_bytes {
                        Ok(())
                    } else {
                        total = total.saturating_sub(len);
                        fs::remove_file(&path).or_else(ignore_not_found)
                    }
                })
            })
            .map_err(CacheError::from)
    }
}

fn ignore_not_found(err: io::Error) -> io::Result<()> {
    if err.kind() == io::ErrorKind::NotFound {
        Ok(())
    } else {
        Err(err)
    }
}

fn unix_secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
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

fn decode_entry(raw: &[u8]) -> Option<(u64, u64, u16, &[u8])> {
    let (header, body) = raw.split_at_checked(HEADER_LEN)?;
    if &header[..8] != MAGIC {
        return None;
    }
    let created = u64::from_le_bytes([
        header[8], header[9], header[10], header[11], header[12], header[13], header[14],
        header[15],
    ]);
    let ttl = u64::from_le_bytes([
        header[16], header[17], header[18], header[19], header[20], header[21], header[22],
        header[23],
    ]);
    let status_u32 = u32::from_le_bytes([header[24], header[25], header[26], header[27]]);
    let status = u16::try_from(status_u32).ok()?;
    Some((created, ttl, status, body))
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
        let cache = DiskCache::open(dir.path(), entry_size * 2).unwrap();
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
}
