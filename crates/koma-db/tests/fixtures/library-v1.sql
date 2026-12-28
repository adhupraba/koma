CREATE TABLE meta (name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT, WITHOUT ROWID;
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
        END;
-- Synthetic rows, as version 1 of Koma could have written them. Durations are in nanoseconds.
INSERT INTO items (id, kind, key, title, sort_title, year, added, runtime_secs, state) VALUES
    (1, 'film', 'file:1001:aa', 'Glass Harbour', 'glass harbour', 1994, 1000, 6000, 'found'),
    (2, 'film', 'file:1002:bb', 'Paper Tide', 'paper tide', 2001, 2000, 6000, 'none'),
    (3, 'film', 'file:1004:dd', 'Salt Orchard', 'salt orchard', 2002, 3000, 5400, 'found'),
    (4, 'film', 'file:1006:ff', 'Copper Signal', 'copper signal', 2003, 4000, NULL, 'none'),
    (5, 'other', 'file:1007:ab', 'clip', 'clip', NULL, 5000, NULL, 'none');
INSERT INTO items (id, kind, key, title, sort_title, year, added, runtime_secs, state, overview, rating_tenths,
    backdrop_hash) VALUES
    (6, 'show', 'name:static bloom', 'Static Bloom', 'static bloom', 2010, 6000, 1500, 'found', 'A synthetic show.',
    81, 'backdrop_show');
INSERT INTO items (id, kind, key, title, sort_title, show, season, episode, added) VALUES
    (7, 'episode', 'file:1008:cd', 'Part 1', 'part 1', 6, 1, 1, 6000),
    (8, 'episode', 'file:1009:ef', 'Part 2', 'part 2', 6, 0, 1, 6000);
INSERT INTO files (id, source, path, size, modified, gone, duration) VALUES
    (1, 1, 'Glass Harbour (1994).mkv', 1001, 0, NULL, 6200000000000),
    (2, 1, 'Paper Tide/cd1.mkv', 1002, 0, NULL, 3000000000000),
    (3, 1, 'Paper Tide/cd2.mkv', 1003, 0, NULL, 2500000000000),
    (4, 1, 'Salt Orchard/cd1.mkv', 1004, 0, NULL, 3100000000000),
    (5, 1, 'Salt Orchard/cd2.mkv', 1005, 0, NULL, NULL),
    (6, 1, 'Copper Signal.mkv', 1006, 0, NULL, NULL),
    (7, 1, 'clip.mp4', 1007, 0, NULL, 42000000000),
    (8, 1, 'Static Bloom/S01E01.mkv', 1008, 0, NULL, 1400000000000),
    (9, 1, 'Static Bloom/S00E01.mkv', 1009, 0, NULL, 900000000000),
    (10, 1, 'Glass Harbour copy.mkv', 1010, 0, 1000, 100000000000);
INSERT INTO item_files (item, file, version, part) VALUES
    (1, 1, 1, 1), (1, 10, 2, 1), (2, 2, 1, 1), (2, 3, 1, 2), (3, 4, 1, 1), (3, 5, 1, 2), (4, 6, 1, 1),
    (5, 7, 1, 1), (7, 8, 1, 1), (8, 9, 1, 1);
INSERT INTO item_genres (item, genre) VALUES (1, 'Drama'), (1, 'Mystery'), (2, 'Drama'), (6, 'Animation');
PRAGMA application_id = 1265593676;
PRAGMA user_version = 1;
