//! Probe storage and the persistent priority job queue in `library.db` (ADR-0027, ADR-0031).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use koma_core::{
    CLOCK_TOLERANCE, DetailsItem, FileId, FileProbe, FileStat, HdrKind, ItemId, ItemKey,
    ItemMetadata, Job, JobId, JobKind, JobStore, JobTarget, JobWrite, LONGEST_WAIT, LibraryFile,
    MatchItem, MatchItemKind, MatchState, MediaTime, ProbeInfo, REFRESH_DETAILS_AFTER,
    REFRESH_INCOMPLETE_AFTER, Saved, SourceId, StoreError, VPath, job_priority,
};
use rusqlite::{OptionalExtension, Row};

use crate::Databases;
use crate::error::DbError;
use crate::library::{
    FILE, LibraryBatch, all, begin_batch, finish_batch, from_nanos, stored, stored_path,
    to_store_error,
};
use crate::user::millis;

/// The first ready job of the kinds that are asked for. Left to itself `SQLite` picks the index of `(kind, target)`, and
/// then reads and sorts every ready job to give one; along `jobs_order` the first that fits ends the search.
const NEXT_JOB: &str = "SELECT id, kind, target, priority, attempts, not_before, misses
    FROM jobs INDEXED BY jobs_order
    WHERE (not_before <= ?1 OR not_before > ?7)
      AND ((?2 AND kind = 'fingerprint') OR (?3 AND kind = 'probe') OR (?4 AND kind = 'match')
        OR (?6 AND kind = 'enrich'))
      AND (?5 IS NULL OR kind <> 'match' OR target <> ?5)
    ORDER BY priority DESC, id
    LIMIT 1";

/// Reads for probing, matching and the job queue.
impl Databases {
    /// Returns the file row for `file`, including gone files, or `None` when no such row exists.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be read, and [`DbError::UnknownValue`] for an
    /// invalid stored path.
    pub fn file(&self, file: FileId) -> Result<Option<LibraryFile>, DbError> {
        let sql = "SELECT id, source, path, size, modified, gone IS NOT NULL, hash IS NOT NULL
            FROM files WHERE id = ?1";
        let library = self.library.lock();
        let row = FILE.sqlite(
            library
                .connection
                .query_one(sql, [file.0], |row| {
                    <(i64, i64, String, i64, i64, bool, bool)>::try_from(row)
                })
                .optional(),
        )?;
        row.map(|(id, source, path, size, modified, gone, fingerprinted)| {
            stored_path(source, path).map(|path| LibraryFile {
                id: FileId(id),
                path,
                stat: FileStat {
                    size: size.cast_unsigned(),
                    modified: from_nanos(modified),
                },
                gone,
                fingerprinted,
            })
        })
        .transpose()
    }

    /// Returns the stored probe outcome for `file`, or `None` when the file is missing or has not been probed yet.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be read.
    pub fn file_probe(&self, file: FileId) -> Result<Option<FileProbe>, DbError> {
        let sql = "SELECT duration, width, height, codec, hdr, probe_json, probe_error
            FROM files WHERE id = ?1";
        let library = self.library.lock();
        let row = FILE.sqlite(
            library
                .connection
                .query_one(sql, [file.0], |row| {
                    <(
                        Option<i64>,
                        Option<u32>,
                        Option<u32>,
                        Option<String>,
                        Option<String>,
                        Option<String>,
                        Option<String>,
                    )>::try_from(row)
                })
                .optional(),
        )?;
        let Some((duration, width, height, video_codec, hdr, details_json, probe_error)) = row
        else {
            return Ok(None);
        };
        if let Some(error) = probe_error {
            return Ok(Some(FileProbe::Failed(error)));
        }
        let Some(hdr) = hdr else {
            return Ok(None);
        };
        Ok(Some(FileProbe::Ok(ProbeInfo {
            duration: duration.map(MediaTime::from_nanos),
            width,
            height,
            video_codec,
            hdr: hdr_from_str(&hdr),
            details_json,
        })))
    }

    /// Returns the item snapshot needed to match `item`, or `None` when it does not exist.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be read.
    pub fn match_item(&self, item: ItemId) -> Result<Option<MatchItem>, DbError> {
        let sql = "SELECT id, kind, show, season, episode, title, year, key, state
            FROM items WHERE id = ?1";
        let library = self.library.lock();
        let row = FILE.sqlite(
            library
                .connection
                .query_one(sql, [item.0], |row| {
                    <(
                        i64,
                        String,
                        Option<i64>,
                        Option<u16>,
                        Option<u16>,
                        String,
                        Option<u16>,
                        Option<String>,
                        String,
                    )>::try_from(row)
                })
                .optional(),
        )?;
        Ok(row.map(
            |(id, kind, show, season, episode, title, year, key, state)| MatchItem {
                id: ItemId(id),
                kind: item_kind(&kind, show, season, episode),
                title,
                year,
                key: key.map(ItemKey::stored),
                state: match_state(&state),
            },
        ))
    }

    /// Returns what the enrichment needs to know about `item`, or `None` when it does not exist.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be read, and [`DbError::UnknownValue`] for an
    /// invalid stored path.
    pub fn details_item(&self, item: ItemId) -> Result<Option<DetailsItem>, DbError> {
        let sql =
            "SELECT kind, show, season, episode, key, state, enriched FROM items WHERE id = ?1";
        let library = self.library.lock();
        let row = FILE.sqlite(
            library
                .connection
                .query_one(sql, [item.0], |row| {
                    <(
                        String,
                        Option<i64>,
                        Option<u16>,
                        Option<u16>,
                        Option<String>,
                        String,
                        Option<i64>,
                    )>::try_from(row)
                })
                .optional(),
        )?;
        let Some((kind, show, season, episode, key, state, saved)) = row else {
            return Ok(None);
        };
        // Of a show the files are those of its episodes. A file with two episodes is one file.
        let sql = "SELECT f.source, f.path FROM items i JOIN item_files l ON l.item = i.id
            JOIN files f ON f.id = l.file
            WHERE (i.id = ?1 OR i.show = ?1) AND f.gone IS NULL
            GROUP BY f.id ORDER BY min(l.version), min(l.part), f.path";
        let files = all(&library.connection, sql, [item.0], |row| {
            <(i64, String)>::try_from(row)
        })?;
        Ok(Some(DetailsItem {
            id: item,
            kind: item_kind(&kind, show, season, episode),
            key: key.map(ItemKey::stored),
            state: match_state(&state),
            files: files
                .into_iter()
                .map(|(source, path)| stored_path(source, path))
                .collect::<Result<_, _>>()?,
            saved: saved_from(saved),
        }))
    }

    /// Whether `folder` of `source` (`None` for its root) or a folder below it holds a file of another item. The
    /// episodes of a show belong to the show, and another film whose files have the title and year of a file of `item`
    /// in their names is not another one. With `by_shows` only the episodes of another show count.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be read.
    pub fn folder_is_shared(
        &self,
        item: ItemId,
        source: SourceId,
        folder: Option<&VPath>,
        by_shows: bool,
    ) -> Result<bool, DbError> {
        // Every path below the folder starts with its path and `/`, and `0` is the character after `/`. No path starts
        // with the last character there is.
        let (first, after) = folder.map_or_else(
            || (String::new(), char::MAX.to_string()),
            |folder| (format!("{}/", folder.path()), format!("{}0", folder.path())),
        );
        let sql = "SELECT EXISTS (
                SELECT 1 FROM files f JOIN item_files l ON l.file = f.id JOIN items i ON i.id = l.item
                WHERE f.source = ?2 AND f.path >= ?3 AND f.path < ?4 AND f.gone IS NULL
                AND ifnull(i.show, i.id) <> ?1
                AND (NOT ?5 OR i.show IS NOT NULL)
                AND NOT (i.kind = 'film' AND EXISTS (
                    SELECT 1 FROM item_files m JOIN files n ON n.id = m.file
                    WHERE m.item = ?1 AND n.name_title = f.name_title AND n.name_year IS f.name_year)))";
        let library = self.library.lock();
        let params = (item.0, source.0, first, after, by_shows);
        FILE.sqlite(library.connection.query_one(sql, params, |row| row.get(0)))
    }

    /// Queues the enrichment of every matched title whose details are due: older than [`REFRESH_DETAILS_AFTER`] or
    /// from the future, or incomplete or of a new release and older than [`REFRESH_INCOMPLETE_AFTER`]; and of every
    /// matched or kept title whose details were never saved. A job that already waits stays as it is.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be written.
    pub fn queue_old_details(&self, now: SystemTime) -> Result<(), DbError> {
        let at = now;
        let now = millis(now);
        let span = |span: Duration| i64::try_from(span.as_millis()).unwrap_or(i64::MAX);
        // Without a time, a title with a match or a kept one has lost its job: it was completed while the title changed.
        let sql = "INSERT INTO jobs (kind, target, priority)
            SELECT 'enrich', id, ?5 FROM items
            WHERE (enriched IS NULL AND state IN ('found', 'chosen'))
                OR key GLOB 'tmdb:*' AND (
                    enriched < ?2 OR enriched > ?4
                    OR (enriched < ?3 AND (
                        overview IS NULL
                        OR iif(kind = 'episode', backdrop_hash, poster_hash) IS NULL
                        OR released > date(?1 / 1000, 'unixepoch', '-30 days'))))
            ON CONFLICT (kind, target) DO NOTHING";
        let params = (
            now,
            now.saturating_sub(span(REFRESH_DETAILS_AFTER)),
            now.saturating_sub(span(REFRESH_INCOMPLETE_AFTER)),
            now.saturating_add(span(CLOCK_TOLERANCE)),
            job_priority::DETAILS,
        );
        self.write(at, |batch| batch.run(sql, params).map(drop))
    }

    /// Queues the enrichment of every matched and kept title, as a refresh that the user asks for. A job that waits
    /// already keeps its priority and is ready at once, with `attempts` and `misses` at 0. The saved details stay until
    /// new ones replace them. Returns how many titles wait for their details because of this call. Titles are chosen by
    /// their state alone, as in [`Databases::queue_old_details`]: those whose files are missing or left out are queued
    /// and counted too, so the number can be larger than what the library shows.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be written.
    pub fn queue_all_details(&self) -> Result<usize, DbError> {
        let sql = "INSERT INTO jobs (kind, target, priority)
            SELECT 'enrich', id, ?1 FROM items WHERE state IN ('found', 'chosen')
            ON CONFLICT (kind, target) DO UPDATE SET attempts = 0, not_before = 0, misses = 0";
        let library = self.library.lock();
        FILE.sqlite(library.connection.execute(sql, [job_priority::DETAILS]))
    }

    /// Raises the enrichment jobs of these items to [`job_priority::VISIBLE`], for titles that are on screen. It never
    /// queues a job, so a title whose details are saved is not fetched again. A higher priority stays, and so do the
    /// wait and the counts of a job.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be written.
    pub fn raise_enrich(&self, items: &[ItemId]) -> Result<(), DbError> {
        let sql = "UPDATE jobs SET priority = ?1
            WHERE kind = 'enrich' AND priority < ?1 AND target IN (SELECT value FROM json_each(?2))";
        let ids: Vec<_> = items.iter().map(|item| item.0).collect();
        let params = (job_priority::VISIBLE, format!("{ids:?}"));
        let library = self.library.lock();
        FILE.sqlite(library.connection.execute(sql, params).map(drop))
    }

    /// Returns `(episode_id, season, episode)` for episodes of `show` with a known season whose match state is
    /// `none` or `review` and that have no live non-empty un-fingerprinted file, ordered by season, episode and id.
    ///
    /// Excluding un-fingerprinted episodes keeps `Match` from assigning an external key before `set_content_key` can
    /// copy watch history from the file's content key (ADR-0063).
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be read.
    pub fn show_episodes_to_match(&self, show: ItemId) -> Result<Vec<(ItemId, u16, u16)>, DbError> {
        let sql = "SELECT i.id, i.season, i.episode FROM items i
            WHERE i.show = ?1 AND i.season IS NOT NULL AND i.state IN ('none', 'review')
              AND NOT EXISTS (
                  SELECT 1 FROM item_files l
                  JOIN files f ON f.id = l.file
                  WHERE l.item = i.id AND f.gone IS NULL AND f.size <> 0 AND f.hash IS NULL
              )
            ORDER BY i.season, i.episode, i.id";
        let library = self.library.lock();
        let rows = all(&library.connection, sql, [show.0], |row| {
            <(i64, u16, u16)>::try_from(row)
        })?;
        Ok(rows
            .into_iter()
            .map(|(id, season, episode)| (ItemId(id), season, episode))
            .collect())
    }

    /// Returns the next ready job (`not_before <= now` or `not_before > now + LONGEST_WAIT`) matching any kind in
    /// `kinds`, skipping any `match` job whose target is `skip_item`, ordered by priority descending and then id
    /// ascending.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be read.
    pub fn next_job(
        &self,
        now: SystemTime,
        kinds: &[JobKind],
        skip_item: Option<ItemId>,
    ) -> Result<Option<Job>, DbError> {
        let want_fingerprint = kinds.contains(&JobKind::Fingerprint);
        let want_probe = kinds.contains(&JobKind::Probe);
        let want_match = kinds.contains(&JobKind::Match);
        let want_enrich = kinds.contains(&JobKind::Enrich);
        let max_wait = i64::try_from(LONGEST_WAIT.as_millis()).unwrap_or(i64::MAX);
        let now_ms = millis(now);
        let far = now_ms.saturating_add(max_wait);
        let library = self.library.lock();
        let skip = skip_item.map(|item| item.0);
        FILE.sqlite(
            library
                .connection
                .query_one(
                    NEXT_JOB,
                    (
                        now_ms,
                        want_fingerprint,
                        want_probe,
                        want_match,
                        skip,
                        want_enrich,
                        far,
                    ),
                    read_job,
                )
                .optional(),
        )
    }

    /// Makes the jobs of a source ready at once: those of its files, and those of the items and shows that have a file
    /// in it. Leaves `misses` untouched.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be written.
    pub fn retry_source(&self, source: SourceId) -> Result<(), DbError> {
        let sql = "UPDATE jobs SET attempts = 0, not_before = 0
            WHERE (attempts <> 0 OR not_before <> 0)
              AND (
                (kind IN ('fingerprint', 'probe') AND target IN (
                    SELECT id FROM files WHERE source = ?1))
                OR (kind IN ('match', 'enrich') AND (
                    target IN (
                        SELECT l.item FROM item_files l
                        JOIN files f ON f.id = l.file
                        WHERE f.source = ?1)
                    OR target IN (
                        SELECT i.show FROM items i
                        JOIN item_files l ON l.item = i.id
                        JOIN files f ON f.id = l.file
                        WHERE f.source = ?1 AND i.show IS NOT NULL))))";
        let library = self.library.lock();
        FILE.sqlite(library.connection.execute(sql, [source.0]).map(drop))
    }
}

/// Probe and job-queue writes inside a [`LibraryBatch`].
impl LibraryBatch<'_> {
    /// Stores a successful probe result for `file` if it still has `stat` and is not gone. Non-positive `duration`,
    /// `width` and `height` and empty `codec` are stored as `NULL`.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn set_probe(
        &self,
        file: FileId,
        stat: FileStat,
        info: &ProbeInfo,
    ) -> Result<bool, DbError> {
        let (size, modified) = stored(stat);
        let duration = info.duration.map(MediaTime::as_nanos).filter(|&ns| ns > 0);
        let width = info.width.filter(|&w| w > 0);
        let height = info.height.filter(|&h| h > 0);
        let codec = info.video_codec.as_deref().filter(|text| !text.is_empty());
        let sql = "UPDATE files
            SET duration = ?4, width = ?5, height = ?6, codec = ?7, hdr = ?8, probe_json = ?9,
                probe_error = NULL
            WHERE id = ?1 AND size = ?2 AND modified = ?3 AND gone IS NULL";
        let updated = self.run(
            sql,
            (
                file.0,
                size,
                modified,
                duration,
                width,
                height,
                codec,
                hdr_as_str(info.hdr),
                info.details_json.as_deref(),
            ),
        )?;
        Ok(updated > 0)
    }

    /// Stores a probe failure message for `file` if it still has `stat` and is not gone, clearing any earlier probe
    /// columns.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn set_probe_error(
        &self,
        file: FileId,
        stat: FileStat,
        error: &str,
    ) -> Result<bool, DbError> {
        let (size, modified) = stored(stat);
        let sql = "UPDATE files
            SET duration = NULL, width = NULL, height = NULL, codec = NULL, hdr = NULL,
                probe_json = NULL, probe_error = ?4
            WHERE id = ?1 AND size = ?2 AND modified = ?3 AND gone IS NULL";
        let updated = self.run(sql, (file.0, size, modified, error))?;
        Ok(updated > 0)
    }

    /// Reads the stored key of `item` inside this batch, or `None` when the item is missing or unkeyed.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn item_key(&self, item: ItemId) -> Result<Option<ItemKey>, DbError> {
        let key = self
            .one("SELECT key FROM items WHERE id = ?1", [item.0], |row| {
                row.get::<_, Option<String>>(0)
            })?
            .flatten();
        Ok(key.map(ItemKey::stored))
    }

    /// Whether `item` is there with this key and state.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn item_is(
        &self,
        item: ItemId,
        key: Option<&ItemKey>,
        state: MatchState,
    ) -> Result<bool, DbError> {
        let row = self.one(
            "SELECT key, state FROM items WHERE id = ?1",
            [item.0],
            |row| <(Option<String>, String)>::try_from(row),
        )?;
        Ok(row.is_some_and(|(stored, now)| {
            stored.as_deref() == key.map(ItemKey::as_str) && match_state(&now) == state
        }))
    }

    /// Enqueues `Match` jobs for unmatched items attached to the live file at `path` whose content key is ready.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn enqueue_matches_for_file(&self, path: &VPath) -> Result<(), DbError> {
        let sql = "SELECT i.id, i.kind, i.state, i.key IS NOT NULL, i.season, i.show, s.state
            FROM files f
            JOIN item_files l ON l.file = f.id
            JOIN items i ON i.id = l.item
            LEFT JOIN items s ON s.id = i.show
            WHERE f.source = ?1 AND f.path = ?2 AND f.gone IS NULL";
        let rows = self.rows(sql, (path.source().0, path.path()), |row| {
            <(
                i64,
                String,
                String,
                bool,
                Option<u16>,
                Option<i64>,
                Option<String>,
            )>::try_from(row)
        })?;
        for (id, kind, state, has_key, season, show, show_state) in rows {
            match kind.as_str() {
                "film" if state == "none" && has_key => {
                    self.enqueue_job(JobTarget::Match(ItemId(id)), job_priority::NORMAL)?;
                }
                "episode" => {
                    if let (Some(show_id), Some("none")) = (show, show_state.as_deref()) {
                        self.enqueue_job(JobTarget::Match(ItemId(show_id)), job_priority::NORMAL)?;
                    }
                    if state == "none" && season.is_some() {
                        self.enqueue_job(JobTarget::Match(ItemId(id)), job_priority::NORMAL)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Queues `target` with at least `priority`. If the same `(kind, target)` job already exists, its priority is
    /// raised to `max(priority, excluded.priority)` without resetting its backoff state.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn enqueue_job(&self, target: JobTarget, priority: i32) -> Result<(), DbError> {
        let (kind, id) = target_parts(target);
        let sql = "INSERT INTO jobs (kind, target, priority, attempts, not_before)
            VALUES (?1, ?2, ?3, 0, 0)
            ON CONFLICT (kind, target) DO UPDATE SET priority = max(priority, excluded.priority)";
        self.run(sql, (kind, id, priority)).map(drop)
    }

    /// Counts a run of `job` that comes back for a picture alone.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn count_miss(&self, job: JobId) -> Result<(), DbError> {
        self.run("UPDATE jobs SET misses = misses + 1 WHERE id = ?1", [job.0])
            .map(drop)
    }

    /// Deletes a completed job.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn complete_job(&self, job: JobId) -> Result<(), DbError> {
        self.run("DELETE FROM jobs WHERE id = ?1", [job.0])
            .map(drop)
    }

    /// Increments `attempts` on `job` and sets its earliest retry time to `not_before`, only while its stored attempt
    /// count still equals `expected_attempts`.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn fail_job(
        &self,
        job: JobId,
        expected_attempts: u32,
        not_before: SystemTime,
    ) -> Result<(), DbError> {
        let sql = "UPDATE jobs SET attempts = attempts + 1, not_before = ?2
            WHERE id = ?1 AND attempts = ?3";
        self.run(
            sql,
            (job.0, millis(not_before), i64::from(expected_attempts)),
        )
        .map(drop)
    }
}

impl JobStore for Databases {
    fn playing_item(&self) -> Option<ItemId> {
        self.library.lock().playing
    }

    fn item_metadata(&self, item: ItemId) -> Result<Option<ItemMetadata>, StoreError> {
        let details = Databases::item_details(self, item).map_err(to_store_error)?;
        Ok(details.map(|details| details.metadata))
    }

    fn details_item(&self, item: ItemId) -> Result<Option<DetailsItem>, StoreError> {
        Databases::details_item(self, item).map_err(to_store_error)
    }

    fn folder_is_shared(
        &self,
        item: ItemId,
        source: SourceId,
        folder: Option<&VPath>,
        by_shows: bool,
    ) -> Result<bool, StoreError> {
        let shared = Databases::folder_is_shared(self, item, source, folder, by_shows);
        shared.map_err(to_store_error)
    }

    fn file(&self, file: FileId) -> Result<Option<LibraryFile>, StoreError> {
        Databases::file(self, file).map_err(to_store_error)
    }

    fn file_probe(&self, file: FileId) -> Result<Option<FileProbe>, StoreError> {
        Databases::file_probe(self, file).map_err(to_store_error)
    }

    fn match_item(&self, item: ItemId) -> Result<Option<MatchItem>, StoreError> {
        Databases::match_item(self, item).map_err(to_store_error)
    }

    fn show_episodes_to_match(&self, show: ItemId) -> Result<Vec<(ItemId, u16, u16)>, StoreError> {
        Databases::show_episodes_to_match(self, show).map_err(to_store_error)
    }

    fn next_job(
        &self,
        now: SystemTime,
        kinds: &[JobKind],
        skip_item: Option<ItemId>,
    ) -> Result<Option<Job>, StoreError> {
        Databases::next_job(self, now, kinds, skip_item).map_err(to_store_error)
    }

    fn write_jobs(
        &self,
        now: SystemTime,
        change: &mut dyn FnMut(&dyn JobWrite) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let mut library = self.library.lock();
        let playing = library.playing;
        let batch = begin_batch(&mut library.connection, playing, &self.user, now)
            .map_err(to_store_error)?;
        change(&batch)?;
        finish_batch(batch).map_err(to_store_error)
    }
}

impl JobWrite for LibraryBatch<'_> {
    fn playing_item(&self) -> Option<ItemId> {
        self.playing
    }

    fn item_is(
        &self,
        item: ItemId,
        key: Option<&ItemKey>,
        state: MatchState,
    ) -> Result<bool, StoreError> {
        LibraryBatch::item_is(self, item, key, state).map_err(to_store_error)
    }

    fn save_details(
        &self,
        item: ItemId,
        metadata: &ItemMetadata,
        saved: Saved,
    ) -> Result<(), StoreError> {
        LibraryBatch::save_details(self, item, metadata, saved).map_err(to_store_error)
    }

    fn count_miss(&self, job: JobId) -> Result<(), StoreError> {
        LibraryBatch::count_miss(self, job).map_err(to_store_error)
    }

    fn set_fingerprint(
        &self,
        file: FileId,
        stat: FileStat,
        hash: &[u8; 32],
    ) -> Result<bool, StoreError> {
        LibraryBatch::set_fingerprint(self, file, stat, hash).map_err(to_store_error)
    }

    fn set_probe(
        &self,
        file: FileId,
        stat: FileStat,
        info: &ProbeInfo,
    ) -> Result<bool, StoreError> {
        LibraryBatch::set_probe(self, file, stat, info).map_err(to_store_error)
    }

    fn set_probe_error(
        &self,
        file: FileId,
        stat: FileStat,
        error: &str,
    ) -> Result<bool, StoreError> {
        LibraryBatch::set_probe_error(self, file, stat, error).map_err(to_store_error)
    }

    fn set_match(
        &self,
        item: ItemId,
        key: &ItemKey,
        by_user: bool,
    ) -> Result<Option<ItemId>, StoreError> {
        LibraryBatch::set_match(self, item, key, by_user).map_err(to_store_error)
    }

    fn item_key(&self, item: ItemId) -> Result<Option<ItemKey>, StoreError> {
        LibraryBatch::item_key(self, item).map_err(to_store_error)
    }

    fn enqueue_matches_for_file(&self, path: &VPath) -> Result<(), StoreError> {
        LibraryBatch::enqueue_matches_for_file(self, path).map_err(to_store_error)
    }

    fn needs_review(&self, item: ItemId) -> Result<(), StoreError> {
        LibraryBatch::needs_review(self, item).map_err(to_store_error)
    }

    fn enqueue_job(&self, target: JobTarget, priority: i32) -> Result<(), StoreError> {
        LibraryBatch::enqueue_job(self, target, priority).map_err(to_store_error)
    }

    fn complete_job(&self, job: JobId) -> Result<(), StoreError> {
        LibraryBatch::complete_job(self, job).map_err(to_store_error)
    }

    fn fail_job(
        &self,
        job: JobId,
        expected_attempts: u32,
        not_before: SystemTime,
    ) -> Result<(), StoreError> {
        LibraryBatch::fail_job(self, job, expected_attempts, not_before).map_err(to_store_error)
    }
}

fn hdr_as_str(hdr: HdrKind) -> &'static str {
    match hdr {
        HdrKind::Sdr => "sdr",
        HdrKind::Hdr10 => "hdr10",
        HdrKind::Hlg => "hlg",
        HdrKind::DolbyVision => "dv",
    }
}

fn hdr_from_str(hdr: &str) -> HdrKind {
    match hdr {
        "sdr" => HdrKind::Sdr,
        "hdr10" => HdrKind::Hdr10,
        "hlg" => HdrKind::Hlg,
        _ => HdrKind::DolbyVision,
    }
}

/// Kind of an item as stored. An episode has a show and a number.
fn item_kind(
    kind: &str,
    show: Option<i64>,
    season: Option<u16>,
    episode: Option<u16>,
) -> MatchItemKind {
    match (kind, show, episode) {
        ("film", ..) => MatchItemKind::Film,
        ("show", ..) => MatchItemKind::Show,
        (_, Some(show), Some(episode)) => MatchItemKind::Episode {
            show: ItemId(show),
            season,
            episode,
        },
        _ => MatchItemKind::Other,
    }
}

fn match_state(state: &str) -> MatchState {
    match state {
        "none" => MatchState::None,
        "review" => MatchState::Review,
        "found" => MatchState::Found,
        _ => MatchState::Chosen,
    }
}

/// What the column `items.enriched` says.
fn saved_from(enriched: Option<i64>) -> Saved {
    match enriched {
        None => Saved::Never,
        Some(0) => Saved::Empty,
        Some(1) => Saved::Files,
        Some(at) => Saved::Provider(from_millis(at)),
    }
}

/// The value of the column `items.enriched` for `saved`.
pub(crate) fn enriched(saved: Saved) -> Option<i64> {
    match saved {
        Saved::Never => None,
        Saved::Empty => Some(0),
        Saved::Files => Some(1),
        Saved::Provider(at) => Some(millis(at)),
    }
}

/// A time as the queue and the items store it, in milliseconds since 1970.
fn from_millis(millis: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(u64::try_from(millis).unwrap_or(0))
}

fn target_parts(target: JobTarget) -> (&'static str, i64) {
    match target {
        JobTarget::Fingerprint(file) => ("fingerprint", file.0),
        JobTarget::Probe(file) => ("probe", file.0),
        JobTarget::Match(item) => ("match", item.0),
        JobTarget::Enrich(item) => ("enrich", item.0),
    }
}

fn read_job(row: &Row<'_>) -> rusqlite::Result<Job> {
    <(i64, String, i64, i32, i64, i64, i64)>::try_from(row).map(
        |(id, kind, target, priority, attempts, not_before, misses)| {
            let target = match kind.as_str() {
                "fingerprint" => JobTarget::Fingerprint(FileId(target)),
                "probe" => JobTarget::Probe(FileId(target)),
                "enrich" => JobTarget::Enrich(ItemId(target)),
                _ => JobTarget::Match(ItemId(target)),
            };
            Job {
                id: JobId(id),
                target,
                priority,
                attempts: u32::try_from(attempts).unwrap_or(u32::MAX),
                misses: u32::try_from(misses).unwrap_or(u32::MAX),
                not_before: from_millis(not_before),
            }
        },
    )
}

#[cfg(test)]
mod tests;
