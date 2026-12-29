# ADR-0063: Watch history follows the content and stays with removed sources

- **Status:** Accepted; superseded in part by [ADR-0070](0070-the-files-own-details-as-a-choice.md) (2026-12-29) and
  [ADR-0073](0073-keep-user-history-until-removed.md) (2026-12-29)
- **Date:** 2026-12-24
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-24, for the two numbered points; the points marked **[Call]** are Claude's
- **Refines:** [ADR-0062](0062-item-keys-and-file-identity.md) (item keys and file identity) and [ADR-0027](0027-data-lifecycle.md) (data lifecycle)
- **Related:** [ADR-0026](0026-security-model.md), [tables of library.db](../superpowers/specs/2026-12-24-library-db-tables-design.md)

## Context
Building the tables of `library.db` raised cases that ADR-0027 and ADR-0062 leave open: a source that the user removes, a file name that
now holds another film, and state that would be deleted although its file is there but not recognised yet. A match that the
user chose by hand also has to survive a rebuilt `library.db`, because no scan can find it again.

## Decision
**Approved by the owner:**
1. **Removing a source keeps its watch history without a limit.** Adding the source again restores it. The 30 days of ADR-0027 are for
   files that go missing from a source, not for a source that the user takes out.
2. **Watched state follows the content of a file, not its name.** ADR-0062 copies the state of an unmatched file to its new content. That is
   not done when the library already knows the new content: it has a state of its own. So when two files
   without a match, or with matches that the user chose, exchange names, the history goes with the content.

**Claude's calls:**
- **[Call]** A match that the user chose belongs to the content too. When a chosen file gets other content, it leaves the chosen film and needs
  review, and the choice is not saved for the new content. In a film in several parts the first part decides. This differs from what the owner approved
  for ADR-0062, that a better copy in the place of a film resumes where the old one stopped: that holds at once for a match that Koma found, but
  after a chosen match only when the new file is matched to the film again. Koma cannot tell a better copy from another film under the same name.
- **[Call]** Nothing is deleted while a file that the library takes in has no fingerprint yet: it may be the missing one.
- **[Call]** The state of a `tmdb:` key also stays while any film, show or episode has no match, because that may be a new copy of the title.
  A video that is neither counts only when it needs review.
- **[Call]** `user.db` gets a table `choices`: the fingerprint key of a file, or the name key of a show, with the episode number in the
  name and the key of the match that the user chose. Only choices of the user are stored, never a match that Koma found. They are not deleted.

## Consequences
- `user.db` keeps some rows for titles that are not in the library any more. The [privacy page](../privacy.md) says so.
- A better copy of a film that takes the place of a file with a chosen match has to be matched again. The state of the film waits under
  its key until then.
- A file without a match that gets content Koma does not know keeps its history (ADR-0062): there the state follows the name. That is right for an
  edited or better copy. But if you put a different film under the old name, it shows as watched, or resumes, like the old one.
- A match that Koma found stays with the file name when the content changes. If two such files exchange names, each name keeps its film and
  its history, so both are wrong until the matches are corrected.
- If a file changes before its first fingerprint is known, Koma cannot see that, and a choice made before counts for the new content.
- One file that cannot be read for its fingerprint keeps everything that is missing. That costs a few rows, not history.

## Alternatives considered
- **Deleting the history of a removed source after 30 days:** taking a folder out for a while would lose it. The owner decided to keep it.
- **State that follows the name:** renumbering the episodes of a show would mix up what was watched. The owner decided for the content.
- **Keeping a chosen match when the content changes:** another film under the old name would be shown and remembered as the chosen one. Rejected.
- **Choices in `library.db`:** lost with every rebuild. Rejected.
