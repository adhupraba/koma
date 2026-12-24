# ADR-0062: Item keys and file identity

- **Status:** Proposed
- **Date:** 2026-12-24
- **Proposed by:** Claude · **Approval:** open
- **Refines:** [ADR-0027](0027-data-lifecycle.md) (stable identity for user state)
- **Related:** [ADR-0012](0012-segment-based-playable-model.md), [ADR-0021](0021-media-server-libraries.md),
  [ADR-0028](0028-diagnostics-without-telemetry.md)

## Context
[ADR-0027](0027-data-lifecycle.md) stores what the user did with a title under a stable key and lists the keys of films,
episodes, server items and unmatched files. Building the database needs more than it says:

- a show can be a favourite, but has no key, matched or not;
- the fingerprint has no exact form, and a different reading of it later would lose the history of every unmatched file;
- it is not said how the state follows a file whose key changes, without a transaction across the two files;
- a `library.db` can end up beside a `user.db` that it was not made with. The sources are defined in `user.db`, so the
  numbers of the sources in that `library.db` would then mean other folders.

## Decision
Every point is a **[Call]**.

**Keys.** These are added to the list of ADR-0027:

| Item | Key |
|---|---|
| Show with a match | `tmdb:show:<id>` |
| Show without a match | `name:show:<plain title>:<year>`, the year empty when it is not known |
| File without a match | `file:<size in bytes>:<hash>`, the content fingerprint of ADR-0027 |

- The **plain title** is in lower case, without accents, and has only letters and digits with single spaces between
  the words, so it holds no `:`. Once a released Koma has stored such keys, its rules only change with a migration.
- The **hash** is SHA-256 in lower-case hexadecimal, over the first 64 KiB of the file followed by its last 64 KiB. A file of at
  most 128 KiB is hashed whole. An empty file has no fingerprint.
- Two files with the same fingerprint count as the same content and share their state.
- A key never appears in a log or an error message: it can hold a title (ADR-0028).

**When a key changes** (a match is found, Fix match), the state moves in two steps: `user.db` first gets the state under the new
key, then `library.db` gets the key. Doing it twice has the same result, so after a crash in between it is done again. If both keys have state, watched and favourite win
over not, and the position that was saved last wins.

**Files.**
- A file with a known fingerprint at a new path, whose old path is gone, was moved: it keeps its row and is not probed again.
- A file without a match whose content changes at the same path keeps its history: its state moves to the new
  fingerprint.
- The 30 days of ADR-0027 for the state of a missing item only end when every source that is included in the library
  has been listed completely since the item went missing. An unplugged drive or a rebuilt `library.db` deletes nothing.

**Pairing.** `user.db` holds a random id, and `library.db` the id of the `user.db` it was made with. If they differ,
`library.db` is deleted and rebuilt. A `user.db` that is restored from a backup gets a new id, because sources may have been added since the backup.

## Not decided here
These wait for the owner; none of the above depends on the answers:
- where a film or show without a match is shown. The key of an unmatched show is only used if there is such an item;
- what Koma does when it is not sure about a match;
- which marks besides watched, favourite and position a title can have.

The key of an unmatched film in several parts (ADR-0012) is settled with the tables for items.

## Consequences
- Unmatched shows with the same title and year share their state, and renaming the folder of such a show can lose its favourite
  mark. Its episodes have fingerprints and keep theirs.
- Files that differ only in the middle, with the same size and the same first and last 64 KiB, are taken for copies.
- Restoring a backup costs a full scan.
- `koma-db` implements the pairing now. The keys, the fingerprint and the moves come with the tables of step 8.

## Alternatives considered
- **A random id for each unmatched show, kept in `library.db`:** lost with every rebuild of that file. Rejected.
- **The path as the key of an unmatched file:** a renamed or moved file would lose its history. Rejected.
- **A hash of the whole file:** exact, but reads tens of gigabytes for each film, over the network for a share. Rejected.
- **A fast hash that is not cryptographic:** no gain, because reading 128 KiB takes longer than hashing it. Rejected.
