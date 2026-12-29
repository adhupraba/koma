//! What `user.db` holds: sources, their folders, the state of items, and settings. Every change happens completely or
//! not at all, and is on the disk when the call returns.

use std::fmt;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use koma_core::{
    ItemKey, ItemState, MediaTime, Source, SourceFolder, SourceId, SubtitleBackground,
    SubtitleColour, SubtitleSize, TextStyle, VPath,
};
use rusqlite::{Connection, OptionalExtension, Params, TransactionBehavior};

use crate::error::{DbError, DbFile};
use crate::sqlite;

/// The open `user.db`. No `Debug`, because a `Connection` prints its path.
///
/// Every call fails with [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be read or written.
pub struct UserDb(pub(crate) Mutex<Connection>);

impl UserDb {
    /// The connection, for one change or one answer at a time.
    pub(crate) fn connection(&self) -> MutexGuard<'_, Connection> {
        sqlite::lock(&self.0)
    }
}

/// Sources and folders.
impl UserDb {
    /// Adds a source and gives its id. A root that is a source already keeps its id and folders, and gets the new name.
    /// Roots are compared as text.
    ///
    /// # Errors
    /// See [`UserDb`]. An empty root is [`DbError::Sqlite`] with the code 275.
    pub fn add_source(&self, name: &str, root: &str) -> Result<SourceId, DbError> {
        let sql = "INSERT INTO sources (name, root) VALUES (?1, ?2)
            ON CONFLICT (root) DO UPDATE SET name = excluded.name RETURNING id";
        // Not `query_row`: it stops at the row and loses the error of a commit that fails after it.
        DbFile::User.sqlite(
            self.connection()
                .query_one(sql, [name, root], |row| row.get(0).map(SourceId)),
        )
    }

    /// Every source, in the order in which they were added.
    ///
    /// # Errors
    /// See [`UserDb`].
    pub fn sources(&self) -> Result<Vec<Source>, DbError> {
        let sql = "SELECT id, name, root FROM sources ORDER BY id";
        let rows = self.connection().prepare(sql).and_then(|mut statement| {
            statement
                .query_map([], |row| <(i64, String, String)>::try_from(row))
                .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
        });
        let source = |(id, name, root)| Source {
            id: SourceId(id),
            name,
            root,
        };
        DbFile::User
            .sqlite(rows)
            .map(|rows| rows.into_iter().map(source).collect())
    }

    /// Removes a source and what was chosen for its folders. The state of its items stays (ADR-0027).
    ///
    /// # Errors
    /// See [`UserDb`].
    pub fn remove_source(&self, source: SourceId) -> Result<(), DbError> {
        self.execute("DELETE FROM sources WHERE id = ?1", [source.0])
    }

    /// The folders of a source for which something was chosen, by path. Every other folder is included and no favourite.
    ///
    /// # Errors
    /// See [`UserDb`]. A path that Koma would not have written is [`DbError::UnknownValue`].
    pub fn source_folders(&self, source: SourceId) -> Result<Vec<SourceFolder>, DbError> {
        let sql =
            "SELECT path, included, favourite FROM source_folders WHERE source = ?1 ORDER BY path";
        let rows = self.connection().prepare(sql).and_then(|mut statement| {
            statement
                .query_map([source.0], |row| <(String, bool, bool)>::try_from(row))
                .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
        });
        let folder = |(path, included, favourite)| {
            VPath::new(source, path)
                .map(|path| SourceFolder {
                    path,
                    included,
                    favourite,
                })
                .map_err(|_| DbError::UnknownValue(DbFile::User))
        };
        DbFile::User
            .sqlite(rows)
            .and_then(|rows| rows.into_iter().map(folder).collect())
    }

    /// Takes a folder into the library or leaves it out.
    ///
    /// # Errors
    /// See [`UserDb`]. A source that does not exist is [`DbError::Sqlite`] with the code 787.
    pub fn set_folder_included(&self, folder: &VPath, included: bool) -> Result<(), DbError> {
        self.execute(
            "INSERT INTO source_folders (source, path, included) VALUES (?1, ?2, ?3)
            ON CONFLICT DO UPDATE SET included = excluded.included",
            (folder.source().0, folder.path(), included),
        )
    }

    /// Makes a folder a favourite or not.
    ///
    /// # Errors
    /// As [`UserDb::set_folder_included`].
    pub fn set_folder_favourite(&self, folder: &VPath, favourite: bool) -> Result<(), DbError> {
        self.execute(
            "INSERT INTO source_folders (source, path, favourite) VALUES (?1, ?2, ?3)
            ON CONFLICT DO UPDATE SET favourite = excluded.favourite",
            (folder.source().0, folder.path(), favourite),
        )
    }
}

/// The state of items.
impl UserDb {
    /// What the user did with an item; the default when nothing is stored.
    ///
    /// # Errors
    /// See [`UserDb`].
    pub fn item_state(&self, key: &ItemKey) -> Result<ItemState, DbError> {
        let sql = "SELECT position, watched, favourite FROM user_state WHERE key = ?1";
        let row = self
            .connection()
            .query_row(sql, [key.as_str()], |row| {
                <(i64, bool, bool)>::try_from(row)
            })
            .optional();
        let state = |(position, watched, favourite)| ItemState {
            position: MediaTime::from_nanos(position),
            watched,
            favourite,
        };
        DbFile::User
            .sqlite(row)
            .map(|row| row.map(state).unwrap_or_default())
    }

    /// Saves where playing goes on, and that this was at the time `now`. The zero position takes the item out of those in
    /// progress.
    ///
    /// # Errors
    /// See [`UserDb`]. A negative position is [`DbError::Sqlite`] with the code 275.
    pub fn set_position(
        &self,
        key: &ItemKey,
        position: MediaTime,
        now: SystemTime,
    ) -> Result<(), DbError> {
        self.execute(
            "INSERT INTO user_state (key, position, played) VALUES (?1, ?2, ?3)
            ON CONFLICT DO UPDATE SET position = excluded.position, played = excluded.played",
            (key.as_str(), position.as_nanos(), millis(now)),
        )
    }

    /// Makes an item a favourite or not.
    ///
    /// # Errors
    /// See [`UserDb`].
    pub fn set_favourite(&self, key: &ItemKey, favourite: bool) -> Result<(), DbError> {
        self.execute(
            "INSERT INTO user_state (key, favourite) VALUES (?1, ?2)
            ON CONFLICT DO UPDATE SET favourite = excluded.favourite",
            (key.as_str(), favourite),
        )
    }
}

/// What [`Databases::set_watched`](crate::Databases::set_watched) changed, for
/// [`Databases::undo`](crate::Databases::undo). Its `Debug` shows only how many items were marked and how many have no
/// key yet (ADR-0028).
#[derive(Clone, Default)]
pub struct Marked {
    pub(crate) items: Vec<MarkedItem>,
    /// The mark that was made.
    pub(crate) watched: bool,
    pub(crate) without_key: usize,
}

/// An item that was marked, the key that it had and what was stored under it.
#[derive(Clone)]
pub(crate) struct MarkedItem {
    pub(crate) item: i64,
    pub(crate) key: String,
    pub(crate) before: Before,
}

impl Marked {
    /// How many items were marked.
    #[must_use]
    pub fn marked(&self) -> usize {
        self.items.len()
    }

    /// How many items have no key yet, because no file of theirs has been read. They could not be marked, and nothing is
    /// stored for them.
    #[must_use]
    pub fn without_key(&self) -> usize {
        self.without_key
    }
}

impl fmt::Debug for Marked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Marked")
            .field("marked", &self.marked())
            .field("without_key", &self.without_key)
            .finish_non_exhaustive()
    }
}

/// What goes from `user.db` when a match is taken back (ADR-0070).
#[derive(Default)]
pub(crate) struct TakenBack {
    /// The content and episode of each choice that goes.
    pub(crate) choices: Vec<(String, String)>,
    /// The old and the new key of each item.
    pub(crate) states: Vec<(String, String)>,
}

/// Gives the item `?2` what is stored for `?1`, too.
const COPY_STATE: &str = "INSERT INTO user_state (key, position, played, watched, favourite)
    SELECT ?2, position, played, watched, favourite FROM user_state WHERE key = ?1
    ON CONFLICT DO UPDATE SET
        position = CASE WHEN excluded.played > ifnull(played, -1) THEN excluded.position
            WHEN excluded.played = played THEN min(position, excluded.position) ELSE position END,
        played = CASE WHEN excluded.played > ifnull(played, -1) THEN excluded.played ELSE played END,
        watched = max(watched, excluded.watched),
        favourite = max(favourite, excluded.favourite)";

/// What was stored under a key before a mark: the default when nothing was.
#[derive(Clone, Copy, Default)]
pub(crate) struct Before {
    position: i64,
    played: Option<i64>,
    watched: bool,
}

/// Marks by key.
impl UserDb {
    /// Marks the items with these keys as watched or not, clears their positions, and returns what was stored under each
    /// before. A time `played` is stored with the mark; without one the time stays. All of them change, or none.
    pub(crate) fn mark(
        &self,
        keys: &[String],
        watched: bool,
        played: Option<SystemTime>,
    ) -> Result<Vec<Before>, DbError> {
        let played = played.map(millis);
        let mut connection = self.connection();
        let marked = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .and_then(|transaction| {
                // Read all first: the two episodes of one file share their key.
                let sql = "SELECT position, played, watched FROM user_state WHERE key = ?1";
                let before = keys
                    .iter()
                    .map(|key| {
                        let row = transaction
                            .query_row(sql, [key], |row| <(i64, Option<i64>, bool)>::try_from(row));
                        row.optional().map(|row| {
                            row.map_or_else(Before::default, |(position, played, watched)| Before {
                                position,
                                played,
                                watched,
                            })
                        })
                    })
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                let sql = "INSERT INTO user_state (key, watched, played) VALUES (?1, ?2, ?3)
                    ON CONFLICT DO UPDATE SET position = 0, watched = excluded.watched,
                        played = ifnull(excluded.played, played)";
                keys.iter()
                    .try_for_each(|key| transaction.execute(sql, (key, watched, played)).map(drop))
                    .and_then(|()| transaction.commit())
                    .map(|()| before)
            });
        DbFile::User.sqlite(marked)
    }

    /// Stores position, time and mark as they were, for each key of `marked`. Under a key of `changed`, which an item has
    /// got since, only where its row is still what a mark as `watched` left there: at no position, with the time from
    /// before. The favourite mark stays.
    pub(crate) fn restore(
        &self,
        marked: &[(&str, Before)],
        changed: &[(&str, Before)],
        watched: bool,
    ) -> Result<(), DbError> {
        let mut connection = self.connection();
        let restored = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .and_then(|transaction| {
                // Before the keys that were marked: one of them can be the new key of another item.
                let sql = "UPDATE user_state SET position = ?2, watched = ?4
                    WHERE key = ?1 AND position = 0 AND played IS ?3 AND watched = ?5";
                changed.iter().try_for_each(|(key, before)| {
                    let params = (key, before.position, before.played, before.watched, watched);
                    transaction.execute(sql, params).map(drop)
                })?;
                let sql = "INSERT INTO user_state (key, position, played, watched) VALUES (?1, ?2, ?3, ?4)
                    ON CONFLICT DO UPDATE SET position = excluded.position, played = excluded.played,
                        watched = excluded.watched";
                marked
                    .iter()
                    .try_for_each(|(key, before)| {
                        let params = (key, before.position, before.played, before.watched);
                        transaction.execute(sql, params).map(drop)
                    })
                    .and_then(|()| transaction.commit())
            });
        DbFile::User.sqlite(restored)
    }
}

/// What the library needs when the key of an item changes or an item is gone (ADR-0062).
impl UserDb {
    /// Gives the item `to` what is stored for `from`, too. Watched and favourite win over not, and of two positions the one
    /// that was saved last; of two that were saved at the same time the smaller one, because only a mark by hand clears a
    /// position without a new time. Doing it again changes nothing.
    pub(crate) fn copy_state(&self, from: &str, to: &str) -> Result<(), DbError> {
        self.execute(COPY_STATE, [from, to])
    }

    /// Forgets the choices in `back` and gives each of its new keys what is stored for the old one, as
    /// [`UserDb::copy_state`] does. All of it happens, or nothing.
    pub(crate) fn take_back(&self, back: &TakenBack) -> Result<(), DbError> {
        let mut connection = self.connection();
        let taken = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .and_then(|transaction| {
                let sql = "DELETE FROM choices WHERE item = ?1 AND episode = ?2";
                back.choices
                    .iter()
                    .try_for_each(|(item, episode)| {
                        transaction.execute(sql, [item, episode]).map(drop)
                    })
                    .and_then(|()| {
                        back.states.iter().try_for_each(|(from, to)| {
                            transaction.execute(COPY_STATE, [from, to]).map(drop)
                        })
                    })
                    .and_then(|()| transaction.commit())
            });
        DbFile::User.sqlite(taken)
    }

    /// The match that the user chose for this content or name.
    pub(crate) fn choice(&self, item: &str, episode: &str) -> Result<Option<String>, DbError> {
        let sql = "SELECT key FROM choices WHERE item = ?1 AND episode = ?2";
        let connection = self.connection();
        let key = connection.query_row(sql, [item, episode], |row| row.get(0));
        DbFile::User.sqlite(key.optional())
    }

    /// Stores the match that the user chose for this content or name.
    pub(crate) fn choose(&self, item: &str, episode: &str, key: &str) -> Result<(), DbError> {
        self.execute(
            "INSERT INTO choices VALUES (?1, ?2, ?3)
            ON CONFLICT DO UPDATE SET key = excluded.key WHERE key <> excluded.key",
            [item, episode, key],
        )
    }

    /// Deletes the state of these items, except of those whose position was saved at `before` (milliseconds since 1970)
    /// or later.
    pub(crate) fn forget(&self, keys: &[String], before: i64) -> Result<(), DbError> {
        let mut connection = self.connection();
        let forgotten = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .and_then(|transaction| {
                let sql = "DELETE FROM user_state WHERE key = ?1 AND ifnull(played, 0) < ?2";
                keys.iter()
                    .try_for_each(|key| transaction.execute(sql, (key, before)).map(drop))
                    .and_then(|()| transaction.commit())
            });
        DbFile::User.sqlite(forgotten)
    }
}

/// Settings. One that was never set, or holds a value that this Koma does not know, has its default.
impl UserDb {
    /// Whether every request to online services is stopped; off by default. A value that Koma does not know counts as on,
    /// so that nothing is sent against the user's wish.
    ///
    /// # Errors
    /// See [`UserDb`].
    pub fn offline_mode(&self) -> Result<bool, DbError> {
        let sql = "SELECT value FROM settings WHERE name = 'offline-mode'";
        let value = self
            .connection()
            .query_row(sql, [], |row| row.get::<_, String>(0));
        DbFile::User
            .sqlite(value.optional())
            .map(|value| value.is_some_and(|value| value != "off"))
    }

    /// Turns the offline mode on or off.
    ///
    /// # Errors
    /// See [`UserDb`].
    pub fn set_offline_mode(&self, on: bool) -> Result<(), DbError> {
        self.execute(
            "INSERT OR REPLACE INTO settings VALUES ('offline-mode', ?1)",
            [if on { "on" } else { "off" }],
        )
    }

    /// Whether the user has seen the one-time notice about looking titles up online (UI spec §3.7).
    /// Defaults to `false`; an unknown stored value also counts as `false` so the notice is not skipped.
    ///
    /// # Errors
    /// See [`UserDb`].
    pub fn first_start_notice_seen(&self) -> Result<bool, DbError> {
        let sql = "SELECT value FROM settings WHERE name = 'first-start-notice-seen'";
        let value = self
            .connection()
            .query_row(sql, [], |row| row.get::<_, String>(0));
        DbFile::User
            .sqlite(value.optional())
            .map(|value| value.is_some_and(|value| value == "yes"))
    }

    /// Records whether the user has seen the first-start online-lookup notice (UI spec §3.7).
    ///
    /// # Errors
    /// See [`UserDb`].
    pub fn set_first_start_notice_seen(&self, seen: bool) -> Result<(), DbError> {
        self.execute(
            "INSERT OR REPLACE INTO settings VALUES ('first-start-notice-seen', ?1)",
            [if seen { "yes" } else { "no" }],
        )
    }

    /// How plain-text subtitles look.
    ///
    /// # Errors
    /// See [`UserDb`].
    pub fn subtitle_style(&self) -> Result<TextStyle, DbError> {
        use {SubtitleBackground as Background, SubtitleColour as Colour, SubtitleSize as Size};
        type Stored = Option<String>;
        let sql = "SELECT (SELECT value FROM settings WHERE name = 'subtitle-size'),
            (SELECT value FROM settings WHERE name = 'subtitle-colour'),
            (SELECT value FROM settings WHERE name = 'subtitle-background')";
        let stored = self
            .connection()
            .query_row(sql, [], |row| <(Stored, Stored, Stored)>::try_from(row));
        let default = TextStyle::default();
        DbFile::User
            .sqlite(stored)
            .map(|(size, colour, background)| TextStyle {
                size: known(size, &[Size::Small, Size::Medium, Size::Large], size_name)
                    .unwrap_or(default.size),
                colour: known(colour, &[Colour::White, Colour::Yellow], colour_name)
                    .unwrap_or(default.colour),
                background: known(
                    background,
                    &[Background::Outline, Background::Box],
                    background_name,
                )
                .unwrap_or(default.background),
            })
    }

    /// Changes how plain-text subtitles look.
    ///
    /// # Errors
    /// See [`UserDb`].
    pub fn set_subtitle_style(&self, style: TextStyle) -> Result<(), DbError> {
        self.execute(
            "INSERT OR REPLACE INTO settings
            VALUES ('subtitle-size', ?1), ('subtitle-colour', ?2), ('subtitle-background', ?3)",
            [
                size_name(style.size),
                colour_name(style.colour),
                background_name(style.background),
            ],
        )
    }

    fn execute(&self, sql: &str, params: impl Params) -> Result<(), DbError> {
        DbFile::User.sqlite(self.connection().execute(sql, params).map(drop))
    }
}

/// Milliseconds since 1970; a clock set to an earlier time gives 0.
pub(crate) fn millis(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    })
}

/// The value that is stored under its name, if it is one of `all`.
fn known<T: Copy>(stored: Option<String>, all: &[T], name: fn(T) -> &'static str) -> Option<T> {
    stored.and_then(|stored| all.iter().copied().find(|value| name(*value) == stored))
}

fn size_name(size: SubtitleSize) -> &'static str {
    match size {
        SubtitleSize::Small => "small",
        SubtitleSize::Medium => "medium",
        SubtitleSize::Large => "large",
    }
}

fn colour_name(colour: SubtitleColour) -> &'static str {
    match colour {
        SubtitleColour::White => "white",
        SubtitleColour::Yellow => "yellow",
    }
}

fn background_name(background: SubtitleBackground) -> &'static str {
    match background {
        SubtitleBackground::Outline => "outline",
        SubtitleBackground::Box => "box",
    }
}

#[cfg(test)]
mod tests;
