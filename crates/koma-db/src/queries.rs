//! What the screens read. They have a connection of their own to both files, so they never wait for a scan that
//! writes. Each answer comes from one read snapshot (one statement, or a `Deferred` transaction for
//! [`Databases::item_details`]).
//!
//! The answers leave out what is not to be seen: files that are gone or lie in a folder that is left out, items
//! without any other file, and shows without any other episode. Files of removed sources are left out too. Only
//! the cards answer for any id they are given, because a page can be open while its files go.

use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use koma_core::{
    Card, CardKind, ItemFile, ItemId, ItemKey, ItemState, LibraryCounts, MediaTime, Progress,
    SearchHits, SourceId, TitleKind, TitleOrder, TitleQuery, VPath,
};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension, Params, Row, TransactionBehavior, params_from_iter};

use crate::Databases;
use crate::error::{DbError, DbFile};
use crate::library::{ItemDetails, ItemMetadata, stored_path, unpack_rgb};
use crate::sqlite;
use crate::title::{clean, sort_title};

/// An answer needs both files; this one names the errors, because most of what is read comes from it.
const FILE: DbFile = DbFile::Library;

/// How many words of a search text count. `SQLite` refuses expressions that are too deep.
const WORDS: usize = 16;

/// The start of every statement: the files that are not to be seen, and the items without any other file. Files of a source
/// that the user removed stay in the library until `clean_up`; `known` steps through the sources in the index. What is
/// hidden is little, so looking it up first costs less than asking for each item. The character after `/` is `0`, so the
/// range is what lies in the folder.
macro_rules! hidden {
    ($select:literal) => {
        concat!(
            "WITH known (source) AS (
                SELECT min(source) FROM files
                UNION ALL SELECT (SELECT min(files.source) FROM files WHERE files.source > known.source)
                FROM known WHERE known.source IS NOT NULL),
            hidden_files AS MATERIALIZED (
                SELECT id FROM files WHERE gone IS NOT NULL
                UNION ALL SELECT files.id FROM source_folders f CROSS JOIN files ON files.source = f.source
                    AND files.path > f.path || '/' AND files.path < f.path || '0'
                WHERE NOT included
                UNION ALL SELECT files.id FROM known CROSS JOIN files ON files.source = known.source
                WHERE known.source NOT IN (SELECT id FROM sources)),
            hidden AS MATERIALIZED (
                SELECT item AS id FROM hidden_files CROSS JOIN item_files l ON l.file = hidden_files.id
                WHERE NOT EXISTS (
                    SELECT 1 FROM item_files o WHERE o.item = l.item AND o.file NOT IN hidden_files)) ",
            $select
        )
    };
}

/// Whether the item `i` is to be seen: it is not hidden, and a show has an episode that is not.
macro_rules! seen {
    () => {
        "i.id NOT IN hidden AND (i.kind <> 'show' OR EXISTS (
            SELECT 1 FROM items e WHERE e.show = i.id AND e.id NOT IN hidden))"
    };
}

/// How far the user is with the item `i`: 0 for unwatched, 1 for in progress, 2 for watched. Without a state, or a show
/// without an episode to be seen, it is unwatched.
macro_rules! progress {
    () => {
        "ifnull(CASE i.kind WHEN 'show' THEN (
            SELECT CASE WHEN max(ifnull(position, 0)) > 0 OR min(ifnull(watched, 0)) < max(ifnull(watched, 0)) THEN 1
                ELSE 2 * min(ifnull(watched, 0)) END
            FROM items e LEFT JOIN user_state USING (key) WHERE e.show = i.id AND e.id NOT IN hidden)
        ELSE (
            SELECT CASE WHEN position > 0 THEN 1 ELSE 2 * watched END FROM user_state WHERE key = i.key) END, 0)"
    };
}

/// The titles to review with their first file; the specials of a show come last. One without a file to be seen is no row.
macro_rules! review {
    () => {
        "FROM items i JOIN files ON files.id = (
            SELECT file FROM items e JOIN item_files ON item = e.id
            WHERE (e.id = i.id OR e.show = i.id) AND file NOT IN hidden_files
            ORDER BY season = 0, season, episode, e.id, version, part LIMIT 1)
        WHERE i.state = 'review'"
    };
}

macro_rules! titles {
    ($order:literal) => {
        concat!(
            hidden!(
                "SELECT i.id FROM items i WHERE i.kind IN ('film', 'show')
                AND (?1 IS NULL OR i.kind = ?1) AND (?2 IS NULL OR ?2 = "
            ),
            progress!(),
            ") AND ",
            seen!(),
            " ORDER BY ",
            $order,
            " LIMIT ?3"
        )
    };
}

/// The start of a search: ?1 is the search text as a title is sorted.
macro_rules! search {
    ($from:literal) => {
        concat!(
            hidden!(
                "SELECT i.id, i.kind, substr(i.sort_title, 1, length(?1)) = ?1 AS starts FROM "
            ),
            $from,
            " LEFT JOIN items s ON s.id = i.show WHERE i.kind <> 'other' AND ",
            seen!()
        )
    };
}

/// Opens the connection for reading. Both files are there and have their current version.
pub(crate) fn open(folder: &Path) -> Result<Connection, DbError> {
    let reader = sqlite::open_read_only(&folder.join(FILE.name()), FILE)?;
    let user = folder.join(DbFile::User.name());
    let user = ValueRef::Text(user.as_os_str().as_encoded_bytes());
    let attached = reader.execute("ATTACH ?1 AS user", [user]);
    DbFile::User.sqlite(attached).map(|_| reader)
}

/// What the screens show.
///
/// Every call fails with [`DbError::Sqlite`] or [`DbError::Damaged`] when a file cannot be read. The error names
/// `library.db`, but the cause can be in `user.db` too: ask [`check_files`](crate::check_files) before replacing one.
impl Databases {
    /// Films and shows for a grid or a row. Read the cards of those near the visible part with [`Databases::cards`].
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn titles(&self, query: TitleQuery) -> Result<Vec<ItemId>, DbError> {
        let sql = match query.order {
            TitleOrder::Added => titles!("i.added DESC, i.id DESC"),
            TitleOrder::Title => titles!("i.sort_title, i.year, i.id"),
            TitleOrder::Year => titles!("i.year DESC, i.sort_title, i.id"),
        };
        let kind = query.kind.map(|kind| match kind {
            TitleKind::Film => "film",
            TitleKind::Show => "show",
        });
        let progress = query.progress.map(|progress| match progress {
            Progress::Unwatched => 0,
            Progress::InProgress => 1,
            Progress::Watched => 2,
        });
        let limit = query.limit.map_or(-1, i64::from);
        self.read(sql, (kind, progress, limit), id)
    }

    /// Films, episodes and other videos that have a position to go on from, the last played first. Files with the same
    /// content share it, and so do the episodes of one file; the first of them stands for all.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn continue_watching(&self, limit: u32) -> Result<Vec<ItemId>, DbError> {
        let sql = hidden!(
            "SELECT (SELECT min(id) FROM items WHERE items.key = u.key AND id NOT IN hidden) AS item
            FROM user_state u WHERE position > 0 AND item IS NOT NULL ORDER BY played DESC LIMIT ?1"
        );
        self.read(sql, [limit], id)
    }

    /// The episodes of a show by season and number, the specials last.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn episodes(&self, show: ItemId) -> Result<Vec<ItemId>, DbError> {
        let sql = hidden!(
            "SELECT id FROM items WHERE show = ?1 AND id NOT IN hidden ORDER BY season = 0, season, episode, id"
        );
        self.read(sql, [show.0], id)
    }

    /// What to show of these items, in this order. One that is not in the library any more is left out. One that is hidden
    /// has a card, because a page can be open while its files go: its state is as before, and a show counts only the
    /// episodes that are to be seen, so it can have none and is unwatched then.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn cards(&self, items: &[ItemId]) -> Result<Vec<Card>, DbError> {
        let sql = concat!(
            hidden!(
                "SELECT i.id, i.kind, i.key, i.title, s.title, i.year, i.show, i.season, i.episode,
                    ifnull(position, 0), ifnull(watched, 0), ifnull(favourite, 0),
                    (SELECT count(DISTINCT nullif(season, 0)) FROM items e WHERE e.show = i.id AND e.id NOT IN hidden),
                    (SELECT count(*) FROM items e WHERE e.show = i.id AND e.id NOT IN hidden),
                    (SELECT count(*) FROM items e JOIN user_state USING (key)
                        WHERE e.show = i.id AND e.id NOT IN hidden AND watched), "
            ),
            progress!(),
            " FROM json_each(?1) wanted CROSS JOIN items i ON i.id = wanted.value
            LEFT JOIN items s ON s.id = i.show LEFT JOIN user_state u ON u.key = i.key ORDER BY wanted.key"
        );
        let ids: Vec<_> = items.iter().map(|item| item.0).collect();
        self.read(sql, [format!("{ids:?}")], card)
    }

    /// The files of an item, by version and part.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn item_files(&self, item: ItemId) -> Result<Vec<ItemFile>, DbError> {
        let sql = hidden!(
            "SELECT version, part, source, path, size FROM item_files JOIN files ON files.id = file
            WHERE item = ?1 AND file NOT IN hidden_files ORDER BY version, part"
        );
        let rows = self.read(sql, [item.0], |row| {
            <(u32, u8, i64, String, i64)>::try_from(row)
        })?;
        rows.into_iter()
            .map(|(version, part, source, path, size)| {
                stored_path(source, path).map(|path| ItemFile {
                    version,
                    part,
                    path,
                    size: size.cast_unsigned(),
                })
            })
            .collect()
    }

    /// The files that lie directly in a folder, or in the root of the source, by path, each with its item, for an episode its
    /// show. An item comes once for each of its files there, so a show or a film in parts comes several times: draw one
    /// poster. A file with several items comes once for each.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn folder_items(
        &self,
        source: SourceId,
        folder: Option<&VPath>,
    ) -> Result<Vec<(VPath, ItemId)>, DbError> {
        let sql = hidden!(
            "SELECT DISTINCT path, ifnull(show, items.id)
            FROM files CROSS JOIN item_files ON file = files.id CROSS JOIN items ON items.id = item
            WHERE source = ?1 AND path > ?2 AND path < ?3 AND NOT instr(substr(path, length(?2) + 1), '/')
                AND files.id NOT IN hidden_files
            ORDER BY path"
        );
        // Everything that begins with `folder/`, as in `hidden`. Nothing begins with the last character that there is.
        let (from, to) = folder.map_or((String::new(), char::MAX.to_string()), |folder| {
            (format!("{}/", folder.path()), format!("{}0", folder.path()))
        });
        let rows = self.read(sql, (source.0, from, to), |row| {
            <(String, i64)>::try_from(row)
        })?;
        rows.into_iter()
            .map(|(path, item)| stored_path(source.0, path).map(|path| (path, ItemId(item))))
            .collect()
    }

    /// How many files the library has of each source. A source without any is left out.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn source_files(&self) -> Result<Vec<(SourceId, u32)>, DbError> {
        let sql = hidden!(
            "SELECT source, count(*) FROM files WHERE id NOT IN hidden_files GROUP BY source"
        );
        let rows = self.read(sql, [], |row| <(i64, u32)>::try_from(row));
        rows.map(|rows| {
            rows.into_iter()
                .map(|(source, files)| (SourceId(source), files))
                .collect()
        })
    }

    /// The numbers of the Library page.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn library_counts(&self) -> Result<LibraryCounts, DbError> {
        let sql = concat!(
            hidden!(
                "SELECT count(*) FILTER (WHERE kind = 'film'), count(*) FILTER (WHERE kind = 'episode'),
                    count(*) FILTER (WHERE kind = 'other'), (SELECT count(*) "
            ),
            review!(),
            "), (SELECT max(started) FROM listings) FROM items WHERE id NOT IN hidden"
        );
        let row = sqlite::lock(&self.reader).query_one(sql, [], |row| {
            <(u32, u32, u32, u32, Option<i64>)>::try_from(row)
        });
        let since = |listed: i64| Duration::from_millis(listed.unsigned_abs());
        let counts =
            |(films, episodes, other, review, listed): (_, _, _, _, Option<i64>)| LibraryCounts {
                films,
                episodes,
                other,
                review,
                listed: listed.map(|listed| UNIX_EPOCH + since(listed)),
            };
        FILE.sqlite(row).map(counts)
    }

    /// The titles of which Koma is not sure, by title, each with its first file.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn to_review(&self) -> Result<Vec<(ItemId, VPath)>, DbError> {
        let sql = concat!(
            hidden!("SELECT i.id, source, path "),
            review!(),
            " ORDER BY i.sort_title, i.year, i.id"
        );
        let rows = self.read(sql, [], |row| <(i64, i64, String)>::try_from(row))?;
        rows.into_iter()
            .map(|(item, source, path)| stored_path(source, path).map(|path| (ItemId(item), path)))
            .collect()
    }

    /// Films, shows and episodes in whose title or year every word of `text` begins a word, whatever its case and accents. If
    /// `text` has Chinese or Japanese letters, every word can be anywhere in the title, because these scripts put no spaces
    /// between words. Only the first 16 words count. Without a letter or digit nothing is found.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn search(&self, text: &str) -> Result<SearchHits, DbError> {
        let text = clean(text);
        let sorted = sort_title(text.trim());
        let unspaced = text.contains(is_unspaced);
        // Inside a title the words are looked up in the sort title, so they lose the same signs and article in front.
        let words: Vec<_> = if unspaced { &sorted } else { &text }
            .split_whitespace()
            .filter(|word| word.contains(char::is_alphanumeric))
            .take(WORDS)
            .collect();
        if words.is_empty() {
            return Ok(SearchHits::default());
        }
        let mut params = vec![sorted.clone()];
        let mut sql = String::new();
        if unspaced {
            sql.push_str(search!("items i"));
            for word in words {
                sql.push_str(" AND instr(i.sort_title || ' ' || ifnull(i.year, ''), ?)");
                params.push(word.to_owned());
            }
        } else {
            sql.push_str(search!("search JOIN items i ON i.id = search.rowid"));
            sql.push_str(" AND search MATCH ?");
            // In quotes, so that nothing in it is an operator.
            let quoted = |word: &str| format!("\"{}\"* ", word.replace('"', "\"\""));
            params.push(words.into_iter().map(quoted).collect());
        }
        sql.push_str(
            " ORDER BY starts DESC, ifnull(s.sort_title, i.sort_title), i.season, i.episode, i.year, i.id",
        );
        let rows = self.read(&sql, params_from_iter(params), |row| {
            <(i64, String, bool)>::try_from(row)
        })?;
        let mut hits = SearchHits::default();
        for (item, kind, _) in rows {
            match kind.as_str() {
                "film" => &mut hits.films,
                "show" => &mut hits.shows,
                _ => &mut hits.episodes,
            }
            .push(ItemId(item));
        }
        Ok(hits)
    }

    /// Reads metadata, artwork references, and sorted genres for `item` from a single read snapshot.
    /// Returns `None` if no item with `item` exists.
    ///
    /// # Errors
    /// When the database cannot be read or holds an invalid stored value.
    pub fn item_details(&self, item: ItemId) -> Result<Option<ItemDetails>, DbError> {
        let mut reader = sqlite::lock(&self.reader);
        let result = reader
            .transaction_with_behavior(TransactionBehavior::Deferred)
            .and_then(|tx| {
                let row = tx
                    .query_row(
                        "SELECT overview, tagline, rating_tenths, certification, runtime_secs,
                        poster_hash, backdrop_hash, logo_hash, blurhash, wash_rgb, credits_json
                        FROM items WHERE id = ?1",
                        [item.0],
                        |row| DetailsColumns::try_from(row),
                    )
                    .optional()?;
                let Some(cols) = row else {
                    return Ok(None);
                };
                let genres = tx
                    .prepare("SELECT genre FROM item_genres WHERE item = ?1 ORDER BY genre")
                    .and_then(|mut stmt| {
                        stmt.query_map([item.0], |r| r.get::<_, String>(0))
                            .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
                    })?;
                Ok(Some((cols, genres)))
            });
        let Some((cols, genres)) = FILE.sqlite(result)? else {
            return Ok(None);
        };
        let (
            overview,
            tagline,
            rating_tenths,
            certification,
            runtime_secs,
            poster_hash,
            backdrop_hash,
            logo_hash,
            blurhash,
            wash_rgb,
            credits_json,
        ) = cols;
        let wash_rgb = wash_rgb
            .map(|raw| unpack_rgb(raw).ok_or(DbError::UnknownValue(FILE)))
            .transpose()?;
        Ok(Some(ItemDetails {
            id: item,
            metadata: ItemMetadata {
                overview,
                tagline,
                rating_tenths,
                certification,
                runtime_secs,
                poster_hash,
                backdrop_hash,
                logo_hash,
                blurhash,
                wash_rgb,
                credits_json,
                genres,
            },
        }))
    }

    /// All rows of an answer.
    fn read<T>(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>, DbError> {
        crate::library::all(&sqlite::lock(&self.reader), sql, params, read)
    }
}

fn id(row: &Row<'_>) -> rusqlite::Result<ItemId> {
    row.get(0).map(ItemId)
}

type DetailsColumns = (
    Option<String>,
    Option<String>,
    Option<u8>,
    Option<String>,
    Option<u32>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<String>,
);

/// The columns of `cards`.
type Columns = (
    i64,
    String,
    Option<String>,
    String,
    Option<String>,
    Option<u16>,
    Option<i64>,
    Option<u16>,
    Option<u16>,
    i64,
    bool,
    bool,
    u32,
    u32,
    u32,
    u8,
);

fn card(row: &Row<'_>) -> rusqlite::Result<Card> {
    Columns::try_from(row).map(|columns| {
        let (id, kind, key, title, show_title, year, show, season, episode, ..) = columns;
        let (.., position, watched, favourite, seasons, episodes, seen, progress) = columns;
        Card {
            id: ItemId(id),
            kind: match (kind.as_str(), show, episode) {
                ("film", ..) => CardKind::Film,
                ("show", ..) => CardKind::Show {
                    seasons,
                    episodes,
                    watched: seen,
                },
                (_, Some(show), Some(episode)) => CardKind::Episode {
                    show: ItemId(show),
                    season,
                    episode,
                },
                _ => CardKind::Other,
            },
            key: key.map(ItemKey::stored),
            title,
            show_title,
            year,
            state: ItemState {
                position: MediaTime::from_nanos(position),
                watched,
                favourite,
            },
            progress: match progress {
                0 => Progress::Unwatched,
                1 => Progress::InProgress,
                _ => Progress::Watched,
            },
        }
    })
}

/// Whether this is a letter of Chinese or Japanese.
fn is_unspaced(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}')
}

#[cfg(test)]
mod tests;
