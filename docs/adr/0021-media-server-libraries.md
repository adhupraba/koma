# ADR-0021: Media servers as library providers

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
The owner wants the full feature set of premium commercial players, which commonly connect to Plex, Emby and Jellyfin (with watch-history/rating sync) and UPnP/DLNA. Media servers provide metadata, artwork, watch state and stream URLs — they are not plain file systems.

## Decision
- Model server content as library items with `origin = server` (no TMDB matching unless the server lacks metadata), played through an HTTP `RandomAccess` (direct play first), with a two-way sync job for progress/watched/rating.
- UPnP/DLNA is treated as a browsable source (file-system-like).
- Server columns (`origin`, sync bookkeeping) and traits are added by a normal migration when phase 2 starts ([ADR-0027](0027-data-lifecycle.md)); nothing is built for them in phase 1. The `koma-servers` crate arrives in phase 2.

## Consequences
- No engine rework when servers arrive; the schema grows through a forward migration.

## Alternatives considered
- Treat servers as file shares and re-match with TMDB: rejected — loses server metadata and watch-state sync.
