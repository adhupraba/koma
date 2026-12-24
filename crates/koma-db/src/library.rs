//! What `library.db` holds: files, the items they belong to, and when each source was last listed. Changes are made in
//! batches, each in one transaction. Where the key of an item changes or an item is gone, `user.db` is changed first
//! (ADR-0062).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use koma_core::{
    FileId, FileStat, ItemId, ItemKey, ItemKind, LibraryFile, SourceFolder, SourceId, VPath,
};
use rusqlite::types::FromSql;
use rusqlite::{Connection, OptionalExtension, Params, Row, Transaction, TransactionBehavior};

use crate::Databases;
use crate::error::{DbError, DbFile};
use crate::sqlite;
use crate::user::{UserDb, millis};

const FILE: DbFile = DbFile::Library;

/// How long a missing file and the state of a missing item stay (ADR-0027), in milliseconds.
const KEPT: i64 = 30 * 24 * 60 * 60 * 1000;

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
        let library = sqlite::lock(&self.library);
        let rows = all(&library, sql, [source.0], |row| {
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

    /// Changes the library at the time `now`. Everything that `change` does through the batch is saved together when it returns
    /// `Ok`, and nothing when it returns an error or panics. Keep batches short, because others wait for the library
    /// meanwhile.
    ///
    /// `change` must not use these `Databases` itself, except for [`Databases::user`]: it would wait for its own end.
    ///
    /// # Errors
    /// The error of `change`, and [`DbError::Sqlite`] or [`DbError::Damaged`] when the changes cannot be saved.
    pub fn write<T>(
        &self,
        now: SystemTime,
        change: impl FnOnce(&LibraryBatch<'_>) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        let mut library = sqlite::lock(&self.library);
        let transaction = library.transaction_with_behavior(TransactionBehavior::Immediate);
        let batch = LibraryBatch {
            library: FILE.sqlite(transaction)?,
            user: &self.user,
            now: millis(now),
        };
        let done = change(&batch)?;
        FILE.sqlite(batch.library.commit()).map(|()| done)
    }

    /// Forgets what has been missing for more than 30 days: files, items without files, and the state of items that the
    /// library does not have any more. Every source must have been listed completely since then. Nothing is
    /// forgotten while a file waits for its fingerprint, because it may be a missing one that has moved.
    ///
    /// The files of a source that was removed go at once, and the state of their items stays. Call this after a complete
    /// listing and after removing a source.
    ///
    /// # Errors
    /// See [`UserDb`]; the same for `library.db`. Calling it again finishes what was left.
    pub fn clean_up(&self, now: SystemTime) -> Result<(), DbError> {
        // The sources are read inside the batch, so that no file of a new one can be written in between.
        self.write(now, |batch| {
            let sources = batch.drop_removed_sources()?;
            batch.drop_missing(&sources)
        })
    }
}

/// Changes of `library.db` that are saved together, from [`Databases::write`].
///
/// Every call fails with [`DbError::Sqlite`] or [`DbError::Damaged`] when a file cannot be read or written. Return the error
/// from the batch then, so that nothing half done is saved.
pub struct LibraryBatch<'a> {
    library: Transaction<'a>,
    user: &'a UserDb,
    /// In milliseconds since 1970.
    now: i64,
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
        self.run(sql, (file.0, self.now)).map(drop)
    }

    /// Notes that a source was listed completely, except for folders that are left out, and when that started.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn listed(&self, source: SourceId, started: SystemTime) -> Result<(), DbError> {
        let sql = "INSERT OR REPLACE INTO listings VALUES (?1, ?2)";
        self.run(sql, (source.0, millis(started))).map(drop)
    }

    /// Stores the fingerprint of a file, by the SHA-256 of its first and last 64 KiB and the size and time it had then. Tells
    /// whether that was still the file: if it has changed or is gone, nothing is stored.
    ///
    /// A new file with the content of one that is gone is that file, moved: it takes its row and its match. The state of
    /// an item without a match goes with its key.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn set_fingerprint(
        &self,
        file: FileId,
        stat: FileStat,
        hash: &[u8; 32],
    ) -> Result<bool, DbError> {
        let sql = "UPDATE files SET hash = ?1
            WHERE id = ?2 AND size = ?3 AND modified = ?4 AND gone IS NULL";
        let (size, modified) = stored(stat);
        if self.run(sql, (hash, file.0, size, modified))? == 0 {
            return Ok(false);
        }
        // A file is new until its item has a key.
        let sql = "SELECT id FROM files WHERE hash = ?1 AND size = ?2 AND gone IS NOT NULL AND NOT EXISTS (
                SELECT 1 FROM item_files JOIN items ON items.id = item WHERE file = ?3 AND key IS NOT NULL
            ) ORDER BY gone DESC, id LIMIT 1";
        let file = match self.one(sql, (hash, size, file.0), |row| row.get(0))? {
            Some(gone) => self.move_file(gone, file.0)?,
            None => file.0,
        };
        self.set_file_key(file, ItemKey::file(stat.size, hash).as_str())?;
        Ok(true)
    }

    /// Puts the file `gone` in the place of `new`, whose row goes, and returns the row that stays.
    fn move_file(&self, gone: i64, new: i64) -> Result<i64, DbError> {
        let sql = "SELECT DISTINCT item FROM item_files WHERE file IN (?1, ?2)";
        let items = self.column::<i64>(sql, [gone, new])?;
        let sql = "SELECT EXISTS (SELECT 1 FROM item_files JOIN items ON items.id = item
            WHERE file = ?1 AND state IN ('found', 'chosen'))";
        if !self.value::<bool>(sql, [gone])? {
            // Only the name tells what the file is, and the new name is the better one.
            let sql = "UPDATE items SET added = ifnull(
                    (SELECT min(i.added) FROM items i JOIN item_files ON i.id = item WHERE file = ?1), added)
                WHERE id IN (SELECT item FROM item_files WHERE file = ?2)";
            self.run(sql, [gone, new])?;
            self.run("DELETE FROM item_files WHERE file = ?1", [gone])?;
            let sql = "UPDATE item_files SET file = ?1 WHERE file = ?2";
            self.run(sql, [gone, new])?;
        }
        let sql = "DELETE FROM files WHERE id = ?1 RETURNING source, path, modified";
        let (source, path, modified) =
            self.row(sql, [new], |row| <(i64, String, i64)>::try_from(row))?;
        let sql =
            "UPDATE files SET source = ?2, path = ?3, modified = ?4, gone = NULL WHERE id = ?1";
        self.run(sql, (gone, source, path, modified))?;
        self.drop_empty(&items, Some(self.now))?;
        Ok(gone)
    }

    /// Gives the items without a match whose first file this is the key of its content.
    fn set_file_key(&self, file: i64, key: &str) -> Result<(), DbError> {
        // Content that the library knows from another file has a state of its own.
        let sql = "SELECT EXISTS (SELECT 1 FROM items WHERE key = ?1)
            OR EXISTS (SELECT 1 FROM old_keys WHERE key = ?1)";
        let known = self.value::<bool>(sql, [key])?;
        let sql = "SELECT items.id, key FROM item_files f JOIN items ON items.id = item
            WHERE file = ?1 AND state IN ('none', 'review') AND NOT EXISTS (
                SELECT 1 FROM item_files o
                WHERE o.item = f.item AND (o.version, o.part) < (f.version, f.part))";
        let items = all(&self.library, sql, [file], |row| {
            <(i64, Option<String>)>::try_from(row)
        })?;
        for (item, old) in items {
            let old = old.filter(|old| old.as_str() != key);
            if let Some(old) = old.as_ref().filter(|_| !known) {
                self.user.copy_state(old, key)?;
            }
            self.run("UPDATE items SET key = ?2 WHERE id = ?1", (item, key))?;
            self.retire(old.as_deref(), Some(self.now))?;
        }
        Ok(())
    }
}

/// Items.
impl LibraryBatch<'_> {
    /// Adds a show that has no match, by its key, or finds it. The title and year of one that is there stay. It goes when
    /// its last episode goes.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn add_show(
        &self,
        key: &ItemKey,
        title: &str,
        year: Option<u16>,
    ) -> Result<ItemId, DbError> {
        let sql = "SELECT id FROM items WHERE key = ?1 LIMIT 1";
        if let Some(show) = self.one(sql, [key.as_str()], |row| row.get(0))? {
            return Ok(ItemId(show));
        }
        let sql =
            "INSERT INTO items (kind, key, title, year, added) VALUES ('show', ?1, ?2, ?3, ?4)
            RETURNING id";
        self.value(sql, (key.as_str(), title, year, self.now))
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
        let sql = "INSERT INTO items (kind, show, season, episode, title, year, added)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) RETURNING id";
        let params = (kind, show, season, episode, title, year, self.now);
        self.value(sql, params).map(ItemId)
    }

    /// Makes a file a part of an item without a match: 1 for a film in one file. A file with two episodes is part 1 of both.
    ///
    /// # Errors
    /// See [`LibraryBatch`]. A part that is taken is [`DbError::Sqlite`] with the code 2067, and a file that is in the item
    /// already 1555.
    pub fn add_part(&self, item: ItemId, file: FileId, part: u8) -> Result<(), DbError> {
        let sql = "INSERT INTO item_files (item, file, version, part) VALUES (?1, ?2, 1, ?3)";
        self.run(sql, (item.0, file.0, part)).map(drop)
    }

    /// Notes which film, show or episode an item is, by the key of its match, and whether the user chose that. What the user did
    /// with it goes along. If another item has the key already, the files become more versions of that one, and the
    /// episodes of a show move to it.
    ///
    /// The episodes of a show keep their keys; match each of them too. Returns the item that has the key now, or `None` when
    /// `item` does not exist any more.
    ///
    /// # Errors
    /// See [`LibraryBatch`].
    pub fn set_match(
        &self,
        item: ItemId,
        key: &ItemKey,
        by_user: bool,
    ) -> Result<Option<ItemId>, DbError> {
        let (item, key) = (item.0, key.as_str());
        let sql = "SELECT key FROM items WHERE id = ?1";
        let Some(old) = self.one(sql, [item], |row| row.get::<_, Option<String>>(0))? else {
            return Ok(None);
        };
        let old = old.filter(|old| old.as_str() != key);
        if let Some(old) = &old {
            self.user.copy_state(old, key)?;
        }
        let sql = "SELECT id FROM items WHERE key = ?1 AND id <> ?2 LIMIT 1";
        if let Some(other) = self.one(sql, (key, item), |row| row.get(0))? {
            self.merge(item, other)?;
            return Ok(Some(ItemId(other)));
        }
        let sql = "UPDATE items SET key = ?2, state = ?3 WHERE id = ?1";
        let state = if by_user { "chosen" } else { "found" };
        self.run(sql, (item, key, state))?;
        self.retire(old.as_deref(), Some(self.now))?;
        Ok(Some(ItemId(item)))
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
        self.drop_empty(&[item], Some(self.now))
    }

    /// Deletes those of these items that have neither files nor episodes, and then their shows if they have none either. Their keys
    /// count as missing since the given time; without one their state stays for good.
    fn drop_empty(&self, items: &[i64], since: Option<i64>) -> Result<(), DbError> {
        let sql = "DELETE FROM items WHERE id = ?1
            AND NOT EXISTS (SELECT 1 FROM item_files WHERE item = ?1)
            AND NOT EXISTS (SELECT 1 FROM items e WHERE e.show = ?1)
            RETURNING key, show";
        for item in items {
            let dropped = self.one(sql, [item], |row| {
                <(Option<String>, Option<i64>)>::try_from(row)
            })?;
            if let Some((key, show)) = dropped {
                self.retire(key.as_deref(), since)?;
                self.drop_empty(show.as_slice(), since)?;
            }
        }
        Ok(())
    }

    /// Notes since when an item does not have this key any more, the latest time if there are several.
    fn retire(&self, key: Option<&str>, since: Option<i64>) -> Result<(), DbError> {
        let sql = "INSERT INTO old_keys SELECT ?1, ?2 WHERE ?1 IS NOT NULL AND ?2 IS NOT NULL
            ON CONFLICT DO UPDATE SET since = max(since, excluded.since)";
        self.run(sql, (key, since)).map(drop)
    }
}

/// What is missing.
impl LibraryBatch<'_> {
    /// Deletes the files of sources that the user has removed, and returns the ids of the others.
    fn drop_removed_sources(&self) -> Result<Vec<i64>, DbError> {
        let sources: Vec<_> = self.user.sources()?.iter().map(|s| s.id.0).collect();
        let sql = "SELECT id FROM files WHERE source NOT IN (SELECT value FROM json_each(?1))";
        let files = self.column(sql, [format!("{sources:?}")])?;
        self.drop_files(&files, None).map(|()| sources)
    }

    /// Deletes what has been missing for too long, the state in `user.db` first.
    fn drop_missing(&self, sources: &[i64]) -> Result<(), DbError> {
        if self.waits_for_fingerprints(sources)? {
            return Ok(());
        }
        // Without a source, or with one that was never listed completely, nothing is old enough.
        let sql = "SELECT ifnull(min(ifnull(started, 0)), 0)
            FROM json_each(?1) LEFT JOIN listings ON source = value";
        let listed: i64 = self.value(sql, [format!("{sources:?}")])?;
        let before = listed.min(self.now - KEPT);
        let sql = "SELECT id FROM files WHERE gone < ?1";
        self.drop_files(&self.column(sql, [before])?, Some(0))?;
        // A title without a match may be a new copy of one that is missing.
        let sql = "SELECT key FROM old_keys WHERE since < ?1
            AND NOT EXISTS (SELECT 1 FROM items WHERE items.key = old_keys.key)
            AND NOT (key GLOB 'tmdb:*' AND EXISTS (
                SELECT 1 FROM items WHERE state IN ('none', 'review') AND kind <> 'other'))";
        let keys = self.column::<String>(sql, [before])?;
        self.user.forget(&keys, before)?;
        for key in keys {
            self.run("DELETE FROM old_keys WHERE key = ?1", [key])?;
        }
        Ok(())
    }

    /// Whether a file that the library takes in has no fingerprint yet. An empty one never gets one.
    fn waits_for_fingerprints(&self, sources: &[i64]) -> Result<bool, DbError> {
        let mut folders: Vec<SourceFolder> = Vec::new();
        for source in sources {
            folders.extend(self.user.source_folders(SourceId(*source))?);
        }
        let sql =
            "SELECT source, path FROM files WHERE hash IS NULL AND size <> 0 AND gone IS NULL";
        let files = all(&self.library, sql, [], |row| <(i64, String)>::try_from(row))?;
        for (source, path) in files {
            let path = stored_path(source, path)?;
            if !folders.iter().any(|folder| folder.leaves_out(&path)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Deletes files and the items that are empty then, as [`LibraryBatch::drop_empty`] does.
    fn drop_files(&self, files: &[i64], since: Option<i64>) -> Result<(), DbError> {
        for file in files {
            let items = self.column("SELECT item FROM item_files WHERE file = ?1", [file])?;
            self.run("DELETE FROM files WHERE id = ?1", [file])?;
            self.drop_empty(&items, since)?;
        }
        Ok(())
    }
}

/// Statements.
impl LibraryBatch<'_> {
    /// Changes rows and tells how many.
    fn run(&self, sql: &str, params: impl Params) -> Result<usize, DbError> {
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
    fn value<T: FromSql>(&self, sql: &str, params: impl Params) -> Result<T, DbError> {
        self.row(sql, params, |row| row.get(0))
    }

    /// The row, if there is one.
    fn one<T>(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnOnce(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Option<T>, DbError> {
        FILE.sqlite(self.library.query_one(sql, params, read).optional())
    }

    /// The first value of every row.
    fn column<T: FromSql>(&self, sql: &str, params: impl Params) -> Result<Vec<T>, DbError> {
        all(&self.library, sql, params, |row| row.get(0))
    }
}

fn all<T>(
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

fn stored_path(source: i64, path: String) -> Result<VPath, DbError> {
    VPath::new(SourceId(source), path).map_err(|_| DbError::UnknownValue(FILE))
}

/// Size and time as they are stored. The bits of the size stay, so no size is refused.
fn stored(stat: FileStat) -> (i64, i64) {
    (stat.size.cast_signed(), nanos(stat.modified))
}

/// Nanoseconds since 1970, negative before, and the nearest that fits for a time more than 292 years away.
fn nanos(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_nanos()).unwrap_or(i64::MAX),
        Err(before) => i64::try_from(before.duration().as_nanos()).map_or(i64::MIN, |nanos| -nanos),
    }
}

fn from_nanos(nanos: i64) -> SystemTime {
    let part = |nanos: i64| Duration::from_nanos(nanos.unsigned_abs());
    UNIX_EPOCH + part(nanos.max(0)) - part(nanos.min(0))
}

#[cfg(test)]
mod tests;
