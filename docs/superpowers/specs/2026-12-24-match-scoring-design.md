# Match scoring: design

Status: built on `feat/library-match-score` under the owner's delegation, 2026-12-24. Part of phase 1 step 8. **[Call]** marks a
judgement call. Basis: [design doc §8.3](2026-12-01-koma-design.md#83-matching), the
[file name parser](2026-12-24-file-name-parser-design.md) and the plain title of
[ADR-0062](../../adr/0062-item-keys-and-file-identity.md). Every title below is made up.

## 1. Scope
Pure functions in `koma-library` that compare what a file's name says with the results of a search, and say which result is the
one or that none is clear. The search itself, storing the answer and what Koma shows when it is not sure are not part of it; the
last one is still a question for the owner.

## 2. Interface
```rust
// koma_library::score
pub fn decide(name: &ParsedName, candidates: &[Candidate]) -> Decision  // Accepted(index) or NeedsReview
pub fn score(name: &ParsedName, candidate: &Candidate) -> usize         // 0 to 100
```
`Candidate` holds title, original title, year and `Kind` (film or show). The design doc does not ask for episode counts, so there are
none. An empty list needs review too; the caller can tell the two apart. `score` is public so that a list for review can be sorted.
The candidates must be different films or shows: the same one twice looks like two that are equally good.

## 3. Rules
**Titles.** Both are brought into the plain title of ADR-0062: lower case, composed form, only letters, digits and their marks, and no
accents on Latin, Greek and Cyrillic letters. Only for comparing, and not in the key **[Call]**:
- `&` is "and";
- the Roman numbers `II` to `IX` are digits, except `V`, which like `I` and `X` can be a word or an initial;
- spaces do not count, so `Spinner-Moth` is `Spinnermoth`;
- `Harbour, The` is `The Harbour`;
- a leading "The", "A" or "An" may be missing on one side for a small loss. Articles of other languages count as words, because
  "die" or "le" can be a word of a title elsewhere.

The score is the share of characters that stay when one title is changed into the other (Levenshtein distance), over at most
200 characters. The better of title and original title counts.

**Points lost.** The numbers are constants at the top of `score.rs`, all **[Call]**, to be tuned on real answers in step 9.

| What differs | Points |
|---|---|
| an article on one side only | 2 |
| the years are next to each other | 3 |
| the name or the result has no year | 4 |
| the years are further apart | 40 |
| the digits in the titles | 40 |
| film and show; a name with an episode number is a show | 40 |

**Decision.** The best result is accepted with at least **94** points and **3** more than the next one **[Call]**. A wrong match costs
more than a question, so this is strict:
- the same title without a year is accepted when no other result has that title;
- the same title and year wins over the same title a year earlier or later;
- "Harbour" and "The Harbour" of the same year need review;
- one wrong letter is accepted only from 17 letters on, with the same year.

Whole numbers only, so every system gives the same result.

## 4. Dependencies
`icu_normalizer` and `icu_properties` 2.4.0 (Unicode-3.0, on the list of `deny.toml`) for the composed form, marks and scripts. The
standard library has none of these, and a table of accented letters by hand would not cover ADR-0062. Slint already brings both into
the program (`Cargo.lock`, checked 2026-12-24), so no crate is added to the build.

## 5. Known limits
These need review although a person would see the match:
- titles in another script or language than both titles of the result, such as a transliterated name;
- letters that are no accented form, such as `ø` for `o` or `ß` for `ss`, in short titles;
- numbers as words (`Part Two`), and `I`, `V`, `X` and Roman numbers above nine;
- a country after the title, as in `Tin Comet (US)`, and the year of a later season in a show's name.

Accepted wrongly are two long titles of the same year that differ in one letter, when the right one is not among the results. In
Chinese or Japanese that letter can be a whole word, but titles of 17 characters are rare there.

## 6. Tests
Tables for spellings, points and decisions; property tests (any text, the same score both ways, a parsed film found among other
years, a plain title that stays as it is). No coverage exclusion.
