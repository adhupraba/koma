//! What `library.db` holds: files, the items they belong to, and when each source was last listed. Changes are made in
//! batches, each in one transaction. Where the key of an item changes or an item is gone, `user.db` is changed first
//! (ADR-0062).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use koma_core::{
    BesideFile, Credit, CreditRole, FileId, FileStat, ItemId, ItemKey, ItemKind, ItemMetadata,
    LibraryFile, LibraryStore, LibraryWrite, Saved, SourceFolder, SourceId, StoreError, VPath,
    job_priority,
};
use rusqlite::types::FromSql;
use rusqlite::{
    Connection, OptionalExtension, Params, Row, Transaction, TransactionBehavior, params,
};

use crate::Databases;
use crate::error::{DbError, DbFile};
use crate::jobs::enriched;
use crate::title::{clean, sort_title};
use crate::user::{TakenBack, UserDb, millis};

pub(crate) const FILE: DbFile = DbFile::Library;

/// How long a missing file stays in `library.db` (ADR-0027, ADR-0073), in milliseconds.
const KEPT: i64 = 30 * 24 * 60 * 60 * 1000;

/// Maximum number of files deleted in one [`Databases::clean_up`] transaction (ADR-0073).
const CLEAN_UP_BATCH: usize = 200;

/// The library.
impl Databases {
    /// The files that the library knows in a source, by path, also those that are gone.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be read, and [`DbError::UnknownValue`] for a path that
    /// Koma would not have written.
    pub fn files(&self, source: SourceId) -> Result<Vec<LibraryFile>, DbError> {
        let sql = "SELECT id, path, size, modified, gone IS NOT NULL, hash IS NOT NULL
            FROM files WHERE source = ?1 ORDER BY path";
        let library = self.library.lock();
        let rows = all(&library.connection, sql, [source.0], |row| {
            <(i64, String, i64, i64, bool, bool)>::try_from(row)
        })?;
        rows.into_iter()
            .map(|(id, path, size, modified, gone, fingerprinted)| {
                stored_path(source.0, path).map(|path| LibraryFile {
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
            .collect()
    }

    /// The NFO and local artwork files that the library remembers beside videos in a source, by path.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be read, and [`DbError::UnknownValue`] for a
    /// path that Koma would not have written.
    pub fn beside_files(&self, source: SourceId) -> Result<Vec<BesideFile>, DbError> {
        let sql = "SELECT path, size, modified FROM beside_files WHERE source = ?1 ORDER BY path";
        let library = self.library.lock();
        let rows = all(&library.connection, sql, [source.0], |row| {
            <(String, i64, i64)>::try_from(row)
        })?;
        rows.into_iter()
            .map(|(path, size, modified)| {
                stored_path(source.0, path).map(|path| BesideFile {
                    path,
                    stat: FileStat {
                        size: size.cast_unsigned(),
                        modified: from_nanos(modified),
                    },
                })
            })
            .collect()
    }

    /// Changes the library at the time `now`. Everything that `change` does through the batch is saved together when it returns
    /// `Ok`, and nothing when it returns an error or panics. Keep batches short, because others wait for the library
    /// meanwhile.
    ///
    /// `change` must not call this, [`Databases::files`], [`Databases::beside_files`], [`Databases::clean_up`], [`Databases::file`],
    /// [`Databases::file_probe`], [`Databases::match_item`], [`Databases::show_episodes_to_match`],
    /// [`Databases::details_item`], [`Databases::folder_is_shared`], [`Databases::queue_old_details`],
    /// [`Databases::next_job`] or [`JobStore::write_jobs`](koma_core::JobStore::write_jobs): it would wait for its own
    /// end. What the screens read can be used, and does not see the changes yet.
    ///
    /// # Errors
    /// The error of `change`, and [`DbError::Sqlite`] or [`DbError::Damaged`] when the changes cannot be saved.
    pub fn write<T>(
        &self,
        now: SystemTime,
        change: impl FnOnce(&LibraryBatch<'_>) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        let mut library = self.library.lock();
        let playing = library.playing;
        let batch = begin_batch(&mut library.connection, playing, &self.user, now)?;
        let done = change(&batch)?;
        finish_batch(batch).map(|()| done)
    }

    /// Forgets up to 200 files that belong to a removed source or have been missing for more than 30 days (once every
    /// source has been listed completely since then), and items without files. What the user did with them stays
    /// (ADR-0073). Returns whether more work remains.
    ///
    /// # Errors
    /// See [`UserDb`]; the same for `library.db`. Calling it again finishes what was left.
    pub fn clean_up(&self, now: SystemTime) -> Result<bool, DbError> {
        // The sources are read inside the batch, so that no file of a new one can be written in between.
        self.write(now, |batch| batch.clean_up_step(CLEAN_UP_BATCH))
    }
}

/// A role as it is stored.
fn role_name(role: CreditRole) -> &'static str {
    match role {
        CreditRole::Director => "director",
        CreditRole::Writer => "writer",
        CreditRole::Music => "music",
        CreditRole::Editor => "editor",
        CreditRole::Cast => "cast",
    }
}

/// Packs an sRGB triple into a `24`-bit integer (`0..=0xFF_FFFF`).
pub(crate) fn pack_rgb(rgb: [u8; 3]) -> i64 {
    i64::from(u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]))
}

/// Unpacks a `24`-bit integer stored by [`pack_rgb`] back into an sRGB triple.
pub(crate) fn unpack_rgb(packed: i64) -> Option<[u8; 3]> {
    let val = u32::try_from(packed).ok().filter(|&v| v <= 0x00ff_ffff)?;
    let [_, r, g, b] = val.to_be_bytes();
    Some([r, g, b])
}

/// Changes of `library.db` that are saved together, from [`Databases::write`].
///
/// Every call fails with [`DbError::Sqlite`] or [`DbError::Damaged`] when a file cannot be read or written. Return the error
/// from the batch then, so that nothing half done is saved.
pub struct LibraryBatch<'a> {
    library: Transaction<'a>,
    user: &'a UserDb,
    /// The item currently playing, captured under the library lock when this batch began.
    pub(crate) playing: Option<ItemId>,
    /// In milliseconds since 1970.
    now: i64,
    /// The time from which on something counts as missing that goes now.
    missing_since: i64,
    /// Items that got a file. What the user chose for their content before is used at the end, because an item can become part of
    /// another one then, while the caller still adds files to it.
    added: RefCell<Vec<i64>>,
}

/// The number of an episode in the table `choices`; `:` for anything else.
macro_rules! episode {
    () => {
        "ifnull(season, '') || ':' || ifnull(episode, '')"
    };
}

/// Files.
impl LibraryBatch<'_> {
    /// Stores a file that a listing has found. One that is known keeps its id and its items; if it has changed, its
    /// fingerprint is forgotten until [`LibraryBatch::set_fingerprint`]. Give a new one its items in the same batch.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn save_file(&self, path: &VPath, stat: FileStat) -> Result<FileId, DbError> {
        let sql = "INSERT INTO files (source, path, size, modified) VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT (source, path) DO UPDATE SET
                hash = CASE WHEN size = excluded.size AND modified = excluded.modified THEN hash END,
                duration = CASE WHEN size = excluded.size AND modified = excluded.modified THEN duration END,
                width = CASE WHEN size = excluded.size AND modified = excluded.modified THEN width END,
                height = CASE WHEN size = excluded.size AND modified = excluded.modified THEN height END,
                codec = CASE WHEN size = excluded.size AND modified = excluded.modified THEN codec END,
                hdr = CASE WHEN size = excluded.size AND modified = excluded.modified THEN hdr END,
                probe_json = CASE WHEN size = excluded.size AND modified = excluded.modified THEN probe_json END,
                probe_error = CASE WHEN size = excluded.size AND modified = excluded.modified THEN probe_error END,
                size = excluded.size, modified = excluded.modified, gone = NULL
            RETURNING id";
        let (size, modified) = stored(stat);
        let params = (path.source().0, path.path(), size, modified);
        self.value(sql, params).map(FileId)
    }

    /// Marks a file that a complete listing of its folder did not find. It stays for 30 days, in case it comes back or
    /// has moved. Mark the missing files of a listing before the fingerprints of the new ones are stored.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn file_gone(&self, file: FileId) -> Result<(), DbError> {
        let sql = "UPDATE files SET gone = ifnull(gone, ?2) WHERE id = ?1";
        self.run(sql, (file.0, self.missing_since)).map(drop)
    }

    /// Notes that a source was listed completely, except for folders that are left out, and when that started.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn listed(&self, source: SourceId, started: SystemTime) -> Result<(), DbError> {
        let sql = "INSERT OR REPLACE INTO listings VALUES (?1, ?2)";
        self.run(sql, (source.0, millis(started))).map(drop)
    }

    /// Remembers a file beside videos with its size and modification time.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn save_beside(&self, file: &BesideFile) -> Result<(), DbError> {
        let sql = "INSERT INTO beside_files (source, path, size, modified) VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT (source, path) DO UPDATE SET size = excluded.size, modified = excluded.modified";
        let (size, modified) = stored(file.stat);
        self.run(
            sql,
            (file.path.source().0, file.path.path(), size, modified),
        )
        .map(drop)
    }

    /// Forgets a file beside videos.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn forget_beside(&self, path: &VPath) -> Result<(), DbError> {
        let sql = "DELETE FROM beside_files WHERE source = ?1 AND path = ?2";
        self.run(sql, (path.source().0, path.path())).map(drop)
    }

    /// Queues the details of the items of these video files anew, and the match of a film or show that has none
    /// (D31). Each job gets a new row so a running job cannot clear the fresh wish, keeping the higher priority if a
    /// row already existed.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn beside_changed(&self, files: &[FileId]) -> Result<(), DbError> {
        if files.is_empty() {
            return Ok(());
        }
        let ids: Vec<i64> = files.iter().map(|file| file.0).collect();
        let ids_json = format!("{ids:?}");
        let sql = "WITH affected(id) AS (
                SELECT l.item FROM item_files l
                WHERE l.file IN (SELECT value FROM json_each(?1))
                UNION
                SELECT i.show FROM item_files l
                JOIN items i ON i.id = l.item
                WHERE l.file IN (SELECT value FROM json_each(?1)) AND i.show IS NOT NULL
            )
            SELECT i.id, i.kind, i.state,
                CASE
                    WHEN i.kind = 'film' AND i.state IN ('none', 'review') THEN
                        NOT EXISTS (
                            SELECT 1 FROM item_files l
                            JOIN files f ON f.id = l.file
                            WHERE l.item = i.id AND f.gone IS NULL AND f.size <> 0 AND f.hash IS NULL
                        )
                    WHEN i.kind = 'show' AND i.state IN ('none', 'review') THEN
                        NOT EXISTS (
                            SELECT 1 FROM items e
                            JOIN item_files l ON l.item = e.id
                            JOIN files f ON f.id = l.file
                            WHERE e.show = i.id AND f.gone IS NULL AND f.size <> 0 AND f.hash IS NULL
                        )
                    ELSE 0
                END
            FROM affected a
            JOIN items i ON i.id = a.id
            ORDER BY i.id";
        let affected = self.rows(sql, [ids_json], |row| {
            <(i64, String, String, bool)>::try_from(row)
        })?;
        if affected.is_empty() {
            return Ok(());
        }
        let mut delete = FILE.sqlite(
            self.library
                .prepare("DELETE FROM jobs WHERE kind = ?1 AND target = ?2 RETURNING priority"),
        )?;
        let mut insert = FILE.sqlite(
            self.library
                .prepare("INSERT INTO jobs (kind, target, priority) VALUES (?1, ?2, ?3)"),
        )?;
        let mut requeue = |kind: &str, target: i64, min_priority: i32| -> Result<(), DbError> {
            let old: Vec<i32> = FILE.sqlite(
                delete
                    .query_map((kind, target), |row| row.get(0))
                    .and_then(Iterator::collect),
            )?;
            let priority = old.into_iter().fold(min_priority, i32::max);
            FILE.sqlite(insert.execute((kind, target, priority)))?;
            Ok(())
        };
        for (id, kind, state, can_match) in affected {
            if matches!(kind.as_str(), "episode" | "other")
                || matches!(state.as_str(), "found" | "chosen")
            {
                requeue("enrich", id, job_priority::DETAILS)?;
            }
            if can_match {
                requeue("match", id, job_priority::NORMAL)?;
            }
        }
        Ok(())
    }

    /// Stores the fingerprint of a file, by the SHA-256 of its first and last 64 KiB and the size and time it had then. Tells
    /// whether that was still the file: if it has changed or is gone, nothing is stored.
    ///
    /// A new file with the content of one that is gone is that file, moved: it takes its row and its match. A copy of a file that
    /// has a match, or that the user kept as its name has it, joins its items as another version. The state of an item without
    /// a match goes with its key. So the id of the file and those of its items may be gone after this.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn set_fingerprint(
        &self,
        file: FileId,
        stat: FileStat,
        hash: &[u8; 32],
    ) -> Result<bool, DbError> {
        let (size, modified) = stored(stat);
        let sql = "SELECT content FROM files
            WHERE id = ?1 AND size = ?2 AND modified = ?3 AND gone IS NULL";
        let before = self.one(sql, (file.0, size, modified), |row| {
            row.get::<_, Option<String>>(0)
        })?;
        let Some(before) = before else {
            return Ok(false);
        };
        let content = ItemKey::file(stat.size, hash);
        let content = content.as_str();
        let sql = "UPDATE files SET hash = ?2, content = ?3 WHERE id = ?1";
        self.run(sql, (file.0, hash, content))?;
        let sql =
            "SELECT id FROM files WHERE hash = ?1 AND size = ?2 AND gone IS NOT NULL AND NOT ?3
            ORDER BY gone DESC, id LIMIT 1";
        let gone = self.one(sql, (hash, size, before.is_some()), |row| row.get(0))?;
        let file = match gone {
            Some(gone) => self.move_file(gone, file.0)?,
            None => file.0,
        };
        if before.is_some_and(|before| before != content) {
            self.leave_chosen(file)?;
        }
        self.join_copy(file)?;
        for item in self.items_of(file)? {
            self.set_content_key(item)?;
            self.use_choice(item)?;
        }
        // One that the user keeps as its name has it may only now have a key, or a file with a new content.
        let sql = "SELECT item FROM item_files JOIN items ON items.id = item
            WHERE file = ?1 AND chosen AND key GLOB 'file:*'";
        for item in self.column(sql, [file])? {
            self.keep(item)?;
        }
        let sql = concat!(
            "SELECT ",
            episode!(),
            ", key FROM item_files JOIN items ON items.id = item
            WHERE file = ?1 AND chosen AND key IS NOT NULL"
        );
        for (episode, key) in all(&self.library, sql, [file], |row| {
            <(String, String)>::try_from(row)
        })? {
            self.user.choose(content, &episode, &key)?;
        }
        for item in self.items_of(file)? {
            self.join_copies(item)?;
        }
        Ok(true)
    }

    /// Takes a file with new content out of the items that the user chose a match for with its old content. It can be another
    /// film under the same name, so the user is asked again. In a film in several parts the first one decides. What the user
    /// kept as its name has it stays kept.
    fn leave_chosen(&self, file: i64) -> Result<(), DbError> {
        let sql = "SELECT item, version FROM item_files f JOIN items ON items.id = item
            WHERE file = ?1 AND chosen AND key GLOB 'tmdb:*' AND NOT EXISTS (
                SELECT 1 FROM item_files o
                WHERE o.item = f.item AND o.version = f.version AND o.part < f.part)";
        let places = all(&self.library, sql, [file], |row| {
            <(i64, i64)>::try_from(row)
        })?;
        for (item, version) in places {
            self.split_off(item, version, "review")?;
            // What is left may only have been found.
            let sql = "UPDATE items SET state = 'found' WHERE id = ?1
                AND NOT EXISTS (SELECT 1 FROM item_files WHERE item = ?1 AND chosen)";
            self.run(sql, [item])?;
            self.drop_empty(&[item])?;
        }
        let sql = "UPDATE item_files SET chosen = 0
            WHERE file = ?1 AND item IN (SELECT id FROM items WHERE key GLOB 'tmdb:*')";
        self.run(sql, [file]).map(drop)
    }

    /// Makes an item of its own from a version of one: of the same kind, show, season, episode and time, in the given state,
    /// not chosen, and with what the names of its files say.
    fn split_off(&self, item: i64, version: i64, state: &str) -> Result<i64, DbError> {
        let sql = "INSERT INTO items (kind, title, sort_title, year, show, season, episode, added, state)
            SELECT kind, title, sort_title, year, show, season, episode, added, ?2 FROM items WHERE id = ?1
            RETURNING id";
        let new: i64 = self.value(sql, (item, state))?;
        let sql = "UPDATE item_files SET item = ?3, version = 1 WHERE item = ?1 AND version = ?2";
        self.run(sql, [item, version, new])?;
        self.run("UPDATE item_files SET chosen = 0 WHERE item = ?1", [new])?;
        self.forget_details(new).map(|()| new)
    }

    /// Leaves of an item only what the names say about it: no provider's title, ids, details, credits or genres.
    fn forget_details(&self, item: i64) -> Result<(), DbError> {
        self.save_metadata(ItemId(item), &ItemMetadata::default())
            .map(drop)
    }

    fn items_of(&self, file: i64) -> Result<Vec<i64>, DbError> {
        self.column("SELECT item FROM item_files WHERE file = ?1", [file])
    }

    /// Puts the file `gone` in the place of `new`, whose row goes, and returns the row that stays.
    fn move_file(&self, gone: i64, new: i64) -> Result<i64, DbError> {
        let sql = "SELECT DISTINCT item FROM item_files WHERE file IN (?1, ?2)";
        let items = self.column::<i64>(sql, [gone, new])?;
        let sql = "SELECT EXISTS (SELECT 1 FROM item_files JOIN items ON items.id = item
            WHERE file = ?1 AND key GLOB 'tmdb:*')";
        let matched = self.value::<bool>(sql, [gone])?;
        if !matched {
            // Only the name tells what the file is, and the new name is the better one.
            let sql = "UPDATE items SET added = ifnull(
                    (SELECT min(i.added) FROM items i JOIN item_files ON i.id = item WHERE file = ?1), added)
                WHERE id IN (SELECT item FROM item_files WHERE file = ?2)";
            self.run(sql, [gone, new])?;
            self.run("DELETE FROM item_files WHERE file = ?1", [gone])?;
            let sql = "UPDATE item_files SET file = ?1 WHERE file = ?2";
            self.run(sql, [gone, new])?;
        }
        let saved_probe_job = self.reconcile_moved_probe_job(gone, new)?;
        let sql = "DELETE FROM files WHERE id = ?1
            RETURNING source, path, modified, duration, width, height, codec, hdr, probe_json, probe_error,
                name_title, name_year";
        let (
            source,
            path,
            modified,
            duration,
            width,
            height,
            codec,
            hdr,
            probe_json,
            probe_error,
            name_title,
            name_year,
        ) = self.row(sql, [new], |row| {
            <(
                i64,
                String,
                i64,
                Option<i64>,
                Option<i64>,
                Option<i64>,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<u16>,
            )>::try_from(row)
        })?;
        // The new name is the better one, also when the match stays. But a match can be taken back, so a name without a
        // title does not replace what the old one said about a file that has one.
        let sql = "UPDATE files SET source = ?2, path = ?3, modified = ?4, gone = NULL,
                name_title = CASE WHEN ?14 AND ifnull(?12, '') = '' THEN name_title ELSE ?12 END,
                name_year = CASE WHEN ?14 AND ifnull(?12, '') = '' THEN name_year ELSE ?13 END,
                duration = CASE WHEN hdr IS NULL AND probe_error IS NULL THEN ?5 ELSE duration END,
                width = CASE WHEN hdr IS NULL AND probe_error IS NULL THEN ?6 ELSE width END,
                height = CASE WHEN hdr IS NULL AND probe_error IS NULL THEN ?7 ELSE height END,
                codec = CASE WHEN hdr IS NULL AND probe_error IS NULL THEN ?8 ELSE codec END,
                hdr = CASE WHEN hdr IS NULL AND probe_error IS NULL THEN ?9 ELSE hdr END,
                probe_json = CASE WHEN hdr IS NULL AND probe_error IS NULL THEN ?10 ELSE probe_json END,
                probe_error = CASE WHEN hdr IS NULL AND probe_error IS NULL THEN ?11 ELSE probe_error END
            WHERE id = ?1";
        self.run(
            sql,
            (
                gone,
                source,
                path,
                modified,
                duration,
                width,
                height,
                codec,
                hdr,
                probe_json,
                probe_error,
                name_title,
                name_year,
                matched,
            ),
        )?;
        if let Some((attempts, not_before)) = saved_probe_job {
            let sql = "UPDATE jobs SET attempts = ?2, not_before = ?3
                WHERE kind = 'probe' AND target = ?1";
            self.run(sql, [gone, attempts, not_before])?;
        }
        self.drop_empty(&items)?;
        Ok(gone)
    }

    /// Reconciles pending `probe` jobs before `move_file` deletes `new`, returning `(attempts, not_before)` so the
    /// surviving job's backoff is preserved when `gone`'s modification time changes.
    fn reconcile_moved_probe_job(
        &self,
        gone: i64,
        new: i64,
    ) -> Result<Option<(i64, i64)>, DbError> {
        let is_probed = |id| {
            self.value::<bool>(
                "SELECT hdr IS NOT NULL OR probe_error IS NOT NULL FROM files WHERE id = ?1",
                [id],
            )
        };
        if !is_probed(gone)? {
            if is_probed(new)? {
                let sql = "DELETE FROM jobs WHERE kind = 'probe' AND target = ?1";
                self.run(sql, [gone])?;
            } else if let Some((priority, attempts, not_before)) = self.one(
                "SELECT priority, attempts, not_before FROM jobs
                 WHERE kind = 'probe' AND target = ?1",
                [new],
                |row| <(i64, i64, i64)>::try_from(row),
            )? {
                self.run(
                    "INSERT INTO jobs (kind, target, priority, attempts, not_before)
                     VALUES ('probe', ?1, ?2, ?3, ?4)
                     ON CONFLICT (kind, target) DO UPDATE SET
                         priority = max(priority, excluded.priority),
                         attempts = min(attempts, excluded.attempts),
                         not_before = min(not_before, excluded.not_before)",
                    [gone, priority, attempts, not_before],
                )?;
            }
        }
        self.one(
            "SELECT attempts, not_before FROM jobs WHERE kind = 'probe' AND target = ?1",
            [gone],
            |row| <(i64, i64)>::try_from(row),
        )
    }

    /// If no item of this file has a match, but one of another file with the same content has: moves it to the items of that
    /// file, with the state of the content.
    fn join_copy(&self, file: i64) -> Result<(), DbError> {
        let sql = "SELECT other.id FROM files JOIN files other USING (hash, size)
            WHERE files.id = ?1 AND EXISTS (
                SELECT 1 FROM item_files JOIN items ON items.id = item
                WHERE file = other.id AND state IN ('found', 'chosen'))
            AND NOT EXISTS (
                SELECT 1 FROM item_files JOIN items ON items.id = item
                WHERE file = files.id AND state IN ('found', 'chosen'))
            ORDER BY (SELECT max(chosen) FROM item_files WHERE file = other.id) DESC LIMIT 1";
        let Some(other) = self.one(sql, [file], |row| row.get::<_, i64>(0))? else {
            return Ok(());
        };
        let left = self.items_of(file)?;
        let sql = "SELECT content FROM files WHERE id = ?1
            AND EXISTS (SELECT 1 FROM item_files JOIN items ON items.id = item WHERE file = ?1 AND key = content)";
        let old = self.one(sql, [file], |row| row.get::<_, String>(0))?;
        self.run("DELETE FROM item_files WHERE file = ?1", [file])?;
        let sql = "SELECT item, version, part, chosen, key, NOT EXISTS (
                SELECT 1 FROM item_files o
                WHERE o.item = f.item AND o.version = f.version AND o.part < f.part)
            FROM item_files f JOIN items ON items.id = item WHERE file = ?1";
        let places = all(&self.library, sql, [other], |row| {
            <(i64, i64, i64, bool, Option<String>, bool)>::try_from(row)
        })?;
        for (item, version, part, chosen, key, first) in places {
            // The state of a later part is not that of the film.
            if let (Some(old), Some(key), true) = (&old, &key, first) {
                self.user.copy_state(old, key)?;
            }
            // The copies of the parts of one version make one version again: the first that lacks this part and whose files
            // are all copies of other parts of that version. Otherwise a new one.
            let sql = "INSERT INTO item_files SELECT ?1, ?2, ifnull(min(version),
                    (SELECT max(version) + 1 FROM item_files WHERE item = ?1)), ?4, ?5
                FROM item_files candidate WHERE item = ?1
                AND version NOT IN (SELECT version FROM item_files WHERE item = ?1 AND part = ?4)
                AND NOT EXISTS (
                    SELECT 1 FROM item_files f JOIN files ON files.id = f.file
                    WHERE f.item = ?1 AND f.version = candidate.version AND NOT EXISTS (
                        SELECT 1 FROM item_files o JOIN files original ON original.id = o.file
                        WHERE o.item = ?1 AND o.version = ?3 AND o.part <> ?4
                            AND original.hash = files.hash))";
            self.run(sql, (item, file, version, part, chosen))?;
        }
        self.drop_empty(&left)
    }

    /// Gives an item without a match the key of the content of its first file, if that is known.
    fn set_content_key(&self, item: i64) -> Result<(), DbError> {
        let sql = "SELECT key, size, hash FROM item_files f JOIN files ON files.id = file JOIN items ON items.id = item
            WHERE item = ?1 AND (key IS NULL OR key GLOB 'file:*') AND hash IS NOT NULL
                AND NOT EXISTS (SELECT 1 FROM item_files o
                    WHERE o.item = f.item AND (o.version, o.part) < (f.version, f.part))";
        let first = self.one(sql, [item], |row| {
            <(Option<String>, i64, [u8; 32])>::try_from(row)
        })?;
        let Some((old, size, hash)) = first else {
            return Ok(());
        };
        let key = ItemKey::file(size.cast_unsigned(), &hash);
        let key = key.as_str();
        if let Some(old) = old.filter(|old| old.as_str() != key) {
            // Content that the library knows from another file has a state of its own.
            let sql = "SELECT EXISTS (SELECT 1 FROM items WHERE key = ?1)
                OR EXISTS (SELECT 1 FROM old_keys WHERE key = ?1)";
            if !self.value::<bool>(sql, [key])? {
                self.user.copy_state(&old, key)?;
            }
            self.retire(Some(&old))?;
        }
        let sql = "UPDATE items SET key = ?2 WHERE id = ?1";
        self.run(sql, (item, key)).map(drop)
    }

    /// Gives an item without a match the one that the user chose for its content before, if there is one, and returns the item that
    /// has it.
    fn use_choice(&self, item: i64) -> Result<Option<i64>, DbError> {
        let sql = concat!(
            "SELECT key, ",
            episode!(),
            " FROM items WHERE id = ?1 AND key IS NOT NULL"
        );
        let Some((key, episode)) =
            self.one(sql, [item], |row| <(String, String)>::try_from(row))?
        else {
            return Ok(None);
        };
        self.user
            .choice(&key, &episode)?
            .map(|chosen| {
                if chosen.starts_with("file:") {
                    // The user chose what the name of the file says (ADR-0070).
                    self.keep(item).map(|()| item)
                } else {
                    self.match_item(item, &chosen, true)
                }
            })
            .transpose()
    }

    /// Notes that the user wants an item as the names of its files have it: chosen, with the choice of its key stored for
    /// the content of its files, and with its copies.
    fn keep(&self, item: i64) -> Result<(), DbError> {
        self.run("UPDATE item_files SET chosen = 1 WHERE item = ?1", [item])?;
        self.run("UPDATE items SET state = 'chosen' WHERE id = ?1", [item])?;
        let sql = concat!(
            "SELECT content, ",
            episode!(),
            ", key FROM item_files JOIN files ON files.id = file JOIN items ON items.id = item
            WHERE item = ?1 AND content IS NOT NULL AND key IS NOT NULL"
        );
        let files = all(&self.library, sql, [item], |row| {
            <(String, String, String)>::try_from(row)
        })?;
        for (content, episode, key) in files {
            self.user.choose(&content, &episode, &key)?;
        }
        self.join_copies(item)
    }

    /// Takes the match of a film, an episode or another video away: each version becomes an item of its own again, with
    /// the key of its content. Notes in `back` what goes with it in `user.db`. Returns those items; the first is `item`,
    /// which keeps a version with a file that is to be seen if there is one. An item without a match stays as it is.
    fn unmatch(&self, item: i64, back: &mut TakenBack) -> Result<Vec<i64>, DbError> {
        let sql = "SELECT key FROM items WHERE id = ?1 AND key GLOB 'tmdb:*'";
        let Some(old) = self.one(sql, [item], |row| row.get::<_, String>(0))? else {
            return Ok(vec![item]);
        };
        let mut items = vec![item];
        for version in self.versions_to_see_first(item)?.into_iter().skip(1) {
            items.push(self.split_off(item, version, "none")?);
        }
        // A part that is added later goes to the first version.
        self.run("UPDATE item_files SET version = 1 WHERE item = ?1", [item])?;
        self.run("UPDATE item_files SET chosen = 0 WHERE item = ?1", [item])?;
        for &item in &items {
            let sql = concat!(
                "SELECT content, ",
                episode!(),
                " FROM item_files JOIN files ON files.id = file JOIN items ON items.id = item
                WHERE item = ?1 AND content IS NOT NULL ORDER BY part"
            );
            let contents = all(&self.library, sql, [item], |row| {
                <(String, String)>::try_from(row)
            })?;
            let key = contents.first().map(|(content, _)| content.clone());
            let sql = "UPDATE items SET key = ?2, state = 'none' WHERE id = ?1";
            self.run(sql, (item, &key))?;
            back.states.extend(key.map(|key| (old.clone(), key)));
            back.choices.extend(contents);
        }
        self.forget_details(item)?;
        self.retire(Some(&old))?;
        Ok(items)
    }

    /// The versions of an item, those with a file that is to be seen first, each group by number. A file is not to be
    /// seen when it is gone, lies in a folder that is left out, or belongs to a source that was removed.
    fn versions_to_see_first(&self, item: i64) -> Result<Vec<i64>, DbError> {
        let sql = "SELECT version, source, path, gone IS NULL FROM item_files JOIN files ON files.id = file
            WHERE item = ?1";
        let files = all(&self.library, sql, [item], |row| {
            <(i64, i64, String, bool)>::try_from(row)
        })?;
        let sources = self.user.sources()?;
        let mut versions = BTreeMap::new();
        for (version, source, path, here) in files {
            let folders = self.user.source_folders(SourceId(source))?;
            let path = stored_path(source, path)?;
            let seen = here
                && sources.iter().any(|known| known.id.0 == source)
                && !folders.iter().any(|folder| folder.leaves_out(&path));
            *versions.entry(version).or_insert(false) |= seen;
        }
        let mut versions: Vec<_> = versions.into_iter().collect();
        versions.sort_by_key(|&(_, seen)| !seen);
        Ok(versions.into_iter().map(|(version, _)| version).collect())
    }

    /// Takes the match of a show and of the episodes of that match away, and keeps the show as its names have it. Episodes
    /// that the user matched to another show keep their match.
    fn keep_show(&self, show: i64) -> Result<(), DbError> {
        let sql = "SELECT key FROM items WHERE id = ?1 AND key GLOB 'tmdb:show:*'";
        if let Some(old) = self.one(sql, [show], |row| row.get::<_, String>(0))? {
            let mut back = TakenBack::default();
            let sql = "SELECT id FROM items WHERE show = ?1 AND key GLOB ?2";
            let episodes = format!("{}:*", old.replacen("show", "episode", 1));
            for episode in self.column(sql, (show, episodes))? {
                self.unmatch(episode, &mut back)?;
            }
            // The first of its names is its key again.
            let sql = "UPDATE items SET key = (SELECT min(name) FROM show_names WHERE show = ?1)
                WHERE id = ?1 RETURNING key";
            let key = self.value(sql, [show])?;
            back.states.push((old.clone(), key));
            self.retire(Some(&old))?;
            self.forget_details(show)?;
            self.user.take_back(&back)?;
        }
        self.run("UPDATE items SET state = 'chosen' WHERE id = ?1", [show])?;
        let key: String = self.value("SELECT key FROM items WHERE id = ?1", [show])?;
        self.remember_choice(show, &key)
    }
}

/// Items.
impl LibraryBatch<'_> {
    /// Adds a show by the key that its name gives, or finds the one that was added under it, which may have a match by now. The title
    /// and year of one that is there stay. It goes when its last episode goes.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn add_show(
        &self,
        key: &ItemKey,
        title: &str,
        year: Option<u16>,
    ) -> Result<ItemId, DbError> {
        let key = key.as_str();
        let sql = "SELECT show FROM show_names WHERE name = ?1";
        if let Some(show) = self.one(sql, [key], |row| row.get(0))? {
            return Ok(ItemId(show));
        }
        let sql =
            "INSERT INTO items (kind, key, title, sort_title, year, added) VALUES ('show', ?1, ?2, ?3, ?4, ?5)
            RETURNING id";
        let title = clean(title);
        let params = (key, &title, sort_title(&title), year, self.now);
        let show = self.value(sql, params)?;
        let sql = "INSERT INTO show_names (name, show, title, year) VALUES (?1, ?2, ?3, ?4)";
        self.run(sql, (key, show, &title, year))?;
        match self.user.choice(key, ":")? {
            Some(chosen) => self.match_item(show, &chosen, true),
            None => Ok(show),
        }
        .map(ItemId)
    }

    /// Adds a film, an episode or another video that has no match. It gets its key with the fingerprint of its first file.
    ///
    /// # Errors
    /// See [`LibraryBatch`]. A show that does not exist is [`DbError::Sqlite`] with the code 787.
    pub fn add_item(
        &self,
        kind: ItemKind,
        title: &str,
        year: Option<u16>,
    ) -> Result<ItemId, DbError> {
        let (kind, show, season, episode) = match kind {
            ItemKind::Film => ("film", None, None, None),
            ItemKind::Episode {
                show,
                season,
                episode,
            } => ("episode", Some(show.0), season, Some(episode)),
            ItemKind::Other => ("other", None, None, None),
        };
        let sql = "INSERT INTO items (kind, show, season, episode, title, sort_title, year, added)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) RETURNING id";
        let title = clean(title);
        let sorted = sort_title(&title);
        let params = (kind, show, season, episode, title, sorted, year, self.now);
        self.value(sql, params).map(ItemId)
    }

    /// What the names say about an item: of a show the title and year of the first of its names, of another item those of
    /// its first file, and without either what it has now. These are shown without those of a provider. `None` for an
    /// item that does not exist.
    fn name_of(&self, item: i64) -> Result<Option<(String, Option<u16>)>, DbError> {
        let sql = "SELECT title, year FROM (
                SELECT 0 AS a, 0 AS b, name AS c, title, year FROM show_names WHERE show = ?1
                UNION ALL SELECT version, part, '', name_title, name_year FROM item_files JOIN files ON files.id = file
                    WHERE item = ?1 AND name_title IS NOT NULL
                UNION ALL SELECT 9223372036854775807, 0, '', title, year FROM items WHERE id = ?1)
            ORDER BY a, b, c LIMIT 1";
        self.one(sql, [item], |row| <(String, Option<u16>)>::try_from(row))
    }

    /// Makes a file a part of an item: 1 for a film in one file. A file with two episodes is part 1 of both. If the file that was this
    /// part is gone, the new one takes its place in its version. Otherwise it belongs to the first version.
    ///
    /// # Errors
    /// See [`LibraryBatch`]. A part that is taken is [`DbError::Sqlite`] with the code 2067, and a file that is in the item
    /// already 1555.
    pub fn add_part(&self, item: ItemId, file: FileId, part: u8) -> Result<(), DbError> {
        // Before the part that is gone goes, whose name can be the only one.
        let name = self.name_of(item.0)?;
        let sql = "DELETE FROM item_files WHERE item = ?1 AND part = ?2 AND version = (
                SELECT min(version) FROM item_files JOIN files ON files.id = file
                WHERE item = ?1 AND part = ?2 AND gone IS NOT NULL)
            RETURNING version, file";
        let gone = self.one(sql, (item.0, part), |row| <(i64, i64)>::try_from(row))?;
        let (version, gone) = gone.unzip();
        let sql = "INSERT INTO item_files (item, file, version, part) VALUES (?1, ?2, ?3, ?4)";
        self.run(sql, (item.0, file.0, version.unwrap_or(1), part))?;
        // There is an item, or the file could not have been added to it.
        let (title, year) = name.unzip();
        let sql = "UPDATE files SET name_title = ?2, name_year = ?3 WHERE id = ?1";
        self.run(sql, (file.0, title, year.flatten()))?;
        // Without an item it would be known but shown nowhere if it came back.
        let sql = "DELETE FROM files WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM item_files WHERE file = ?1)";
        self.run(sql, [gone])?;
        self.added.borrow_mut().push(item.0);
        self.set_content_key(item.0)
    }

    /// Finds an existing film item that has `file` and can accept `part`, either because that part number is gone or
    /// because version 1 has no such part yet.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn film_for_part(&self, file: FileId, part: u8) -> Result<Option<ItemId>, DbError> {
        let sql = "SELECT f.item FROM item_files f JOIN items i ON i.id = f.item
            WHERE f.file = ?1 AND i.kind = 'film'
              AND (
                  EXISTS (
                      SELECT 1 FROM item_files o JOIN files fl ON fl.id = o.file
                      WHERE o.item = f.item AND o.part = ?2 AND fl.gone IS NOT NULL
                  )
                  OR NOT EXISTS (
                      SELECT 1 FROM item_files o
                      WHERE o.item = f.item AND o.version = 1 AND o.part = ?2
                  )
              )
            ORDER BY f.item LIMIT 1";
        self.one(sql, (file.0, part), |row| row.get(0).map(ItemId))
    }

    /// Notes which film, show or episode an item is, by the key of its match, and whether the user chose that. What the user did
    /// with it goes along. If another item has the key already, the files become more versions of that one, and the
    /// episodes of a show move to it.
    ///
    /// The episodes of a show keep their keys; match each of them too. Copies of the files that have no match come along. What the user
    /// chose is kept in `user.db` for the content or the name of a show, so a new library finds it again, and it is not
    /// replaced by a match that the user did not choose. Returns the item that has the files now, or `None` when `item`
    /// does not exist any more.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn set_match(
        &self,
        item: ItemId,
        key: &ItemKey,
        by_user: bool,
    ) -> Result<Option<ItemId>, DbError> {
        let sql = "SELECT state = 'chosen' FROM items WHERE id = ?1";
        let Some(chosen) = self.one(sql, [item.0], |row| row.get::<_, bool>(0))? else {
            return Ok(None);
        };
        if by_user {
            self.remember_choice(item.0, key.as_str())?;
        } else if chosen {
            return Ok(Some(item));
        } else if let Some(item) = self.use_choice(item.0)? {
            return Ok(Some(ItemId(item)));
        }
        self.match_item(item.0, key.as_str(), by_user)
            .map(|item| Some(ItemId(item)))
    }

    /// The user wants what the name of the file says, and no match (ADR-0070). A match that the item has is taken back:
    /// each version becomes an item of its own, and what was watched under the match stays with them. A show takes back
    /// the episodes of its match. Returns the items that have the files of `item` now, `item` first, or nothing when it
    /// does not exist.
    ///
    /// The history goes to the key of the content, where watched wins over not watched (ADR-0062). So a film that was
    /// marked as not watched under the match is watched again if its content had that mark from before. The two episodes
    /// of one file have one key then, and with it one mark and one position.
    ///
    /// The item must not be playing, as for [`LibraryBatch::set_match`].
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn keep_name(&self, item: ItemId) -> Result<Vec<ItemId>, DbError> {
        let sql = "SELECT kind = 'show' FROM items WHERE id = ?1";
        let Some(show) = self.one(sql, [item.0], |row| row.get::<_, bool>(0))? else {
            return Ok(Vec::new());
        };
        if show {
            return self.keep_show(item.0).map(|()| vec![item]);
        }
        let mut back = TakenBack::default();
        let items = self.unmatch(item.0, &mut back)?;
        // Before the items are kept, which stores choices again.
        self.user.take_back(&back)?;
        for &item in &items {
            self.keep(item)?;
        }
        let mut kept = Vec::new();
        for item in items {
            // A copy of an earlier one has joined that.
            let sql = "SELECT id FROM items WHERE id = ?1";
            let there = self.one(sql, [item], |row| row.get(0))?;
            kept.extend(there.map(ItemId));
        }
        Ok(kept)
    }

    /// Stores in `user.db` that the user chose this match for the files of an item, or for the names of a show.
    fn remember_choice(&self, item: i64, key: &str) -> Result<(), DbError> {
        for name in self.column::<String>("SELECT name FROM show_names WHERE show = ?1", [item])? {
            self.user.choose(&name, ":", key)?;
        }
        let sql = concat!(
            "SELECT size, hash, ",
            episode!(),
            " FROM item_files JOIN files ON files.id = file JOIN items ON items.id = item
            WHERE item = ?1 AND hash IS NOT NULL"
        );
        let files = all(&self.library, sql, [item], |row| {
            <(i64, [u8; 32], String)>::try_from(row)
        })?;
        for (size, hash, episode) in files {
            let content = ItemKey::file(size.cast_unsigned(), &hash);
            self.user.choose(content.as_str(), &episode, key)?;
        }
        Ok(())
    }

    /// Gives an item its match, and returns the item that has it.
    fn match_item(&self, item: i64, key: &str, chosen: bool) -> Result<i64, DbError> {
        let old: Option<String> = self.value("SELECT key FROM items WHERE id = ?1", [item])?;
        let old = old.filter(|old| old.as_str() != key);
        if let Some(old) = &old {
            self.user.copy_state(old, key)?;
        }
        if chosen {
            self.run("UPDATE item_files SET chosen = 1 WHERE item = ?1", [item])?;
        }
        let sql = "SELECT id FROM items WHERE key = ?1 AND id <> ?2 LIMIT 1";
        let matched = if let Some(other) = self.one(sql, (key, item), |row| row.get(0))? {
            self.merge(item, other)?;
            other
        } else {
            self.run("UPDATE items SET key = ?2 WHERE id = ?1", (item, key))?;
            self.retire(old.as_deref())?;
            if old.is_some_and(|old| old.starts_with("tmdb:")) {
                // What was saved was about the other match.
                self.forget_details(item)?;
            }
            item
        };
        let sql =
            "UPDATE items SET state = iif(?2 OR state = 'chosen', 'chosen', 'found') WHERE id = ?1";
        self.run(sql, (matched, chosen))?;
        self.join_copies(matched).map(|()| matched)
    }

    /// Lets the copies of the files of an item join it, if it has a match and they have none.
    fn join_copies(&self, item: i64) -> Result<(), DbError> {
        let sql = "SELECT other.id FROM item_files JOIN files ON files.id = file JOIN files other USING (hash, size)
            WHERE item = ?1";
        for copy in self.column(sql, [item])? {
            self.join_copy(copy)?;
        }
        Ok(())
    }

    /// Notes that Koma is not sure what an item is. One that has a match keeps it.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn needs_review(&self, item: ItemId) -> Result<(), DbError> {
        let sql = "UPDATE items SET state = 'review' WHERE id = ?1 AND state = 'none'";
        self.run(sql, [item.0]).map(drop)
    }

    /// Moves files and episodes of `item` to `other`, and `item` goes.
    fn merge(&self, item: i64, other: i64) -> Result<(), DbError> {
        let sql = "SELECT ifnull(max(version), 0) FROM item_files WHERE item = ?1";
        let versions: i64 = self.value(sql, [other])?;
        // A file that is in both stays where it is in the other one.
        let sql =
            "UPDATE OR IGNORE item_files SET item = ?2, version = version + ?3 WHERE item = ?1";
        self.run(sql, [item, other, versions])?;
        self.run("DELETE FROM item_files WHERE item = ?1", [item])?;
        self.run("UPDATE items SET show = ?2 WHERE show = ?1", [item, other])?;
        let sql = "UPDATE show_names SET show = ?2 WHERE show = ?1";
        self.run(sql, [item, other])?;
        self.drop_empty(&[item])
    }

    /// Deletes those of these items that have neither files nor episodes, and then their shows if they have none either. Their keys
    /// are kept in `old_keys` (ADR-0073) so a later content change cannot mix an old state with a known one.
    fn drop_empty(&self, items: &[i64]) -> Result<(), DbError> {
        let sql = "DELETE FROM items WHERE id = ?1
            AND NOT EXISTS (SELECT 1 FROM item_files WHERE item = ?1)
            AND NOT EXISTS (SELECT 1 FROM items e WHERE e.show = ?1)
            RETURNING key, show";
        for item in items {
            let dropped = self.one(sql, [item], |row| {
                <(Option<String>, Option<i64>)>::try_from(row)
            })?;
            if let Some((key, show)) = dropped {
                self.retire(key.as_deref())?;
                self.drop_empty(show.as_slice())?;
            }
        }
        Ok(())
    }

    /// Notes since when an item does not have this key any more, keeping the latest time. Rows in `old_keys` are never
    /// deleted (ADR-0073).
    fn retire(&self, key: Option<&str>) -> Result<(), DbError> {
        let sql = "INSERT INTO old_keys SELECT ?1, ?2 WHERE ?1 IS NOT NULL
            ON CONFLICT DO UPDATE SET since = max(since, excluded.since)";
        self.run(sql, (key, self.missing_since)).map(drop)
    }
}

/// What is missing.
impl LibraryBatch<'_> {
    /// Deletes up to `limit` files and beside-file rows from removed sources first, then files missing for more than
    /// 30 days once every configured source has been listed since. Returns whether more work remains.
    fn clean_up_step(&self, limit: usize) -> Result<bool, DbError> {
        let sources: Vec<i64> = self.user.sources()?.iter().map(|s| s.id.0).collect();
        let sources_json = format!("{sources:?}");
        let probe = i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX);
        let sql = "SELECT id FROM files
            WHERE source NOT IN (SELECT value FROM json_each(?1))
            ORDER BY id LIMIT ?2";
        let mut to_drop = self.column::<i64>(sql, (sources_json.as_str(), probe))?;
        let mut beside_to_drop = Vec::new();
        let more = if to_drop.len() > limit {
            to_drop.truncate(limit);
            true
        } else {
            let left = limit - to_drop.len();
            let probe_beside = i64::try_from(left.saturating_add(1)).unwrap_or(i64::MAX);
            let sql = "SELECT source, path FROM beside_files
                WHERE source NOT IN (SELECT value FROM json_each(?1))
                ORDER BY source, path LIMIT ?2";
            beside_to_drop = self.rows(sql, (sources_json.as_str(), probe_beside), |row| {
                <(i64, String)>::try_from(row)
            })?;
            if beside_to_drop.len() > left {
                beside_to_drop.truncate(left);
                true
            } else {
                let left = left - beside_to_drop.len();
                // Without a source, or with one that was never listed completely, nothing is old enough.
                let sql = "SELECT ifnull(min(ifnull(started, 0)), 0)
                    FROM json_each(?1) LEFT JOIN listings ON source = value";
                let listed: i64 = self.value(sql, [sources_json])?;
                let before = listed.min(self.now - KEPT);
                let probe_left = i64::try_from(left.saturating_add(1)).unwrap_or(i64::MAX);
                let sql = "SELECT id FROM files WHERE gone < ?1 ORDER BY gone, id LIMIT ?2";
                let missing = self.column::<i64>(sql, (before, probe_left))?;
                let more = missing.len() > left;
                to_drop.extend(missing.into_iter().take(left));
                more
            }
        };
        self.drop_files(&to_drop)?;
        for (source, path) in beside_to_drop {
            self.run(
                "DELETE FROM beside_files WHERE source = ?1 AND path = ?2",
                (source, path),
            )?;
        }
        Ok(more)
    }

    /// Deletes files and the items that are empty then, as [`LibraryBatch::drop_empty`] does.
    fn drop_files(&self, files: &[i64]) -> Result<(), DbError> {
        for file in files {
            let items = self.items_of(*file)?;
            self.run("DELETE FROM files WHERE id = ?1", [file])?;
            self.drop_empty(&items)?;
        }
        Ok(())
    }
}

/// Statements.
impl LibraryBatch<'_> {
    /// Saves metadata, artwork references, credits and genres for `item`. Returns `false` if `item` does not exist.
    ///
    /// It replaces all that was saved before. The title and year that the metadata does not have are those of the name of the
    /// file, so that a title never becomes empty and saving again has the same result; a title of only spaces counts as
    /// none. Credits keep their order. Genres and names are trimmed, and empty ones are left out.
    ///
    /// Metadata, credits and genres stay attached to `item` and are not carried across item merges triggered by
    /// `set_match` or `set_fingerprint`.
    ///
    /// # Errors
    /// See [`LibraryBatch`]. Invalid `rating_tenths` (`> 100`) or `runtime_secs` (`0`) returns
    /// [`DbError::Sqlite`] with constraint code `275`.
    pub fn save_metadata(&self, item: ItemId, metadata: &ItemMetadata) -> Result<bool, DbError> {
        let Some((name, named_year)) = self.name_of(item.0)? else {
            return Ok(false);
        };
        let title = metadata.title.as_deref().map(clean);
        let title = title
            .filter(|title| !title.trim().is_empty())
            .unwrap_or(name);
        let sql = "UPDATE items SET title = ?2, sort_title = ?3, year = ?4, overview = ?5, tagline = ?6,
            rating_tenths = ?7, certification = ?8, runtime_secs = ?9, poster_hash = ?10, backdrop_hash = ?11,
            logo_hash = ?12, blurhash = ?13, wash_rgb = ?14, imdb = ?15, tvdb = ?16, released = ?17 WHERE id = ?1";
        self.run(
            sql,
            params![
                item.0,
                title,
                sort_title(&title),
                metadata.year.or(named_year),
                metadata.overview.as_deref(),
                metadata.tagline.as_deref(),
                metadata.rating_tenths.map(i64::from),
                metadata.certification.as_deref(),
                metadata.runtime_secs.map(i64::from),
                metadata.poster_hash.as_deref(),
                metadata.backdrop_hash.as_deref(),
                metadata.logo_hash.as_deref(),
                metadata.blurhash.as_deref(),
                metadata.wash_rgb.map(pack_rgb),
                metadata.imdb.as_deref(),
                // The bits stay, as for the size of a file.
                metadata.tvdb.map(u64::cast_signed),
                metadata.released.as_deref(),
            ],
        )?;
        self.save_genres(item.0, &metadata.genres)?;
        self.save_credits(item.0, &metadata.credits).map(|()| true)
    }

    /// Saves the details of `item` and what they came from. Ask [`LibraryBatch::item_is`] first: details of what the item
    /// was matched with before must not replace those of its match now.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn save_details(
        &self,
        item: ItemId,
        metadata: &ItemMetadata,
        saved: Saved,
    ) -> Result<(), DbError> {
        let sql = "UPDATE items SET enriched = ?2 WHERE id = ?1";
        self.run(sql, (item.0, enriched(saved)))?;
        self.save_metadata(item, metadata).map(drop)
    }

    fn save_genres(&self, item: i64, genres: &[String]) -> Result<(), DbError> {
        self.run("DELETE FROM item_genres WHERE item = ?1", [item])?;
        let insert = "INSERT OR IGNORE INTO item_genres (item, genre) VALUES (?1, ?2)";
        for genre in genres {
            let trimmed = genre.trim();
            if !trimmed.is_empty() {
                self.run(insert, (item, trimmed))?;
            }
        }
        Ok(())
    }

    fn save_credits(&self, item: i64, credits: &[Credit]) -> Result<(), DbError> {
        self.run("DELETE FROM credits WHERE item = ?1", [item])?;
        let insert = "INSERT INTO credits (item, place, role, name, character, photo_hash)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
        let named = credits
            .iter()
            .filter(|credit| !credit.name.trim().is_empty());
        for (place, credit) in (1_i64..).zip(named) {
            let params = (
                item,
                place,
                role_name(credit.role),
                credit.name.trim(),
                credit.character.as_deref(),
                credit.photo_hash.as_deref(),
            );
            self.run(insert, params)?;
        }
        Ok(())
    }

    /// Changes rows and tells how many.
    pub(crate) fn run(&self, sql: &str, params: impl Params) -> Result<usize, DbError> {
        FILE.sqlite(self.library.execute(sql, params))
    }

    /// The one row that there is.
    fn row<T>(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnOnce(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<T, DbError> {
        FILE.sqlite(self.library.query_one(sql, params, read))
    }

    /// The one value that there is.
    pub(crate) fn value<T: FromSql>(&self, sql: &str, params: impl Params) -> Result<T, DbError> {
        self.row(sql, params, |row| row.get(0))
    }

    /// The row, if there is one.
    pub(crate) fn one<T>(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnOnce(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Option<T>, DbError> {
        FILE.sqlite(self.library.query_one(sql, params, read).optional())
    }

    /// Every row read by `read`.
    pub(crate) fn rows<T>(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>, DbError> {
        all(&self.library, sql, params, read)
    }

    /// The first value of every row.
    fn column<T: FromSql>(&self, sql: &str, params: impl Params) -> Result<Vec<T>, DbError> {
        all(&self.library, sql, params, |row| row.get(0))
    }
}

pub(crate) fn all<T>(
    library: &Connection,
    sql: &str,
    params: impl Params,
    read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>, DbError> {
    let rows = library.prepare(sql).and_then(|mut statement| {
        statement
            .query_map(params, read)
            .and_then(Iterator::collect)
    });
    FILE.sqlite(rows)
}

pub(crate) fn stored_path(source: i64, path: String) -> Result<VPath, DbError> {
    VPath::new(SourceId(source), path).map_err(|_| DbError::UnknownValue(FILE))
}

/// The columns `id, source, path, size, modified, gone IS NOT NULL, hash IS NOT NULL` of `files`.
pub(crate) type FileRow = (i64, i64, String, i64, i64, bool, bool);

pub(crate) fn library_file(row: FileRow) -> Result<LibraryFile, DbError> {
    let (id, source, path, size, modified, gone, fingerprinted) = row;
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
}

/// Size and time as they are stored. The bits of the size stay, so no size is refused.
pub(crate) fn stored(stat: FileStat) -> (i64, i64) {
    (stat.size.cast_signed(), nanos(stat.modified))
}

/// Nanoseconds since 1970, negative before, and the nearest that fits for a time more than 292 years away.
fn nanos(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_nanos()).unwrap_or(i64::MAX),
        Err(before) => i64::try_from(before.duration().as_nanos()).map_or(i64::MIN, |nanos| -nanos),
    }
}

pub(crate) fn from_nanos(nanos: i64) -> SystemTime {
    let part = |nanos: i64| Duration::from_nanos(nanos.unsigned_abs());
    UNIX_EPOCH + part(nanos.max(0)) - part(nanos.min(0))
}

pub(crate) fn begin_batch<'a>(
    library: &'a mut Connection,
    playing: Option<ItemId>,
    user: &'a UserDb,
    now: SystemTime,
) -> Result<LibraryBatch<'a>, DbError> {
    let transaction = library.transaction_with_behavior(TransactionBehavior::Immediate);
    let mut batch = LibraryBatch {
        library: FILE.sqlite(transaction)?,
        user,
        playing,
        now: millis(now),
        missing_since: 0,
        added: RefCell::default(),
    };
    // If the clock was set back, the time of the last listing is the better guess, or what goes missing now would
    // count as missing for long once the clock is right.
    let sql = "SELECT max(?1, ifnull((SELECT max(started) FROM listings), 0))";
    batch.missing_since = batch.value(sql, [batch.now])?;
    Ok(batch)
}

pub(crate) fn finish_batch(batch: LibraryBatch<'_>) -> Result<(), DbError> {
    for item in batch.added.take() {
        batch.use_choice(item)?;
    }
    FILE.sqlite(batch.library.commit())
}

pub(crate) fn to_store_error(error: DbError) -> StoreError {
    error.into()
}

/// So that one `?` serves the errors of the store and of the database.
impl From<DbError> for StoreError {
    fn from(error: DbError) -> StoreError {
        match error {
            DbError::Damaged(_) => StoreError::Damaged,
            other => StoreError::Failed(other.to_string()),
        }
    }
}

impl LibraryStore for Databases {
    fn source_folders(&self, source: SourceId) -> Result<Vec<SourceFolder>, StoreError> {
        self.user().source_folders(source).map_err(to_store_error)
    }

    fn files(&self, source: SourceId) -> Result<Vec<LibraryFile>, StoreError> {
        Databases::files(self, source).map_err(to_store_error)
    }

    fn beside_files(&self, source: SourceId) -> Result<Vec<BesideFile>, StoreError> {
        Databases::beside_files(self, source).map_err(to_store_error)
    }

    fn write(
        &self,
        now: SystemTime,
        change: &mut dyn FnMut(&dyn LibraryWrite) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let mut library = self.library.lock();
        let playing = library.playing;
        let batch = begin_batch(&mut library.connection, playing, &self.user, now)
            .map_err(to_store_error)?;
        change(&batch)?;
        finish_batch(batch).map_err(to_store_error)
    }
}

impl LibraryWrite for LibraryBatch<'_> {
    fn save_file(&self, path: &VPath, stat: FileStat) -> Result<FileId, StoreError> {
        LibraryBatch::save_file(self, path, stat).map_err(to_store_error)
    }

    fn file_gone(&self, file: FileId) -> Result<(), StoreError> {
        LibraryBatch::file_gone(self, file).map_err(to_store_error)
    }

    fn listed(&self, source: SourceId, started: SystemTime) -> Result<(), StoreError> {
        LibraryBatch::listed(self, source, started).map_err(to_store_error)
    }

    fn add_show(
        &self,
        key: &ItemKey,
        title: &str,
        year: Option<u16>,
    ) -> Result<ItemId, StoreError> {
        LibraryBatch::add_show(self, key, title, year).map_err(to_store_error)
    }

    fn add_item(
        &self,
        kind: ItemKind,
        title: &str,
        year: Option<u16>,
    ) -> Result<ItemId, StoreError> {
        LibraryBatch::add_item(self, kind, title, year).map_err(to_store_error)
    }

    fn add_part(&self, item: ItemId, file: FileId, part: u8) -> Result<(), StoreError> {
        LibraryBatch::add_part(self, item, file, part).map_err(to_store_error)
    }

    fn film_for_part(&self, file: FileId, part: u8) -> Result<Option<ItemId>, StoreError> {
        LibraryBatch::film_for_part(self, file, part).map_err(to_store_error)
    }

    fn enqueue_job(&self, target: koma_core::JobTarget, priority: i32) -> Result<(), StoreError> {
        LibraryBatch::enqueue_job(self, target, priority).map_err(to_store_error)
    }

    fn save_beside(&self, file: &BesideFile) -> Result<(), StoreError> {
        LibraryBatch::save_beside(self, file).map_err(to_store_error)
    }

    fn forget_beside(&self, path: &VPath) -> Result<(), StoreError> {
        LibraryBatch::forget_beside(self, path).map_err(to_store_error)
    }

    fn beside_changed(&self, files: &[FileId]) -> Result<(), StoreError> {
        LibraryBatch::beside_changed(self, files).map_err(to_store_error)
    }
}

#[cfg(test)]
mod tests;
