# ADR-0006: SQLite for the library database

- **Status:** Proposed
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner (pending)

## Context
Library views need relational queries (shelves, filters, sorting, joins) and full-text search.

## Decision
Use SQLite via `rusqlite` (bundled build), WAL mode, FTS5 for search (enabled in the bundled build: **[Verify]**), versioned migrations in `koma-db`. Settings are stored in SQLite too.

## Consequences
- Mature, fast, single file; easy backup.
- C dependency (accepted under ADR-0002).

## Alternatives considered
- redb + tantivy (pure Rust): rejected — would require our own query layer.
- Plain JSON/TOML files: rejected — no indexing or queries.
