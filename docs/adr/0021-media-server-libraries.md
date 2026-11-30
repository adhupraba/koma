# ADR-0021: Media servers as library providers

- **Status:** Proposed
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner (pending)

## Context
The owner wants the full feature set of premium commercial players, which commonly connect to Plex, Emby and Jellyfin (with watch-history/rating sync) and UPnP/DLNA. Media servers provide metadata, artwork, watch state and stream URLs — they are not plain file systems.

## Decision
- Model server content as library items with `origin = server` (no TMDB matching unless the server lacks metadata), played through an HTTP `RandomAccess` (direct play first), with a two-way sync job for progress/watched/rating.
- UPnP/DLNA is treated as a browsable source (file-system-like).
- Core traits and DB columns (`origin`, sync bookkeeping) exist from phase 1; the `koma-servers` crate arrives in phase 2.

## Consequences
- No schema or engine rework when servers arrive.

## Alternatives considered
- Treat servers as file shares and re-match with TMDB: rejected — loses server metadata and watch-state sync.
