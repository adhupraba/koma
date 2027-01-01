//! What the screens read. They have a connection of their own to both files, so they never wait for a scan that
//! writes. Each answer comes from one read snapshot (one `Deferred` transaction on the reader connection).
//!
//! The answers leave out what is not to be seen: files that are gone or lie in a folder that is left out, items
//! without any other file, and shows without any other episode. Files of removed sources are left out too. Those
//! hidden sets are cached in memory-backed `TEMP` tables indexed by rowid and refreshed only when `library.db` commits
//! a write or the set of sources or excluded folders in `user.db` changes. Only the cards answer for any id they are
//! given, because a page can be open while its files go.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use koma_core::{
    Card, CardKind, Credit, CreditRole, FileId, Genre, ItemDetails, ItemFile, ItemId, ItemKey,
    ItemMetadata, ItemState, LibraryCounts, LibraryFile, MediaTime, Progress, SearchHits,
    SourceFolder, SourceId, TitleKind, TitleOrder, TitleQuery, VPath,
};
use rusqlite::types::ValueRef;
use rusqlite::{
    Connection, OptionalExtension, Params, Row, Transaction, TransactionBehavior, params_from_iter,
};

use crate::Databases;
use crate::error::{DbError, DbFile};
use crate::library::{FileRow, library_file, stored_path, unpack_rgb};
use crate::sqlite;
use crate::title::{clean, sort_title};
use crate::user::{Marked, MarkedItem};

/// An answer needs both files; this one names the errors, because most of what is read comes from it.
const FILE: DbFile = DbFile::Library;

/// The name of the first folder in the folder ?2 of the source ?1 whose files come after `$after` in the order of the paths.
/// The paths in the folder are those between ?2 and ?3.
macro_rules! next_subfolder {
    ($after:literal) => {
        concat!(
            "SELECT substr(path, length(?2) + 1, instr(substr(path, length(?2) + 1), '/') - 1) FROM files
            WHERE source = ?1 AND path > ",
            $after,
            " AND path < ?3 AND instr(substr(path, length(?2) + 1), '/') > 0 AND id NOT IN temp.hidden_files
            ORDER BY path LIMIT 1"
        )
    };
}

/// Each step seeks to the first file after the folder that the step before found, so the files of a folder are not read
/// one by one. `0` is the character after `/`.
const SUBFOLDERS: &str = concat!(
    "WITH RECURSIVE found (name) AS (
        SELECT (",
    next_subfolder!("?2"),
    ")
        UNION ALL
        SELECT (",
    next_subfolder!("?2 || found.name || '0'"),
    ") FROM found WHERE name IS NOT NULL
    )
    SELECT name FROM found WHERE name IS NOT NULL ORDER BY name"
);

/// How many words of a search text count. `SQLite` refuses expressions that are too deep.
const WORDS: usize = 16;

/// Creates the per-reader memory `TEMP` tables storing hidden file and item ids indexed by rowid.
const INIT_HIDDEN_TEMP: &str = "
    PRAGMA temp_store = MEMORY;
    CREATE TEMP TABLE hidden_files (id INTEGER PRIMARY KEY);
    CREATE TEMP TABLE hidden (id INTEGER PRIMARY KEY);
";

/// Fills `temp.hidden_files` with files that are gone, lie in an excluded folder, or belong to a removed source.
/// `known` steps through the sources in the index. The character after `/` is `0`, so the range is what lies in the
/// folder.
const REFRESH_HIDDEN_FILES: &str = "
    WITH known (source) AS (
        SELECT min(source) FROM files
        UNION ALL SELECT (SELECT min(files.source) FROM files WHERE files.source > known.source)
        FROM known WHERE known.source IS NOT NULL)
    INSERT OR IGNORE INTO temp.hidden_files (id)
    SELECT id FROM files WHERE gone IS NOT NULL
    UNION ALL SELECT files.id FROM user.source_folders f CROSS JOIN files ON files.source = f.source
        AND files.path > f.path || '/' AND files.path < f.path || '0'
    WHERE NOT f.included
    UNION ALL SELECT files.id FROM known CROSS JOIN files ON files.source = known.source
    WHERE known.source NOT IN (SELECT id FROM user.sources)
";

/// Fills `temp.hidden` with items that have no visible file left.
const REFRESH_HIDDEN_ITEMS: &str = "
    INSERT OR IGNORE INTO temp.hidden (id)
    SELECT item FROM temp.hidden_files CROSS JOIN item_files l ON l.file = temp.hidden_files.id
    WHERE NOT EXISTS (
        SELECT 1 FROM item_files o WHERE o.item = l.item AND o.file NOT IN temp.hidden_files)
";

/// The reader connection and its cached visibility snapshot.
pub(crate) struct Reader {
    pub(crate) connection: Connection,
    cache: Option<HiddenCache>,
    #[cfg(test)]
    pub(crate) rebuilds: u32,
}

struct HiddenCache {
    library_version: i64,
    user_version: i64,
    sources: Vec<i64>,
    excluded: Vec<(i64, String)>,
}

/// Whether the item `i` is to be seen: it is not hidden, and a show has an episode that is not.
macro_rules! seen {
    () => {
        "i.id NOT IN temp.hidden AND (i.kind <> 'show' OR EXISTS (
            SELECT 1 FROM items e WHERE e.show = i.id AND e.id NOT IN temp.hidden))"
    };
}

/// How far the user is with the item `i`: 0 for unwatched, 1 for in progress, 2 for watched. Without a state, or a show
/// without an episode to be seen, it is unwatched.
macro_rules! progress {
    () => {
        "ifnull(CASE i.kind WHEN 'show' THEN (
            SELECT CASE WHEN max(ifnull(position, 0)) > 0 OR min(ifnull(watched, 0)) < max(ifnull(watched, 0)) THEN 1
                ELSE 2 * min(ifnull(watched, 0)) END
            FROM items e LEFT JOIN user_state USING (key) WHERE e.show = i.id AND e.id NOT IN temp.hidden)
        ELSE (
            SELECT CASE WHEN position > 0 THEN 1 ELSE 2 * watched END FROM user_state WHERE key = i.key) END, 0)"
    };
}

/// The episode of the show `$show` that was played last, as `e` with its state `u`; `$only` narrows which count. One with a
/// position whose files are gone does not count. Of those played at the same time, the first by season and number stands,
/// the specials last.
macro_rules! last_played {
    ($show:expr, $only:expr) => {
        concat!(
            "FROM items e JOIN user_state u ON u.key = e.key
            WHERE e.show = ",
            $show,
            " AND u.played IS NOT NULL AND NOT (u.position > 0 AND e.id IN temp.hidden)",
            $only,
            " ORDER BY u.played DESC, e.season IS 0, e.season, e.episode, e.id LIMIT 1"
        )
    };
}

/// The episode that was played last, as `e` with its state `u`. It is picked first: what a statement makes of the columns it
/// works out for every row that it sorts, so a search for the next episode would run for each episode that was played.
macro_rules! from_last_played {
    ($show:expr, $only:expr) => {
        concat!(
            "FROM items e JOIN user_state u ON u.key = e.key WHERE e.id = (SELECT e.id ",
            last_played!($show, $only),
            ")"
        )
    };
}

/// The first episode after the episode `e` in the order of its show, of the same kind (regular or special), that is to be
/// seen and whose first version has no file of the first version of `e`. `$condition` narrows which count, as
/// `unwatched!` does.
macro_rules! next_after {
    ($condition:expr) => {
        concat!(
            "(SELECT n.id FROM items n
            WHERE n.show = e.show AND n.id NOT IN temp.hidden AND (n.season IS 0) = (e.season IS 0)
                AND (ifnull(n.season, -1), n.episode) > (ifnull(e.season, -1), e.episode)
                AND NOT EXISTS (SELECT 1 FROM item_files a JOIN item_files b ON b.file = a.file
                    WHERE a.item = e.id AND b.item = n.id
                        AND a.version = (SELECT min(version) FROM item_files WHERE item = e.id)
                        AND b.version = (SELECT min(version) FROM item_files WHERE item = n.id))",
            $condition,
            " ORDER BY n.season, n.episode, n.id LIMIT 1)"
        )
    };
}

/// The episode `n` is not watched.
macro_rules! unwatched {
    () => {
        " AND NOT EXISTS (SELECT 1 FROM user_state WHERE key = n.key AND watched)"
    };
}

/// What the episode `e` that was played last leads to: itself with a position, else the next unwatched one once it is
/// watched. `$otherwise` stands in where that gives nothing.
macro_rules! leads_to {
    ($otherwise:expr) => {
        concat!(
            "CASE WHEN u.position > 0 THEN e.id WHEN u.watched THEN ifnull(",
            next_after!(unwatched!()),
            ", ",
            $otherwise,
            ") END"
        )
    };
}

/// Where the show `$show` goes on from the episode `e` that was played last: from that one and, when it is a special after
/// which there is none, from the regular one played last. `$show` is an expression without `e`, because each level has an
/// `e` of its own.
macro_rules! goes_on_from {
    ($show:expr) => {
        leads_to!(concat!(
            "CASE WHEN e.season IS 0 THEN (SELECT ",
            leads_to!("NULL"),
            " ",
            from_last_played!($show, " AND e.season IS NOT 0"),
            ") END"
        ))
    };
}

/// What Continue watching holds, unsorted: `(item, played)`. The films and other videos with a position, and for each
/// show that was played the episode where it goes on, if it does, played when its last episode was. The `kind IN` lets
/// `SQLite` use an index of films and shows.
macro_rules! watching {
    () => {
        concat!(
            "SELECT (SELECT min(id) FROM items WHERE items.key = u.key AND id NOT IN temp.hidden
                    AND kind <> 'episode') AS item, u.played AS played
                FROM user_state u WHERE u.position > 0
            UNION ALL
            SELECT ",
            goes_on_from!("i.id"),
            ", u.played FROM items i CROSS JOIN items e ON e.id = (SELECT e.id ",
            last_played!("i.id", ""),
            ") CROSS JOIN user_state u ON u.key = e.key WHERE i.kind IN ('film', 'show') AND i.kind = 'show'"
        )
    };
}

const CONTINUE_WATCHING: &str = concat!(
    "WITH watching (item, played) AS MATERIALIZED (",
    watching!(),
    ") SELECT item FROM watching WHERE item IS NOT NULL ORDER BY played DESC, item LIMIT ?1"
);

const NEXT_EPISODE: &str = concat!("SELECT ", next_after!(""), " FROM items e WHERE e.id = ?1");

/// Where Play goes on in the show ?1: where the user is, else its first unwatched regular episode, else its first regular
/// one, else the same among the specials.
const EPISODE_TO_PLAY: &str = concat!(
    "SELECT ifnull((SELECT ",
    goes_on_from!("?1"),
    " ",
    from_last_played!("?1", ""),
    "), (SELECT id FROM items e WHERE e.show = ?1 AND e.id NOT IN temp.hidden
        ORDER BY e.season IS 0, EXISTS (SELECT 1 FROM user_state WHERE key = e.key AND watched), e.season, e.episode,
            e.id
        LIMIT 1))"
);

/// The hero: the titles of Continue watching, a show for its episode, then unwatched ones, added last first; only those with
/// a backdrop. A title can be in both parts, as a show whose only watched episode was deleted; it comes once, at its first
/// place. The second part needs no more than `?1` rows for that: what it repeats is already there.
const FEATURED: &str = concat!(
    "WITH watching (item, played) AS MATERIALIZED (",
    watching!(),
    ")
    SELECT title FROM (
        SELECT t.id AS title, row_number() OVER (ORDER BY w.played DESC, w.item) AS place
        FROM watching w JOIN items e ON e.id = w.item JOIN items t ON t.id = ifnull(e.show, e.id)
        WHERE t.kind IN ('film', 'show') AND t.backdrop_hash IS NOT NULL
        UNION ALL
        SELECT id, ?1 + row_number() OVER (ORDER BY added DESC, id DESC) FROM (
            SELECT i.id, i.added FROM items i WHERE i.kind IN ('film', 'show') AND i.backdrop_hash IS NOT NULL AND ",
    progress!(),
    " = 0 AND ",
    seen!(),
    "       ORDER BY i.added DESC, i.id DESC LIMIT ?1))
    GROUP BY title ORDER BY min(place) LIMIT ?1"
);

/// The genres of the titles of the kind ?1, each with the title added last that has a backdrop, and of several added at the
/// same time the one with the highest id. One pass, with no lookup for each genre: after a first scan all titles share one
/// added time, so a lookup by time reads nearly every title for a genre that few have. The inner level gives each genre
/// each of its times once, with the highest id of that time. The middle level takes the id as a bare column beside
/// `max(added)`, which is then the id of one row only. The pass goes through the titles (`CROSS JOIN`), not through the
/// genres.
const GENRES: &str = concat!(
    "SELECT genre, title FROM (
        SELECT genre, title, max(added) FROM (
            SELECT g.genre AS genre, CASE WHEN i.backdrop_hash IS NOT NULL THEN i.added END AS added,
                max(CASE WHEN i.backdrop_hash IS NOT NULL THEN i.id END) AS title
            FROM items i CROSS JOIN item_genres g ON g.item = i.id
            WHERE i.kind IN ('film', 'show') AND i.kind = ?1 AND ",
    seen!(),
    "
            GROUP BY 1, 2)
        GROUP BY genre)
    ORDER BY genre"
);

/// The wanted items of `cards`, `?1` being their ids as a JSON array, each with its show and its state, in the order in
/// which they are wanted.
macro_rules! wanted {
    () => {
        " FROM json_each(?1) wanted CROSS JOIN items i ON i.id = wanted.value
        LEFT JOIN items s ON s.id = i.show LEFT JOIN user_state u ON u.key = i.key ORDER BY wanted.key"
    };
}

/// The titles to review with their first file; the specials of a show come last. One without a file to be seen is no row.
macro_rules! review {
    () => {
        "FROM items i JOIN files ON files.id = (
            SELECT file FROM items e JOIN item_files ON item = e.id
            WHERE (e.id = i.id OR e.show = i.id) AND file NOT IN temp.hidden_files
            ORDER BY season = 0, season, episode, e.id, version, part LIMIT 1)
        WHERE i.state = 'review'"
    };
}

/// How many seasons the show `i` has to be seen, without the specials: 0 when there are only specials, or when the episodes
/// are counted through all seasons.
macro_rules! seasons_of {
    () => {
        "(SELECT count(DISTINCT nullif(season, 0)) FROM items e WHERE e.show = i.id AND e.id NOT IN temp.hidden)"
    };
}

/// How many episodes the show `i` has to be seen, with the specials.
macro_rules! episodes_of {
    () => {
        "(SELECT count(*) FROM items e WHERE e.show = i.id AND e.id NOT IN temp.hidden)"
    };
}

/// Longest first; a show has no length, so shows come by their seasons and then their episodes. Without either, a title
/// comes last. All ties are by title.
macro_rules! by_length {
    () => {
        concat!(
            "i.length DESC, CASE i.kind WHEN 'show' THEN ",
            seasons_of!(),
            " END DESC, CASE i.kind WHEN 'show' THEN ",
            episodes_of!(),
            " END DESC, i.sort_title, i.id"
        )
    };
}

/// ?1 is the kind, ?2 the progress, ?3 the limit, ?4 the genre and ?5 whether only favourites are wanted.
macro_rules! titles {
    ($order:expr) => {
        concat!(
            "SELECT i.id FROM items i WHERE i.kind IN ('film', 'show')
            AND (?1 IS NULL OR i.kind = ?1) AND (?2 IS NULL OR ?2 = ",
            progress!(),
            ")
            AND (?4 IS NULL OR i.id IN (SELECT item FROM item_genres WHERE genre = ?4))
            AND (NOT ?5 OR EXISTS (SELECT 1 FROM user_state WHERE key = i.key AND favourite))
            AND ",
            seen!(),
            " ORDER BY ",
            $order,
            " LIMIT ?3"
        )
    };
}

const OTHER_VIDEOS: &str =
    "SELECT i.id FROM items i WHERE i.kind = 'other' AND i.id NOT IN temp.hidden
    ORDER BY i.sort_title, i.id";

/// The start of a search: ?1 is the search text as a title is sorted.
macro_rules! search {
    ($from:literal) => {
        concat!(
            "SELECT i.id, i.kind, substr(i.sort_title, 1, length(?1)) = ?1 AS starts FROM ",
            $from,
            " LEFT JOIN items s ON s.id = i.show WHERE i.kind <> 'other' AND ",
            seen!()
        )
    };
}

/// Opens the connection for reading and creates its memory-backed visibility cache tables. Both files are there and
/// have their current version.
pub(crate) fn open(folder: &Path) -> Result<Reader, DbError> {
    let connection = sqlite::open_read_only(&folder.join(FILE.name()), FILE)?;
    let user = folder.join(DbFile::User.name());
    let user = ValueRef::Text(user.as_os_str().as_encoded_bytes());
    let attached = connection.execute("ATTACH ?1 AS user", [user]);
    DbFile::User
        .sqlite(attached)
        .and_then(|_| FILE.sqlite(connection.execute_batch(INIT_HIDDEN_TEMP)))
        .map(|()| Reader {
            connection,
            cache: None,
            #[cfg(test)]
            rebuilds: 0,
        })
}

fn read_versions(tx: &Transaction<'_>) -> Result<(i64, i64), DbError> {
    // Pin read snapshots on both attached databases before inspecting `data_version`.
    FILE.sqlite(tx.query_row(
        "SELECT (SELECT count(*) FROM main.meta WHERE name = 'user'),
                (SELECT count(*) FROM user.meta WHERE name = 'id')",
        [],
        |_| Ok(()),
    ))?;
    FILE.sqlite(
        tx.query_row("PRAGMA main.data_version", [], |row| row.get(0))
            .and_then(|library_version| {
                tx.query_row("PRAGMA user.data_version", [], |row| row.get(0))
                    .map(|user_version| (library_version, user_version))
            }),
    )
}

enum PendingCache {
    Unchanged,
    UserVersion(i64),
    Rebuilt(HiddenCache),
}

fn ensure_hidden(
    tx: &Transaction<'_>,
    cache: Option<&HiddenCache>,
) -> Result<PendingCache, DbError> {
    let (library_version, user_version) = read_versions(tx)?;
    if cache.is_some_and(|c| c.library_version == library_version && c.user_version == user_version)
    {
        return Ok(PendingCache::Unchanged);
    }
    let (sources, excluded) = read_visibility(tx)?;
    if cache.is_some_and(|c| {
        c.library_version == library_version && c.sources == sources && c.excluded == excluded
    }) {
        return Ok(PendingCache::UserVersion(user_version));
    }
    let refreshed = tx
        .execute("DELETE FROM temp.hidden", [])
        .and_then(|_| tx.execute("DELETE FROM temp.hidden_files", []))
        .and_then(|_| tx.execute(REFRESH_HIDDEN_FILES, []))
        .and_then(|_| tx.execute(REFRESH_HIDDEN_ITEMS, []));
    FILE.sqlite(refreshed)?;
    Ok(PendingCache::Rebuilt(HiddenCache {
        library_version,
        user_version,
        sources,
        excluded,
    }))
}

type Visibility = (Vec<i64>, Vec<(i64, String)>);

fn read_visibility(tx: &Transaction<'_>) -> Result<Visibility, DbError> {
    crate::library::all(tx, "SELECT id FROM user.sources ORDER BY id", [], |row| {
        row.get(0)
    })
    .and_then(|sources| {
        crate::library::all(
            tx,
            "SELECT source, path FROM user.source_folders WHERE NOT included ORDER BY source, path",
            [],
            |row| <(i64, String)>::try_from(row),
        )
        .map(|excluded| (sources, excluded))
    })
}

/// What the screens show.
///
/// Every call fails with [`DbError::Sqlite`] or [`DbError::Damaged`] when a file cannot be read. The error names
/// `library.db`, but the cause can be in `user.db` too: ask [`check_files`](crate::check_files) before replacing one.
impl Databases {
    /// Films and shows for a grid or a row. Read the cards of those near the visible part with [`Databases::cards`]. In
    /// the order [`TitleOrder::Added`] a show counts from the time of its latest episode.
    ///
    /// The other rows of Home and the search page need no call of their own:
    ///
    /// | Row | Query |
    /// |---|---|
    /// | Recently added, Unwatched, Shows | a `limit`, with `progress` or `kind` |
    /// | Top rated | `order: Rating`, up to the first card without a rating |
    /// | Documentaries | `genre` |
    /// | Try one of these (search) | `order: Rating` |
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn titles(&self, query: &TitleQuery) -> Result<Vec<ItemId>, DbError> {
        let sql = match query.order {
            TitleOrder::Added => titles!("i.added DESC, i.id DESC"),
            TitleOrder::Title => titles!("i.sort_title, i.year, i.id"),
            TitleOrder::Year => titles!("i.year DESC, i.sort_title, i.id"),
            TitleOrder::Rating => titles!("i.rating_tenths DESC, i.sort_title, i.id"),
            TitleOrder::Length => titles!(by_length!()),
        };
        let kind = query.kind.map(kind_name);
        let progress = query.progress.map(|progress| match progress {
            Progress::Unwatched => 0,
            Progress::InProgress => 1,
            Progress::Watched => 2,
        });
        let limit = query.limit.map_or(-1, i64::from);
        let genre = query.genre.as_deref();
        self.read(sql, (kind, progress, limit, genre, query.favourite), id)
    }

    /// Up to `limit` films and shows for the hero: what Continue watching holds, a show for its episode, then unwatched
    /// titles, added last first. Each has a backdrop.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn featured(&self, limit: u32) -> Result<Vec<ItemId>, DbError> {
        self.read(FEATURED, [limit], id)
    }

    /// The genres of the films or of the shows, by name, each with a title to show for it: the one added last that has a
    /// backdrop, and of several added at the same time the one added to the library last.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn genres(&self, kind: TitleKind) -> Result<Vec<Genre>, DbError> {
        let rows = self.read(GENRES, [kind_name(kind)], |row| {
            <(String, Option<i64>)>::try_from(row)
        });
        rows.map(|rows| {
            rows.into_iter()
                .map(|(name, title)| Genre {
                    name,
                    title: title.map(ItemId),
                })
                .collect()
        })
    }

    /// The videos whose name does not tell what they are, by title.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn other_videos(&self) -> Result<Vec<ItemId>, DbError> {
        self.read(OTHER_VIDEOS, [], id)
    }

    /// What to go on with, the last played first: films and other videos that have a position, and for each show one
    /// episode. The episode of the show that was played last decides: it is shown while it has a position; once it is
    /// watched, the next unwatched episode is shown; when it is neither, the show is not here. A watched special after
    /// which there is none leaves it to the regular episode played last. One that was deleted after it was watched still
    /// tells what comes next. Files with the same content share their state; the first of them stands for all.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn continue_watching(&self, limit: u32) -> Result<Vec<ItemId>, DbError> {
        self.read(CONTINUE_WATCHING, [limit], id)
    }

    /// The episode that follows `episode` in its show, watched or not, for Up next in the player. A special follows only
    /// a special, and one with the same number or the same file is not the next. `None` after the last one and for an item
    /// that is no episode.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn next_episode(&self, episode: ItemId) -> Result<Option<ItemId>, DbError> {
        self.one_episode(NEXT_EPISODE, episode)
    }

    /// Where Play goes on in `show`: the episode that Continue watching would show, else its first unwatched regular
    /// episode, else its first regular one, else the same among the specials. `None` for a show without an episode to be
    /// seen.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn episode_to_play(&self, show: ItemId) -> Result<Option<ItemId>, DbError> {
        self.one_episode(EPISODE_TO_PLAY, show)
    }

    /// The episodes of a show by season and number, the specials last.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn episodes(&self, show: ItemId) -> Result<Vec<ItemId>, DbError> {
        let sql = "SELECT id FROM items WHERE show = ?1 AND id NOT IN temp.hidden ORDER BY season = 0, season, episode, id";
        self.read(sql, [show.0], id)
    }

    /// What to show of these items, in this order. One that is not in the library any more is left out. One that is hidden
    /// has a card, because a page can be open while its files go: its state is as before, and a show counts only the
    /// episodes that are to be seen, so it can have none and is unwatched then. An episode without a backdrop or wash
    /// colour of its own has that of its show.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn cards(&self, items: &[ItemId]) -> Result<Vec<Card>, DbError> {
        // A statement converts at most 16 columns into a tuple, so the look and the genres are read on their own. The first
        // two come in the same order, one row for each wanted item that there is.
        let sql = concat!(
            "SELECT i.id, i.kind, i.key, i.title, s.title, i.year, i.show, i.season, i.episode,
                ifnull(position, 0), ifnull(watched, 0), ifnull(favourite, 0),
                ",
            seasons_of!(),
            ", ",
            episodes_of!(),
            ",
                (SELECT count(*) FROM items e JOIN user_state USING (key)
                    WHERE e.show = i.id AND e.id NOT IN temp.hidden AND watched), ",
            progress!(),
            wanted!()
        );
        let look = concat!(
            "SELECT i.poster_hash, ifnull(i.backdrop_hash, s.backdrop_hash), i.blurhash, ifnull(i.wash_rgb, s.wash_rgb),
                i.length, i.rating_tenths",
            wanted!()
        );
        let genres =
            "SELECT item, genre FROM item_genres WHERE item IN (SELECT value FROM json_each(?1))
            ORDER BY item, genre";
        let ids: Vec<_> = items.iter().map(|item| item.0).collect();
        let ids = format!("{ids:?}");
        self.with_hidden(|tx| {
            crate::library::all(tx, sql, [&ids], card).and_then(|cards| {
                crate::library::all(tx, look, [&ids], |row| Look::try_from(row)).and_then(|looks| {
                    crate::library::all(tx, genres, [&ids], |row| <(i64, String)>::try_from(row))
                        .map(|genres| complete(cards, looks, genres))
                })
            })
        })
    }

    /// The files of an item, by version and part, each with its id.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn item_files(&self, item: ItemId) -> Result<Vec<ItemFile>, DbError> {
        let sql =
            "SELECT files.id, version, part, source, path, size FROM item_files JOIN files ON files.id = file
            WHERE item = ?1 AND file NOT IN temp.hidden_files ORDER BY version, part";
        let rows = self.read(sql, [item.0], |row| {
            <(i64, u32, u8, i64, String, i64)>::try_from(row)
        })?;
        rows.into_iter()
            .map(|(id, version, part, source, path, size)| {
                stored_path(source, path).map(|path| ItemFile {
                    id: FileId(id),
                    version,
                    part,
                    path,
                    size: size.cast_unsigned(),
                })
            })
            .collect()
    }

    /// The file at this path that is not gone, also one in a folder that is left out.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn file_at(&self, path: &VPath) -> Result<Option<LibraryFile>, DbError> {
        let sql = "SELECT id, source, path, size, modified, gone IS NOT NULL, hash IS NOT NULL
            FROM files WHERE source = ?1 AND path = ?2 AND gone IS NULL";
        let rows = self.read(sql, (path.source().0, path.path()), |row| {
            FileRow::try_from(row)
        })?;
        rows.into_iter().next().map(library_file).transpose()
    }

    /// The items that hold this file, by id.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn items_of_file(&self, file: FileId) -> Result<Vec<ItemId>, DbError> {
        let sql = "SELECT DISTINCT item FROM item_files WHERE file = ?1 ORDER BY item";
        self.read(sql, [file.0], id)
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
        let sql = "SELECT DISTINCT path, ifnull(show, items.id)
            FROM files CROSS JOIN item_files ON file = files.id CROSS JOIN items ON items.id = item
            WHERE source = ?1 AND path > ?2 AND path < ?3 AND NOT instr(substr(path, length(?2) + 1), '/')
                AND files.id NOT IN temp.hidden_files
            ORDER BY path";
        // Everything that begins with `folder/`, as in `REFRESH_HIDDEN_FILES`. Nothing begins with the last character that there is.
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

    /// The folders directly in a folder, or in the root of the source, that hold a file of the library somewhere below,
    /// by name. A folder whose files are all gone or left out is not among them.
    ///
    /// # Errors
    /// When a file cannot be read or a stored path is invalid.
    pub fn subfolders(
        &self,
        source: SourceId,
        folder: Option<&VPath>,
    ) -> Result<Vec<VPath>, DbError> {
        // The range of the paths in the folder, as in `folder_items`.
        let (from, to) = folder.map_or((String::new(), char::MAX.to_string()), |folder| {
            (format!("{}/", folder.path()), format!("{}0", folder.path()))
        });
        let names = self.read(SUBFOLDERS, (source.0, &from, &to), |row| {
            row.get::<_, String>(0)
        })?;
        names
            .into_iter()
            .map(|name| stored_path(source.0, format!("{from}{name}")))
            .collect()
    }

    /// How many files the library has of each source. A source without any is left out.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn source_files(&self) -> Result<Vec<(SourceId, u32)>, DbError> {
        let sql =
            "SELECT source, count(*) FROM files WHERE id NOT IN temp.hidden_files GROUP BY source";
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
            "SELECT count(*) FILTER (WHERE kind = 'film'), count(*) FILTER (WHERE kind = 'episode'),
                count(*) FILTER (WHERE kind = 'other'), (SELECT count(*) ",
            review!(),
            "), (SELECT max(started) FROM listings) FROM items WHERE id NOT IN temp.hidden"
        );
        let row = self.with_hidden(|tx| {
            FILE.sqlite(tx.query_one(sql, [], |row| {
                <(u32, u32, u32, u32, Option<i64>)>::try_from(row)
            }))
        })?;
        let since = |listed: i64| Duration::from_millis(listed.unsigned_abs());
        Ok(LibraryCounts {
            films: row.0,
            episodes: row.1,
            other: row.2,
            review: row.3,
            listed: row.4.map(|listed| UNIX_EPOCH + since(listed)),
        })
    }

    /// The titles of which Koma is not sure, by title, each with its first file.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn to_review(&self) -> Result<Vec<(ItemId, VPath)>, DbError> {
        let sql = concat!(
            "SELECT i.id, source, path ",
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

    /// Reads metadata, artwork references, credits in their order and sorted genres for `item` from a single read
    /// snapshot. The title and year are those that are shown. Returns `None` if no item with `item` exists.
    ///
    /// # Errors
    /// When the database cannot be read or holds an invalid stored value.
    pub fn item_details(&self, item: ItemId) -> Result<Option<ItemDetails>, DbError> {
        let mut reader = sqlite::lock(&self.reader);
        let result = reader
            .connection
            .transaction_with_behavior(TransactionBehavior::Deferred)
            .and_then(|tx| {
                let row = tx
                    .query_row(
                        "SELECT overview, tagline, rating_tenths, certification, runtime_secs,
                        poster_hash, backdrop_hash, logo_hash, blurhash, wash_rgb, title, year, imdb, tvdb,
                        released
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
                let credits = tx
                    .prepare("SELECT role, name, character, photo_hash FROM credits WHERE item = ?1 ORDER BY place")
                    .and_then(|mut stmt| {
                        stmt.query_map([item.0], credit)
                            .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
                    })?;
                Ok(Some((cols, genres, credits)))
            });
        let Some((cols, genres, credits)) = FILE.sqlite(result)? else {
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
            title,
            year,
            imdb,
            tvdb,
            released,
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
                title: Some(title),
                year,
                imdb,
                tvdb: tvdb.map(i64::cast_unsigned),
                released,
                credits,
                genres,
            },
        }))
    }

    fn with_hidden<T>(
        &self,
        run: impl FnOnce(&Transaction<'_>) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        let mut reader = sqlite::lock(&self.reader);
        let Reader {
            connection,
            cache,
            #[cfg(test)]
            rebuilds,
        } = &mut *reader;
        FILE.sqlite(connection.transaction_with_behavior(TransactionBehavior::Deferred))
            .and_then(|tx| {
                let pending = ensure_hidden(&tx, cache.as_ref())?;
                let out = run(&tx)?;
                FILE.sqlite(tx.commit()).map(|()| {
                    match (pending, cache.as_mut()) {
                        (PendingCache::UserVersion(user_version), Some(c)) => {
                            c.user_version = user_version;
                        }
                        (PendingCache::Rebuilt(next), _) => {
                            *cache = Some(next);
                            #[cfg(test)]
                            (*rebuilds += 1);
                        }
                        _ => {}
                    }
                    out
                })
            })
    }

    /// The episode that a statement with the item ?1 gives.
    fn one_episode(&self, sql: &str, item: ItemId) -> Result<Option<ItemId>, DbError> {
        let rows = self.read(sql, [item.0], |row| row.get::<_, Option<i64>>(0));
        rows.map(|rows| rows.into_iter().flatten().next().map(ItemId))
    }

    /// Whether the library has a file of this source, also a missing one.
    ///
    /// # Errors
    /// When a file cannot be read.
    pub fn has_files(&self, source: SourceId) -> Result<bool, DbError> {
        let reader = sqlite::lock(&self.reader);
        FILE.sqlite(reader.connection.query_one(
            "SELECT EXISTS (SELECT 1 FROM files WHERE source = ?1)",
            [source.0],
            |row| row.get(0),
        ))
    }

    /// The folders directly below the root of each source that the library knows or for which something was chosen.
    ///
    /// # Errors
    /// When a file cannot be read or a stored path is invalid.
    pub fn library_folders(&self) -> Result<Vec<SourceFolder>, DbError> {
        let sql = "WITH top (source, path) AS (
                SELECT DISTINCT f.source, substr(f.path, 1, instr(f.path, '/') - 1)
                FROM files f
                WHERE f.gone IS NULL AND instr(f.path, '/') > 0
                  AND f.source IN (SELECT id FROM user.sources)
                UNION
                SELECT sf.source, sf.path
                FROM user.source_folders sf
                WHERE instr(sf.path, '/') = 0
            )
            SELECT t.source, t.path, ifnull(sf.included, 1), ifnull(sf.favourite, 0)
            FROM top t
            LEFT JOIN user.source_folders sf ON sf.source = t.source AND sf.path = t.path
            ORDER BY t.source, t.path";
        let reader = sqlite::lock(&self.reader);
        let rows = crate::library::all(&reader.connection, sql, [], |row| {
            <(i64, String, bool, bool)>::try_from(row)
        })?;
        rows.into_iter()
            .map(|(source, path, included, favourite)| {
                stored_path(source, path).map(|path| SourceFolder {
                    path,
                    included,
                    favourite,
                })
            })
            .collect()
    }

    /// All rows of an answer.
    fn read<T>(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>, DbError> {
        self.with_hidden(|tx| crate::library::all(tx, sql, params, read))
    }
}

/// Marks by hand and at the end of a video. None of these calls waits for a batch: they read the keys through the reader
/// and write `user.db`.
impl Databases {
    /// Marks a film, an episode or another video as watched or not, or all episodes of a show that are to be seen, with the
    /// specials. The positions of all of them go to zero, also when they are marked as not watched, and no time is stored,
    /// so a mark does not move a show in Continue watching. The show itself gets no mark.
    ///
    /// An item without a key, whose file has not been read yet, cannot be marked: it only counts in
    /// [`Marked::without_key`], and the caller has to tell the user. Marking an episode does not mark the other one of its
    /// file. A mark that is made while a batch changes the key of the same item can stay under the old key.
    ///
    /// Keep what is returned to undo it with [`Databases::undo`].
    ///
    /// # Errors
    /// See [`UserDb`](crate::UserDb).
    pub fn set_watched(&self, item: ItemId, watched: bool) -> Result<Marked, DbError> {
        let sql = "SELECT id, key FROM items i
            WHERE (i.id = ?1 AND i.kind <> 'show') OR (i.show = ?1 AND i.id NOT IN temp.hidden)";
        let rows = self.read(sql, [item.0], |row| <(i64, Option<String>)>::try_from(row))?;
        let without_key = rows.iter().filter(|(_, key)| key.is_none()).count();
        let keyed = rows
            .into_iter()
            .filter_map(|(item, key)| key.map(|key| (item, key)));
        let (ids, keys): (Vec<_>, Vec<_>) = keyed.unzip();
        let before = self.user().mark(&keys, watched, None)?;
        let items = ids.into_iter().zip(keys).zip(before);
        Ok(Marked {
            items: items
                .map(|((item, key), before)| MarkedItem { item, key, before })
                .collect(),
            watched,
            without_key,
        })
    }

    /// Puts back the position, time and mark that [`Databases::set_watched`] changed, under the key that was marked. The
    /// favourite mark stays as it is now.
    ///
    /// A match or new content may have given the item another key since. Its history gets the same only while it is
    /// still what the mark left there, so that what was watched under the match is not lost: at no position, marked the
    /// same way, with the time from before the mark. The mark can therefore stay under the new key. History there that is
    /// older than the last play before the mark, or only a mark by hand made the same way, can still be replaced. The
    /// mark of an item that has gone into another one since stays with that one.
    ///
    /// # Errors
    /// See [`UserDb`](crate::UserDb).
    pub fn undo(&self, marked: &Marked) -> Result<(), DbError> {
        let ids: Vec<_> = marked.items.iter().map(|item| item.item).collect();
        let sql = "SELECT id, key FROM items WHERE id IN (SELECT value FROM json_each(?1))";
        let rows = self.read(sql, [format!("{ids:?}")], |row| {
            <(i64, Option<String>)>::try_from(row)
        })?;
        let present: HashMap<_, _> = rows.into_iter().collect();
        let old: Vec<_> = marked
            .items
            .iter()
            .map(|item| (item.key.as_str(), item.before))
            .collect();
        let changed: Vec<_> = marked
            .items
            .iter()
            .filter_map(|item| Some((present.get(&item.item)?.as_deref()?, item.before)))
            .collect();
        self.user().restore(&old, &changed, marked.watched)
    }

    /// The end of a video: every item of this file is watched, at position zero, played at `now`. Call it with the last file
    /// of what was played. A position is saved again for this playback only when the viewer goes back before the mark at
    /// which the video counts as watched. Tells whether there was a key to mark.
    ///
    /// # Errors
    /// See [`UserDb`](crate::UserDb).
    pub fn finish(&self, file: FileId, now: SystemTime) -> Result<bool, DbError> {
        let sql = "SELECT key FROM item_files JOIN items ON items.id = item WHERE file = ?1 AND key IS NOT NULL";
        let keys = self.read(sql, [file.0], |row| row.get::<_, String>(0))?;
        self.user().mark(&keys, true, Some(now))?;
        Ok(!keys.is_empty())
    }
}

/// The kind as it is stored.
fn kind_name(kind: TitleKind) -> &'static str {
    match kind {
        TitleKind::Film => "film",
        TitleKind::Show => "show",
    }
}

fn id(row: &Row<'_>) -> rusqlite::Result<ItemId> {
    row.get(0).map(ItemId)
}

/// Poster, backdrop, `BlurHash`, wash colour, length and rating of a card.
type Look = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<i64>,
    Option<u8>,
);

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
    String,
    Option<u16>,
    Option<String>,
    Option<i64>,
    Option<String>,
);

/// A row of `credits`.
fn credit(row: &Row<'_>) -> rusqlite::Result<Credit> {
    <(String, String, Option<String>, Option<String>)>::try_from(row).map(
        |(role, name, character, photo_hash)| Credit {
            name,
            // The table allows no other role.
            role: match role.as_str() {
                "director" => CreditRole::Director,
                "writer" => CreditRole::Writer,
                "music" => CreditRole::Music,
                "editor" => CreditRole::Editor,
                _ => CreditRole::Cast,
            },
            character,
            photo_hash,
        },
    )
}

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
            poster: None,
            backdrop: None,
            blurhash: None,
            wash: None,
            length: None,
            rating_tenths: None,
            genres: Vec::new(),
        }
    })
}

/// Adds to each card its look, in the same order, and its genres, which come by item and name.
fn complete(cards: Vec<Card>, looks: Vec<Look>, genres: Vec<(i64, String)>) -> Vec<Card> {
    let mut names = HashMap::<i64, Vec<String>>::new();
    for (item, genre) in genres {
        names.entry(item).or_default().push(genre);
    }
    cards
        .into_iter()
        .zip(looks)
        .map(
            |(card, (poster, backdrop, blurhash, wash, length, rating_tenths))| Card {
                poster,
                backdrop,
                blurhash,
                wash: wash.and_then(unpack_rgb),
                length: length.map(MediaTime::from_nanos),
                rating_tenths,
                genres: names.get(&card.id.0).cloned().unwrap_or_default(),
                ..card
            },
        )
        .collect()
}

/// Whether this is a letter of Chinese or Japanese.
fn is_unspaced(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}')
}

#[cfg(test)]
mod tests;
