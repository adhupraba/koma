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
become spaces only when the title has no space, so `Dr. Example` stays as it is.

**Tags** come from one table. *Strong* ones (`1080p`, `BluRay`, `x265`) end a title wherever they stand. *Weak* ones
could be words of a title (`Extended`, `Web`, `HDR`) and count only after the title, in brackets, or directly before a
strong one.

**Year.** The first year that opens a bracket; otherwise the last year before the first strong tag or episode number.
The first word is never the year, so `1984.1080p.mkv` is called 1984. **[Call]** Numbers above 2039 belong to the title.

**Episodes**
| Form | Read as |
|---|---|
| `S01E02`, `S01.E02`, `S1 - 02`, `1x02`, `Season 1 Episode 2` | season and episode |
| `S01E01E02`, `S01E01-E03`, `1x01x02`, `S01E01-02` | several episodes; without an `E` only the next number counts, because `S01E01-24 Hours` starts a title **[Call]** |
| `E05`, `Episode 5`, `Show - 012 [1080p]`, `05v2` | season from the folder, else an absolute number; not when a year follows (`Some Saga Episode 4 (1977)` is a film) **[Call]** |
| `05 - Title` | only inside a season folder |

**Parts.** `CD1` and `Disc 1` anywhere; `Part 1` and `pt1` only after the year or tags, since `Some Film Part 2` is
usually a title **[Call]**. A folder `CD1` counts too.

**Extras.** The file lies directly in a folder such as `Extras`, `Featurettes`, `Trailers` or `Sample`; is called
`sample` or `trailer`; starts with `sample-`; or ends with such a word after a hyphen, the year or tags. The word directly
after an episode number is that episode's title. Folders further up do not count, as a show may be called Extras **[Call]**.
An extra takes nothing from its folders.

**Folders** (the nearest four)
- An episode without a title takes the nearest folder title, and the season from the nearest season folder
  (`Season 1`, `S01`, `Some Series S01 1080p`, `Specials` = 0).
- A file with neither year nor episode takes title, year and episode from a folder that clearly names them: a year in
  brackets or before a tag, or an episode number. This reads `Some Film (1994)/sf-1080p.mkv` **[Call]**.
- A folder with the same title adds a missing year. Folders with the same title, or none, add missing tags.
- The file's own name always wins.

**Limits.** At most 1,024 bytes of each name are read; every loop runs over the words of the name.

## 4. Known limits
Dates as episode numbers, title ids such as `[tmdbid-1]`, Roman part numbers, season words in other languages, and
`Show 05.mkv` outside a season folder (it could be a sequel) are not read. A film named like `10x10` is taken for an
episode. An episode directly in the source's top folder, such as `Shows/S01E01.mkv`, gets that folder's name as its title. In
an episode name without other tags before it, a last word like `Web` right before `1080p` is read as the source.

## 5. Tests
Tables of made-up names for every rule, each folder rule and each table row; property tests (no panic, a title for every
file name, ordered episodes, values in range, names built from parts read back); the fuzz target `file_name`.
No dependency is added, and no coverage exclusion.
