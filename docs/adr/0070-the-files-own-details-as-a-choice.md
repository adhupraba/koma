# ADR-0070: The file's own details are a choice

- **Status:** Accepted (2026-12-29)
- **Date:** 2026-12-29
- **Proposed by:** Claude · **Approval:** Claude, under the project owner's delegation of 2026-12-28; not a choice the
  owner made
- **Supersedes in part:** [ADR-0063](0063-watch-history-follows-the-content.md) (a choice of the user is always a
  match and is never deleted; a chosen item whose file has other content needs review)
- **Refines:** [ADR-0062](0062-item-keys-and-file-identity.md)

## Context

A wrong match can be taken back ("None" in the match screen), and a title that waits for review can be taken off that
list without a match. What the user wants then is what the name of the file says. That has to last: over the next scan,
over a new `library.db`, and when the file changes. ADR-0063 knows only choices that are matches, and never deletes
one.

## Decision

1. **The choice is stored as the item's own key.** "None" stores, in the `choices` table of `user.db`, the `file:` key
   for the content of each file of the item, or the `name:show:` key for each name of a show. The state of such an item
   is `chosen`, so it is not searched again and not asked about. So `chosen` no longer means that there is a match; an
   item has a match when its key starts with `tmdb:`.
2. **Taking a match back deletes it.** The choices of the old match for these contents go, and what was stored under
   the old key is also stored under the new one (ADR-0063 keeps history with the content). This is the one case in which
   a choice is deleted.
3. **Each version is an item of its own again.** The versions of a matched item were only joined by the match, so each
   one gets the title, year and key of its own file. Details, credits and genres of the match go. A show takes back the
   episodes that were matched to it; episodes that the user matched to another show keep their match.
4. **A kept title with new content stays kept.** There is no match that could be wrong for the new content, so there is
   nothing to ask. An item with a match still goes to review, as in ADR-0063.
5. **A later match replaces the choice**, as any match replaces another.

## Consequences

- Anything that asks whether an item has a match tests the key, not the state.
- A new `library.db` finds the choice again from the content of the files, or from the name of the show.
- The choice of an episode is stored with its season and number. A file renamed to another number is not kept.
- A film in parts is kept as a whole. Until its first part has a fingerprint, it has no key; the choice is stored when
  it gets one.
