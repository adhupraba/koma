# Match scoring: design

Status: built on `feat/library-match-score` under the owner's delegation, 2026-12-24. Part of phase 1 step 8. **[Call]** marks a
judgement call. Basis: [design doc §8.3](2026-12-01-koma-design.md#83-matching), the
[file name parser](2026-12-24-file-name-parser-design.md) and the plain title of
[ADR-0062](../../adr/0062-item-keys-and-file-identity.md). Every title below is made up.

## 1. Scope
Pure functions in `koma-library` that compare what a file's name says with the results of a search, and say which result is the
one or that none is clear. The search itself, storing the answer and what Koma shows when it is not sure are not part of it. The
owner answered the last one on 2026-12-24: Koma does not guess and lists the title for review ([UI spec §2.4](../../design/ui-spec.md#24-library-from---manage-library-or-the-library-tile)).

## 2. Interface
```rust
// koma_library::score
pub fn decide(name: &ParsedName, candidates: &[Candidate]) -> Decision  // Accepted(index) or NeedsReview
pub fn score(name: &ParsedName, candidate: &Candidate) -> usize         // 0 to 100
```
`Candidate` holds title, original title, year and `Kind` (film or show). The design doc does not ask for episode counts, so there are
none. An empty list needs review too; the caller can tell the two apart.

The caller has three duties:
- leave out bonus files (`ParsedName::extra`): a trailer has the title of its film and would be accepted as the film;
- give each film or show once: the same one twice looks like two that are equally good;
- give all results of the search, or ask for more pages: a second film with the same title in a cut-off list is not seen.

## 3. Rules
**Titles.** Both are brought into the plain title of ADR-0062: lower case, composed form, only letters, digits and their marks, and no
accents on Latin, Greek and Cyrillic letters. Only for comparing, and not in the key **[Call]**:
- `&` is "and";
- the Roman numbers `II`, `III`, `IV`, `VII`, `VIII` and `IX` are digits; `I`, `V`, `VI` and `X` can be a word, a name or an initial;
- spaces do not count, so `Spinner-Moth` is `Spinnermoth`, but the numbers must be the same one by one: `9-11` is not `911`;
- `Harbour, The` is `The Harbour`;
- a leading "The" may be missing on one side for a small loss. "A" and "An" may not: they can be a letter or a part of the name, as in
  `A.I.`, `A-10` and `A-Team`. Articles of other languages count as words too, because "die" or "le" can be a word of a title
  elsewhere.

Titles that are equal after this start at 100 points, all others score 0: a wrong match is worse than a question, so no spelling
mistake is forgiven. The better of title and original title counts.

**Points lost.** The numbers are constants at the top of `score.rs`, all **[Call]**, to be tuned on real answers in step 9.

| What differs | Points |
|---|---|
| "The" on one side only | 2 |
| the years are next to each other | 3 |
| the name or the result has no year | 4 |
| the years are further apart | 40 |
| film and show; a name with an episode number is a show | 40 |

**Decision.** The best result is accepted with at least **94** points and **3** more than the next one **[Call]**:
- the same title without a year is accepted when no other result has that title;
- the same title and year wins over the same title a year earlier or later;
- "Harbour" and "The Harbour" of the same year need review when both are in the results.

Whole numbers only, so every system gives the same result.

## 4. Dependencies
`icu_normalizer` and `icu_properties` 2.4.0 (Unicode-3.0, on the list of `deny.toml`) for the composed form, marks and scripts. The
standard library has none of these, and a table of accented letters by hand would not cover ADR-0062. Slint already brings both into
the program (`Cargo.lock`, checked 2026-12-24), so no crate is added to the build.

## 5. Known limits
**Sent to review** although a person would see the match:
- any spelling mistake, and a subtitle that only one side has;
- titles in another script or language than both titles of the result, such as a transliterated name;
- letters that are no accented form, such as `ø` for `o` or `ß` for `ss`;
- numbers as words (`Part Two` for `Part 2`), `I`, `V`, `VI`, `X` and Roman numbers above nine for digits, and `07` for `7`;
- digits in another form or script (`²`, the full-width `２`, the Hindi `२`) for `2`;
- another article (`A Moth` for `The Moth`), and a missing one other than "The" (`Harbour` for `A Harbour`);
- a country after the title, as in `Tin Comet (US)`, and the year of a later season in a show's name.

**Taken for equal**, with 100 points, although they could be two titles:
- those that only signs tell apart (`Harbour?` and `Harbour!`), only spaces (`An Other Moth` and `Another Moth`) or only accents in
  Latin, Greek and Cyrillic (`Résumé` and `Resume`);
- a Roman number and its digits (`Harbour II` and `Harbour 2`), and `&` and "and".

If both are in the results with the same year, they need review. One is accepted wrongly only when the right one is missing from
the results.

## 6. Tests
Tables for spellings, points and decisions; property tests (any text, the same score both ways, a parsed film found among other
years, titles with different numbers never accepted, a plain title that stays as it is). No coverage exclusion.
