# File name parser: design

Status: built on `feat/library-name-parser` under the owner's delegation, 2026-12-24. Part 8-2 of phase 1 step 8. **[Call]** marks a judgement
call. Basis: [design doc §8.2](2026-12-01-koma-design.md#82-filename-parser),
[ADR-0026](../../adr/0026-security-model.md), [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md) and the name
shapes in [sample media](../../testing/sample-media.md). Every name below is made up.

## 1. Scope
The first module of the new crate `koma-library`: one pure function that turns a file's path into what the path says
about it. No files are read. The scanner, the matcher, the database and where an unmatched film is shown are not part
of it; the parser reports what it read and decides none of those.

## 2. Interface
```rust
pub fn parse(path: &str) -> ParsedName   // koma_library::name
```
`path` is relative to the source, with `/` between folders and with the file's extension.

| Field | Meaning |
|---|---|
| `title` | film or show; empty only when the path names nothing |
| `year` | 1888 to 2039 |
| `episodes` | season (none for absolute numbers), first and last episode |
| `episode_title` | the text after the episode number |
| `part` | 1 to 9 of a film split over files (`CD1`) |
| `extra` | a sample, trailer or other bonus file |
| `tags` | resolution, source, video codec, bit depth, audio codec, edition, release group |
| `crc` | the checksum in `[1A2B3C4D]` |

**[Call]** The types stay in `koma-library` until another crate needs them. Audio channels, HDR and words such as
`REPACK` are recognised, so they end a title, but not reported: probing the file gives the real values.

## 3. Rules
**Words.** A name is split at spaces, `.`, `_`, `-`, `,` and brackets. Titles are cut from the original text: dots
become spaces only when the title has no space, so `Dr. Example` stays as it is. A round bracket at the start belongs to
the title (`(700) Moths of Winter`), and a square one only when a strong tag follows, or a year with a strong tag or
nothing after it (`[Moth].2007.1080p`) **[Call]**.

**Tags** come from one table. *Strong* ones (`1080p`, `BluRay`, `x265`) end a title wherever they stand. *Weak* ones
could be words of a title (`Extended`, `Web`, `HDR`) and count only after the title, in brackets, or directly before a
strong one.

**Year.** The first year that opens a bracket; otherwise the last year before the tags. Years after an episode number
are not the show's. The year right before `Remastered`, in the same bracket if it is in one, counts only when there is no other. The first word is never the year,
so `1985.1080p.mkv` is called 1985. **[Call]** Numbers above 2039 belong to the title.

**Episodes**
| Form | Read as |
|---|---|
| `S01E02`, `S01.E02`, `S1 - 02`, `1x02`, `Season 1 Episode 2` | season and episode; a title may follow, but `S01 - 2005` and `S01 - 10 bit` are none; `12x34 (2012)` is a film outside a season folder |
| `S01E01E02`, `S01E01-E03`, `S01E01-E02-E03`, `1x01x02`, `1x01-1x02`, `S01E01-02` | several episodes; without an `E` only the next number counts, because `S01E01-24 Moths` starts a title **[Call]** |
| `E05`, `Episode 5`, `Show - 012 [1080p]`, `05v2` | season from the folder, else an absolute number; not when a year follows (`Some Saga Episode 4 (1979)` is a film) **[Call]** |
| `05 - Title`, `Show 05`, `Show 05 - Title` | only inside a season folder, also below its `Disc 1`; a number at the start wins over the form above, unless the file starts with the show's title (`77/Season 1/77 - 05.mkv`) |

**Parts.** `CD1` and `Disc 1` anywhere; `Part 1` and `pt1` only after the year or tags, since `Some Film Part 2` is
usually a title **[Call]**. A folder `CD1` counts too, but not for
episodes, where it is a disc of the season.

**Extras.** The file lies directly in a folder such as `Extras`, `Featurettes`, `Trailers` or `Sample`; is called
`sample` or `trailer`; starts with `sample-`; or ends with such a word after a hyphen, the year or tags. The word directly
after an episode number is that episode's title, and `Long-Interview`, with hyphens between all words, is a title. Folders further up do not count, as a show may be called Extras **[Call]**.
An extra takes nothing from its folders.

**Folders** (the nearest four)
- An episode without a title takes the nearest folder title, and the season from the nearest season folder
  (`Season 1`, `S01`, `Some Series S01 1080p`, `Specials` = 0).
- A file with neither year nor episode, and a title of one word at most, takes title, year and episode from a folder that
  clearly names them: a year in brackets or before a tag, or an episode number. This reads
  `Some Film (1994)/sf-1080p.mkv`; a longer title such as `Watched (2024)/Glass Harbour.mkv` stays **[Call]**. A show
  above a season folder is never taken for a film.
- `Some Film (1994)/Some Film - Uncut.mkv` is a version of that film: only weak tags or a part follow the folder's title,
  or stand alone.
- The folder of a single episode has the better title when the file has the same number
  (`Glass.Harbour.S01E03-GROUP/gh.s01e03.mkv`).
- A folder with the same title adds a missing year. Folders with the same title, or none, add missing tags.
- Otherwise the file's own name wins.

**Limits.** At most 1,024 bytes of each name are read; every loop runs over the words of the name.

## 4. Known limits
Not read:
- dates as episode numbers, Roman part numbers and season words in other languages;
- title ids such as `[tmdbid-1]`: known, so they are no release group, but not reported;
- `Show 05.mkv` outside a season folder (it could be a sequel), and one digit as in `Show 5.mkv` inside one.

Read wrongly:
- a film with a word like `12x34` in its name is an episode, unless the name starts with it and the year follows;
- an episode directly in the source's top folder, such as `Shows/S01E01.mkv`, gets that folder's name as its title;
- a file with a title of one word in a folder that is no film but looks like one, as in `Watched (2024)/Harbour.mkv`, gets
  the folder's title and year. The path alone cannot tell it from `Some Film (1994)/sf.mkv`;
- a short file name of several words, as in `Some Film (1994)/grp.sf.mkv`, keeps its own title and gets no year;
- a year alone after a release group, as in `[Group] 1985.mkv`, takes the group for the title, and a group in round
  brackets at the start becomes part of the title;
- in a season folder, a show that starts with a number, as in `77 - 05.mkv`, is episode 77 when no folder has its title;
- a last word like `Web` right before `1080p` is read as the source, not as part of the title;
- a title that holds a strong tag, as in `The 8-Bit Harbour (2021)`, is cut before it;
- `1. Glass Harbour (1994)` keeps the `1.` in its title, `[Group] Tin Comet S2 05` is no episode, and `S01E01+E02` is read
  as a film title.
- a sequel without a year in the first film's folder, as in `Some Film (1994)/Some Film Part 2.mkv`, is part 2 of that film;
- a count after the season in a folder name, as in `Some Series S01 - 12 Episodes`, is taken as episode 12 by files without
  a number of their own;
- in a season folder `Show 05 - 24.mkv` is episode 24 of `Show 05`;
- `[Moth] (2007).mkv` keeps its whole name as the title, and `S01E01 E10 Moths.mkv` is read as episodes 1 to 10.

## 5. Tests
Tables of made-up names for every rule, each folder rule and each table row; property tests (no panic, a title for every
file name, ordered episodes, values in range, names built from parts read back); the fuzz target `file_name`.
No dependency is added, and no coverage exclusion.
