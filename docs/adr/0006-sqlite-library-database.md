# ADR-0006: SQLite for the library database

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
Library views need relational queries (shelves, filters, sorting, joins) and full-text search.

## Decision
Use SQLite via `rusqlite` (bundled build), WAL mode, FTS5 for search (the bundled build compiles SQLite with `-DSQLITE_ENABLE_FTS5`: `libsqlite3-sys` 0.40.0 `build.rs`, checked 2026-12-01 in the docs review), versioned migrations in `koma-db`. Settings are stored in SQLite too. Files, migrations, backups, integrity checks and recovery: [ADR-0027](0027-data-lifecycle.md).

## Consequences
- Mature, fast, single file; easy backup.
- C dependency (accepted under ADR-0002).

## Alternatives considered
- redb + tantivy (pure Rust): rejected — would require our own query layer.
- Plain JSON/TOML files: rejected — no indexing or queries.
