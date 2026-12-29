# ADR-0073: Keep user history until the user removes it

- **Status:** Accepted (2026-12-29)
- **Date:** 2026-12-29
- **Proposed by:** Claude · **Approval:** Claude, under the project owner's delegation of 2026-12-28; not a choice the
  owner made
- **Supersedes in part:** [ADR-0027](0027-data-lifecycle.md) (the 30-day limit for user state of missing items) and
  [ADR-0063](0063-watch-history-follows-the-content.md) (the two **[Call]** points that waited for fingerprints and
  unmatched items before deleting state)
- **Refines:** [ADR-0062](0062-item-keys-and-file-identity.md) (item keys and file identity)
- **Related:** [step 11 plan for pull request 7](../superpowers/plans/2026-12-29-phase1-step11-7-sources-and-scans.md)
  (D1–D3)

## Context

[ADR-0027](0027-data-lifecycle.md) said that user state of a missing file stays for 30 days. Only a source root that is
completely empty counts as unavailable during a scan. When a drive is mounted **inside** a source folder (for example
`Media/Archive`), unplugging that drive leaves an empty subfolder inside a non-empty root, so the scanner marks those
files as missing rather than unavailable. After 30 days, `Databases::clean_up` would silently delete their watch
history, favourites and positions.

`old_keys` also has a second purpose beyond tracking the 30-day expiry: when an unmatched file's content changes to
content the library already knew, `set_content_key` checks `old_keys` so it does not copy the old state on top of the
known content's state.

Finally, `clean_up` ran in a single transaction with several statements per file. Removing a large source would hold
`library.db` locked for a long time, and quitting midway would roll back all progress.

## Decision

- **Koma never deletes by itself what the user made**: positions, watched marks, favourites and manual choices in
  `user.db` stay until the user removes them. A command to delete history belongs to pull request 20 (Settings).
- **`clean_up` deletes only rebuildable rows in `library.db`**: files belonging to removed sources, files missing for
  more than 30 days (provided every configured source has been listed completely since then), and items with no files or
  episodes left.
- **`old_keys` is no longer pruned**, so a kept user state from a retired content key cannot mix with a different file
  that later acquires that content.
- **`clean_up` works in steps of at most 200 files**, each in its own transaction, returning whether more work remains,
  so callers can stop between steps. Removed sources are still hidden immediately by visibility queries.
- **Estimated size (not measured):** a row of `user_state` holds a key of up to about 85 bytes and four small numbers
  (about 100 bytes), so 50,000 orphaned watched files take roughly 5 MB. `old_keys` holds up to two rows of similar
  size per file (roughly 10 MB for 50,000 in the rebuildable file). Pull request 7h measures Continue watching with
  50,000 kept positions.

## Consequences

- Unplugging a drive mounted inside a source or leaving a file missing for months never loses watch history, marks,
  favourites or manual choices.
- A file that returns after 30 days gets a new row in `library.db` and loses its "added" date, but finds its user state
  again through its stable key: after fingerprinting for unmatched files, after matching for matched titles, and through
  `choices` (immediately for shows, and after fingerprinting for films, episodes and other videos) for titles the user
  chose.
- **Known limit of `copy_state`:** matching copies state from the content key to the match key rather than moving it,
  and "watched" wins over "not watched". If the user watched a film before matching and unmarked it afterward, the old
  watched mark under the content key remains and comes back if the file returns as a new row (the same behaviour as
  after rebuilding `library.db`). Moving instead of copying would risk losing state on rollback.
- Until pull request 20 adds a history-removal command, deleting Koma's data folder removes stored history.

## Alternatives considered

- **Keep the 30-day deletion of `user_state`:** risks silent data loss for drives mounted inside a source and saves
  only a few megabytes for tens of thousands of orphans. Rejected.
- **Move state instead of copying during matching:** a rollback of `library.db` after committing `user.db` would lose
  user state. Rejected.
- **Delete everything in one transaction:** holds the library write lock too long when removing large sources. Rejected.
