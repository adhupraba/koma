//! The migrations of both files. The n-th entry brings a file from version n - 1 to version n.
//!
//! `koma` opens the files since step 11, so a developer's or tester's real `user.db` exists and version 1 no longer
//! changes. Every later change of either file is a new entry, and a test migrates a file of the version before
//! (ADR-0027).

/// The migrations of both files.
#[derive(Clone, Copy)]
pub(crate) struct Schemas {
    pub(crate) library: &'static [&'static str],
    pub(crate) user: &'static [&'static str],
}

/// What this Koma works with. Every version of either file keeps the table `meta`: Koma reads its own version from it
/// even in a file that is too new.
pub(crate) const CURRENT: Schemas = Schemas {
    library: &[
        "CREATE TABLE meta (name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT, WITHOUT ROWID;
        -- modified in nanoseconds since 1970, every other time in milliseconds. hash is that of the fingerprint (ADR-0062),
        -- content the key of the last fingerprint, also while the file waits for a new one, gone when a listing first missed the file.
        CREATE TABLE files (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source INTEGER NOT NULL,
            path TEXT NOT NULL,
            size INTEGER NOT NULL,
            modified INTEGER NOT NULL,
            hash BLOB CHECK (length(hash) = 32),
            content TEXT,
            gone INTEGER,
            duration INTEGER CHECK (duration IS NULL OR duration > 0),
            width INTEGER CHECK (width IS NULL OR width > 0),
            height INTEGER CHECK (height IS NULL OR height > 0),
            codec TEXT,
            hdr TEXT CHECK (hdr IS NULL OR hdr IN ('sdr', 'hdr10', 'hlg', 'dv')),
            probe_json TEXT,
            probe_error TEXT,
            CHECK (hdr IS NULL OR probe_error IS NULL),
            UNIQUE (source, path)
        ) STRICT;
        CREATE INDEX files_by_hash ON files (hash);
        CREATE INDEX files_gone ON files (gone) WHERE gone IS NOT NULL;
        -- Items without a match can share a key. sort_title is the title as it is sorted (title.rs).
        CREATE TABLE items (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            kind TEXT NOT NULL CHECK (kind IN ('film', 'show', 'episode', 'other')),
            key TEXT,
            title TEXT NOT NULL,
            sort_title TEXT NOT NULL,
            year INTEGER,
            show INTEGER REFERENCES items,
            season INTEGER,
            episode INTEGER,
            added INTEGER NOT NULL,
            state TEXT NOT NULL DEFAULT 'none' CHECK (state IN ('none', 'review', 'found', 'chosen')),
            overview TEXT,
            tagline TEXT,
            rating_tenths INTEGER CHECK (rating_tenths IS NULL OR (rating_tenths >= 0 AND rating_tenths <= 100)),
            certification TEXT,
            runtime_secs INTEGER CHECK (runtime_secs IS NULL OR runtime_secs > 0),
            poster_hash TEXT,
            backdrop_hash TEXT,
            logo_hash TEXT,
            blurhash TEXT,
            wash_rgb INTEGER CHECK (wash_rgb IS NULL OR (wash_rgb >= 0 AND wash_rgb <= 16777215)),
            credits_json TEXT,
            CHECK ((kind = 'episode') = (show IS NOT NULL) AND (kind = 'episode') = (episode IS NOT NULL))
        ) STRICT;
        CREATE TABLE item_genres (
            item INTEGER NOT NULL REFERENCES items ON DELETE CASCADE,
            genre TEXT NOT NULL CHECK (genre <> ''),
            PRIMARY KEY (item, genre)
        ) STRICT, WITHOUT ROWID;
        CREATE INDEX item_genres_by_genre ON item_genres (genre, item);
        CREATE INDEX items_by_key ON items (key);
        CREATE INDEX items_by_show ON items (show);
        -- The orders of films and shows.
        CREATE INDEX titles_by_added ON items (added, id, kind, key) WHERE kind IN ('film', 'show');
        CREATE INDEX titles_by_title ON items (sort_title, year, id, kind, key) WHERE kind IN ('film', 'show');
        CREATE INDEX titles_by_year ON items (year DESC, sort_title, id, kind, key) WHERE kind IN ('film', 'show');
        CREATE INDEX items_to_review ON items (sort_title, year) WHERE state = 'review';
        -- The words of titles and years, without accents. It holds no text of its own, and the triggers keep it as the items are.
        CREATE VIRTUAL TABLE search USING fts5 (title, year, content = '', contentless_delete = 1, tokenize = 'unicode61 remove_diacritics 2');
        CREATE TRIGGER search_added AFTER INSERT ON items BEGIN
            INSERT INTO search (rowid, title, year) VALUES (new.id, new.title, new.year);
        END;
        CREATE TRIGGER search_changed AFTER UPDATE OF title, year ON items BEGIN
            INSERT OR REPLACE INTO search (rowid, title, year) VALUES (new.id, new.title, new.year);
        END;
        CREATE TRIGGER search_dropped AFTER DELETE ON items BEGIN
            DELETE FROM search WHERE rowid = old.id;
        END;
        -- chosen when the user chose the match for this file, and not only for another version.
        CREATE TABLE item_files (
            item INTEGER NOT NULL REFERENCES items ON DELETE CASCADE,
            file INTEGER NOT NULL REFERENCES files ON DELETE CASCADE,
            version INTEGER NOT NULL,
            part INTEGER NOT NULL,
            chosen INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (item, file),
            UNIQUE (item, version, part)
        ) STRICT, WITHOUT ROWID;
        CREATE INDEX item_files_by_file ON item_files (file);
        -- The keys that the names of a show give, also after it has a match.
        CREATE TABLE show_names (name TEXT PRIMARY KEY, show INTEGER NOT NULL REFERENCES items ON DELETE CASCADE)
            STRICT, WITHOUT ROWID;
        CREATE INDEX show_names_by_show ON show_names (show);
        -- When the last complete listing of a source started.
        CREATE TABLE listings (source INTEGER PRIMARY KEY, started INTEGER NOT NULL) STRICT;
        -- Keys that items of this library had, and since when they do not.
        CREATE TABLE old_keys (key TEXT PRIMARY KEY, since INTEGER NOT NULL) STRICT, WITHOUT ROWID;
        -- Persistent priority job queue (ADR-0027). not_before is in milliseconds since 1970; higher priority runs first.
        CREATE TABLE jobs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            kind TEXT NOT NULL CHECK (kind IN ('fingerprint', 'probe', 'match')),
            target INTEGER NOT NULL,
            priority INTEGER NOT NULL DEFAULT 0,
            attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
            not_before INTEGER NOT NULL DEFAULT 0,
            UNIQUE (kind, target)
        ) STRICT;
        CREATE INDEX jobs_order ON jobs (priority DESC, id);
        CREATE TRIGGER jobs_file_dropped AFTER DELETE ON files BEGIN
            DELETE FROM jobs WHERE kind IN ('fingerprint', 'probe') AND target = old.id;
        END;
        CREATE TRIGGER jobs_item_dropped AFTER DELETE ON items BEGIN
            DELETE FROM jobs WHERE kind = 'match' AND target = old.id;
        END;
        CREATE TRIGGER jobs_file_changed AFTER UPDATE OF size, modified ON files
        WHEN old.size <> new.size OR old.modified <> new.modified BEGIN
            UPDATE jobs SET attempts = 0, not_before = 0
            WHERE kind IN ('fingerprint', 'probe') AND target = new.id;
        END;",
        "-- length is how long an item plays, in nanoseconds: that of all parts of its first version, else the running time of
        -- its metadata. NULL when neither is known. A show has none. The view says what it is; the column is what an order reads.
        ALTER TABLE items ADD COLUMN length INTEGER CHECK (length IS NULL OR length > 0);
        -- total() cannot overflow as sum() can, and gives 0 without rows, hence the count.
        CREATE VIEW item_lengths (item, length) AS SELECT i.id, ifnull(
            (SELECT CASE WHEN count(*) > 0 AND count(*) = count(duration)
                    THEN CAST(min(total(duration), 9e18) AS INTEGER) END
                FROM item_files l JOIN files ON files.id = l.file
                WHERE l.item = i.id AND l.version = (SELECT min(version) FROM item_files o WHERE o.item = i.id)),
            i.runtime_secs * 1000000000) FROM items i;
        UPDATE items SET length = (SELECT length FROM item_lengths WHERE item = items.id) WHERE kind <> 'show';
        CREATE INDEX titles_by_rating ON items (rating_tenths DESC, sort_title, id, kind, key) WHERE kind IN ('film', 'show');
        CREATE INDEX titles_by_length ON items (length DESC, sort_title, id, kind, key) WHERE kind IN ('film', 'show');
        CREATE INDEX others_by_title ON items (sort_title, id) WHERE kind = 'other';
        DROP INDEX items_by_show;
        -- Not partial, so that the foreign key items.show can use it too.
        CREATE INDEX episodes_by_show ON items (show, season, episode, key);
        CREATE TRIGGER length_probed AFTER UPDATE OF duration ON files WHEN old.duration IS NOT new.duration BEGIN
            UPDATE items SET length = (SELECT length FROM item_lengths WHERE item = items.id)
            WHERE id IN (SELECT item FROM item_files WHERE file = new.id);
        END;
        CREATE TRIGGER length_runtime AFTER UPDATE OF runtime_secs ON items WHEN old.runtime_secs IS NOT new.runtime_secs BEGIN
            UPDATE items SET length = (SELECT length FROM item_lengths WHERE item = items.id)
            WHERE id = new.id AND kind <> 'show';
        END;
        CREATE TRIGGER length_part_added AFTER INSERT ON item_files BEGIN
            UPDATE items SET length = (SELECT length FROM item_lengths WHERE item = items.id) WHERE id = new.item;
        END;
        CREATE TRIGGER length_part_changed AFTER UPDATE OF item, file, version ON item_files BEGIN
            UPDATE items SET length = (SELECT length FROM item_lengths WHERE item = items.id)
            WHERE id IN (old.item, new.item);
        END;
        CREATE TRIGGER length_part_dropped AFTER DELETE ON item_files BEGIN
            UPDATE items SET length = (SELECT length FROM item_lengths WHERE item = items.id) WHERE id = old.item;
        END;",
        "-- name_title and name_year are what the name of a file says about its title. items.title and year are those of the
        -- metadata, else these; show_names keeps the same for a show. So a provider's title can be taken back.
        ALTER TABLE files ADD COLUMN name_title TEXT;
        ALTER TABLE files ADD COLUMN name_year INTEGER;
        -- Until this version every title came from a name. A file of a double episode takes that of the one added first.
        UPDATE files SET (name_title, name_year) = (SELECT i.title, i.year FROM item_files l JOIN items i ON i.id = l.item
            WHERE l.file = files.id ORDER BY i.id LIMIT 1);
        ALTER TABLE show_names ADD COLUMN title TEXT NOT NULL DEFAULT '';
        ALTER TABLE show_names ADD COLUMN year INTEGER;
        -- Not `show`: that name means items.show here.
        UPDATE show_names SET (title, year) = (SELECT i.title, i.year FROM items i WHERE i.id = show_names.show);
        -- imdb and tvdb are the ids of a match at IMDb and TheTVDB, released the release of a film or the first air date
        -- of a show or episode as YYYY-MM-DD. The credits of an item are in the order in which they are shown.
        ALTER TABLE items ADD COLUMN imdb TEXT;
        ALTER TABLE items ADD COLUMN tvdb INTEGER;
        ALTER TABLE items ADD COLUMN released TEXT;
        ALTER TABLE items DROP COLUMN credits_json;
        CREATE TABLE credits (
            item INTEGER NOT NULL REFERENCES items ON DELETE CASCADE,
            place INTEGER NOT NULL,
            role TEXT NOT NULL CHECK (role IN ('director', 'writer', 'music', 'editor', 'cast')),
            name TEXT NOT NULL CHECK (name <> ''),
            character TEXT,
            photo_hash TEXT,
            PRIMARY KEY (item, place)
        ) STRICT, WITHOUT ROWID;
        -- added of a show is the latest of its episodes, which triggers keep. An equal time writes nothing. The index gives
        -- them that time without a walk through the episodes.
        CREATE INDEX episodes_by_added ON items (show, added) WHERE show IS NOT NULL;
        UPDATE items SET added = ifnull((SELECT max(e.added) FROM items e WHERE e.show = items.id), added)
            WHERE kind = 'show';
        CREATE TRIGGER show_grew AFTER INSERT ON items WHEN new.show IS NOT NULL BEGIN
            UPDATE items SET added = new.added WHERE id = new.show AND added < new.added;
        END;
        CREATE TRIGGER show_changed AFTER UPDATE OF added, show ON items
        WHEN old.show IS NOT new.show OR (new.show IS NOT NULL AND old.added <> new.added) BEGIN
            UPDATE items SET added = ifnull((SELECT max(e.added) FROM items e WHERE e.show = items.id), added)
            WHERE id IN (old.show, new.show);
        END;
        CREATE TRIGGER show_shrank AFTER DELETE ON items WHEN old.show IS NOT NULL BEGIN
            UPDATE items SET added = ifnull((SELECT max(e.added) FROM items e WHERE e.show = items.id), added)
            WHERE id = old.show;
        END;",
        "-- enriched says what the saved details of an item came from: NULL nothing was saved, 0 saved with nothing in it, 1 the
        -- files of the user alone, else when the oldest thing of a provider in them was fetched, in milliseconds since 1970.
        ALTER TABLE items ADD COLUMN enriched INTEGER;
        -- A CHECK cannot be changed, so the table is made anew. Its triggers go first, or the renaming fails.
        DROP TRIGGER jobs_file_dropped;
        DROP TRIGGER jobs_item_dropped;
        DROP TRIGGER jobs_file_changed;
        CREATE TABLE new_jobs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            kind TEXT NOT NULL CHECK (kind IN ('fingerprint', 'probe', 'match', 'enrich')),
            target INTEGER NOT NULL,
            priority INTEGER NOT NULL DEFAULT 0,
            attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
            not_before INTEGER NOT NULL DEFAULT 0,
            -- How often an enrichment job has come back for a picture alone.
            misses INTEGER NOT NULL DEFAULT 0 CHECK (misses >= 0),
            UNIQUE (kind, target)
        ) STRICT;
        INSERT INTO new_jobs (id, kind, target, priority, attempts, not_before)
        SELECT id, kind, target, priority, attempts, not_before FROM jobs;
        DROP TABLE jobs;
        ALTER TABLE new_jobs RENAME TO jobs;
        CREATE INDEX jobs_order ON jobs (priority DESC, id);
        CREATE TRIGGER jobs_file_dropped AFTER DELETE ON files BEGIN
            DELETE FROM jobs WHERE kind IN ('fingerprint', 'probe') AND target = old.id;
        END;
        CREATE TRIGGER jobs_item_dropped AFTER DELETE ON items BEGIN
            DELETE FROM jobs WHERE kind IN ('match', 'enrich') AND target = old.id;
        END;
        CREATE TRIGGER jobs_file_changed AFTER UPDATE OF size, modified ON files
        WHEN old.size <> new.size OR old.modified <> new.modified BEGIN
            UPDATE jobs SET attempts = 0, not_before = 0
            WHERE kind IN ('fingerprint', 'probe') AND target = new.id;
        END;
        -- An episode or other video always gets its details, a film or show only with a match or when it is kept. A job
        -- that waits after a failure starts anew, because it is about something else. Below matching, so that the match
        -- comes first.
        CREATE TRIGGER enrich_added AFTER INSERT ON items
        WHEN new.kind IN ('episode', 'other') OR new.state IN ('found', 'chosen') BEGIN
            INSERT INTO jobs (kind, target, priority) VALUES ('enrich', new.id, -10)
            ON CONFLICT (kind, target) DO UPDATE SET attempts = 0, not_before = 0, misses = 0;
        END;
        CREATE TRIGGER enrich_changed AFTER UPDATE OF key, state ON items
        WHEN (new.kind IN ('episode', 'other') OR new.state IN ('found', 'chosen'))
            AND (old.key IS NOT new.key OR (old.state IN ('none', 'review') AND new.state IN ('found', 'chosen'))) BEGIN
            INSERT INTO jobs (kind, target, priority) VALUES ('enrich', new.id, -10)
            ON CONFLICT (kind, target) DO UPDATE SET attempts = 0, not_before = 0, misses = 0;
        END;
        -- What was saved for another key says nothing about this one, so it is due again.
        CREATE TRIGGER enrich_stale AFTER UPDATE OF key ON items WHEN old.key IS NOT new.key BEGIN
            UPDATE items SET enriched = NULL WHERE id = new.id;
        END;
        INSERT INTO jobs (kind, target, priority) SELECT 'enrich', id, -10 FROM items
        WHERE kind IN ('episode', 'other') OR state IN ('found', 'chosen');",
        "-- NFO and local artwork files beside videos, remembered by size and time (nanoseconds since 1970) so new, changed
        -- or removed ones queue details and matching anew.
        CREATE TABLE beside_files (
            source INTEGER NOT NULL,
            path TEXT NOT NULL,
            size INTEGER NOT NULL,
            modified INTEGER NOT NULL,
            PRIMARY KEY (source, path)
        ) STRICT, WITHOUT ROWID;",
    ],
    user: &[
        "CREATE TABLE meta (name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT, WITHOUT ROWID;
        INSERT INTO meta VALUES ('id', lower(hex(randomblob(16))));
        -- AUTOINCREMENT, so that no source gets the id of a removed one, whose files library.db may still hold.
        CREATE TABLE sources (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            root TEXT NOT NULL UNIQUE CHECK (root <> '')
        ) STRICT;
        CREATE TABLE source_folders (
            source INTEGER NOT NULL REFERENCES sources ON DELETE CASCADE,
            path TEXT NOT NULL,
            included INTEGER NOT NULL DEFAULT 1,
            favourite INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (source, path)
        ) STRICT, WITHOUT ROWID;
        -- position in nanoseconds; played is when it was saved, in milliseconds since 1970.
        CREATE TABLE user_state (
            key TEXT PRIMARY KEY,
            position INTEGER NOT NULL DEFAULT 0 CHECK (position >= 0),
            played INTEGER,
            watched INTEGER NOT NULL DEFAULT 0,
            favourite INTEGER NOT NULL DEFAULT 0
        ) STRICT, WITHOUT ROWID;
        CREATE INDEX user_state_in_progress ON user_state (played) WHERE position > 0;
        -- The matches that the user chose, for the fingerprint key of a file or the name key of a show. A file can hold
        -- several episodes: season and number as in its name, with ':' between them.
        CREATE TABLE choices (
            item TEXT NOT NULL,
            episode TEXT NOT NULL,
            key TEXT NOT NULL,
            PRIMARY KEY (item, episode)
        ) STRICT, WITHOUT ROWID;
        CREATE TABLE settings (name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT, WITHOUT ROWID;",
    ],
};
