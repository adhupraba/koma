# koma-core

Koma's domain types and traits: the vocabulary the other crates share. It has no IO, no threads, no async runtime
and no dependency on another Koma crate ([ADR-0019](../../docs/adr/0019-workspace-and-crate-boundaries.md)). It grows
step by step: each phase 1 step adds the types its consumers need, test-first
([spec](../../docs/superpowers/specs/2026-12-07-koma-core-playback-types-design.md)).

## Public API
- `MediaTime` — a signed time in nanoseconds (`i64`, about ±292 years): `ZERO`, `from_nanos`, `as_nanos`,
  `from_millis` (`None` on overflow), `as_millis` (truncates toward zero), `checked_add`, `checked_sub`,
  `from_ticks(ticks, base)` and `to_ticks(base)`.
- `TimeBase` — a container's time unit `num / den` seconds: `new(num, den)` (`None` unless both are positive),
  `num()`, `den()`.
- `subtitle` — the shared subtitle style setting `TextStyle { size, colour, background }`: `SubtitleSize::{Small,
  Medium, Large}`, `SubtitleColour::{White, Yellow}` and `SubtitleBackground::{Outline, Box}` (all `Copy`, `Hash`);
  default is Medium, White, Outline.
- `SourceId(i64)` — a source's id in `user.db`. `Source { id, name, root }` is a source, `SourceFolder { path, included, favourite }`
  what the user chose for one of its folders; `leaves_out(path)` compares whole names. The `Debug` of both leaves names and paths out.
- `source_state` — what the threads tell the pages about the sources: `SourceState::{Checking, Connected, Empty, Away}`,
  `ScanNow::{No, Runs, Stuck}`, `SourceNow { id, state, scan, hourly }` and `SourcesNow { revision, sources }`, of which
  the one with the higher revision is newer. `RootLook { empty, device }` is what a look at the root of a source finds.
- `Entry { name, kind }` with `EntryKind::{File, Folder, Link, LinkedFolder, Other}` and `MediaSource` (`list_with_stat`, `open`) — the
  blocking source listing and opening contract used by the scanner.
- `StoreError` (`Damaged`, `Failed`), `BesideFile { path, stat }` (its `Debug` leaves the path out), `LibraryStore`
  (`source_folders`, `files`, `beside_files`, `write`) and `LibraryWrite` (`save_file`, `file_gone`, `listed`,
  `add_show`, `add_item`, `add_part`, `film_for_part`, `enqueue_job`, `save_beside`, `forget_beside`,
  `beside_changed`) — the object-safe blocking database contract used by the scanner.
- `ItemKey` ([ADR-0062](../../docs/adr/0062-item-keys-and-file-identity.md)) — the key of an item's state: `movie(id)`, `show(id)`,
  `tmdb_show_id()`, `episode(show, season, episode)`, `unmatched_show(plain_title, year)` (`None` without a title), `file(size, sha256)`, `as_str()` and `stored(text)` back from it. Its
  `Debug` leaves the key out, because it can hold a title. `tmdb()` reads a key of TMDB back as `TmdbId::{Movie, Show,
  Episode}`, and gives `None` for any other key and for one that Koma would not have written.
- `details` — the contracts of enrichment: `DetailsSource` (`hint`: what an NFO file says about the match;
  `details`: the NFO file and the providers joined) with `DetailsRequest`, `Details` and `NfoHint`; `PictureStore`
  (`keep_url`, `keep_file`) with `Picture` and `PictureError::{Unusable, Unavailable, Interrupted}`; and the times of
  [ADR-0071](../../docs/adr/0071-details-and-pictures-kept-for-180-days.md): `REFRESH_DETAILS_AFTER`,
  `KEEP_DETAILS_FOR`, `REFRESH_INCOMPLETE_AFTER` and `CLOCK_TOLERANCE`. Their `Debug` shows no id, address, title or
  content of an NFO file. `koma-metadata` implements `DetailsSource`; `koma-artwork` implements `PictureStore`.
- `jobs` — media probe summary (`HdrKind`, `ProbeInfo`, `FileProbe`, `ProbeError`, `MediaProbe`), title search
  (`SearchKind`, `SearchCandidate`, `SearchError` (also the error of `DetailsSource`), `TitleSearch`), job queue (`JobId`, `JobKind`, `JobTarget`,
  `job_priority`, `Job`, `LONGEST_WAIT`), matcher snapshot (`MatchState`, `MatchItemKind`, `MatchItem`), and the object-safe
  `JobStore` / `JobWrite` contracts (including `playing_item`, `item_key` and `enqueue_matches_for_file`; for enrichment
  `JobKind::Enrich`, `DetailsItem`, `Saved`, `details_item`, `item_metadata`, `folder_is_shared`, `item_is`,
  `save_details` and `count_miss`; `fail_job` checks `expected_attempts`). `ProbeInfo`,
  `SearchCandidate` and `MatchItem` redact titles, keys and `details_json` from `Debug` (ADR-0028).
- `FileStat { size, modified }`, `FileId`, `LibraryFile { id, path, stat, gone, fingerprinted }`, `ItemId` and `ItemKind::{Film, Episode, Other}` — what
  `library.db` stores about files and items.
- `Card` with `CardKind::{Film, Show, Episode, Other}` and `Progress::{Unwatched, InProgress, Watched}` — what the screens show of an item,
  with its artwork keys, wash colour, length, rating and genres; `TitleQuery { kind, progress, genre, favourite, order, limit }` (everything by
  default), `TitleOrder::{Added, Title, Year, Rating, Length}`, `Genre { name, title }`, `SearchHits`, `LibraryCounts` and `ItemFile` — what
  they ask and get. The `Debug` of `Card`, `ItemFile`, `TitleQuery` and `Genre` leaves titles, paths and genres out.
- `ItemMetadata` — what a provider or an NFO file tells about a title: title, year, the ids of `IMDb` and TheTVDB, a release
  or first air date, texts, rating, running time, artwork keys, wash colour, credits and genres; a title or year of `None`
  keeps what the name of the file says. `ItemDetails { id, metadata }` is what a detail page reads, and `Credit { name,
  role, character, photo_hash }` with `CreditRole::{Director, Writer, Music, Editor, Cast}` a person in it. Their `Debug`
  shows no title, id, date, text, hash, name or genre.
- `ItemState { position, watched, favourite }` — what the user did with an item; the default for one nobody has touched.
- `VPath` — a file inside a source: `new(source, path)` (`Err(VPathError)` for an empty path, NUL, a backslash, a
  leading `/`, or an empty, `.` or `..` component), `source()`, `path()`, `is_in(folder)`.
- `Playable` (ADR-0012) — `new(segments, chapters, tracks)` checks them (`Err(PlayableError)`); `segments()`,
  `chapters()`, `tracks()`, `duration()`, `segment_start(i)`, `locate(time) -> Located { segment, file_time }`,
  `playable_time(segment, file_time)`, `chapter_at(time)`.
- `Segment { location, start, end }` (file time), `Chapter { start, title }` (Playable time),
  `Track { id, kind, language, title, default, forced, hearing_impaired, source }` with `TrackId(u32)`,
  `TrackKind::{Video, Audio, Subtitle}` and `TrackSource::{Embedded, Sidecar}` (a stream index per segment, or a file
  of its own); `stream(segment)` gives the container stream, `None` for a sidecar.
- `RandomAccess` — the blocking byte stream FFmpeg reads through: `read_at(offset, buf) -> Result<usize, SourceError>`
  and `size() -> Option<u64>`. Contract: `Ok(0)` only at the end or for an empty `buf`; returns within a bounded time (5 s, ADR-0031) or with
  `SourceError::Interrupted` soon after the stream's `Interrupt` is triggered.
- `Interrupt` — a flag shared by clones: `new()`, `trigger()`, `clear()`, `is_triggered()`.
- `SourceError` — `NotFound`, `PermissionDenied`, `Unavailable`, `TimedOut`, `Interrupted`, `InvalidPath`, `Panicked`,
  `Io(ErrorKind)`, with `From<std::io::Error>` (connection, network, `StaleNetworkFileHandle` and `ResourceBusy` kinds map to `Unavailable`).
- `PixelFormat` — planar YUV layouts (8, 10 and 12 bit; 10/12 bit are little-endian in 16 bits) plus `Other`:
  `bytes_per_sample()`, `plane_rows(plane, height)` and `plane_row_bytes(plane, width)` (subsampled chroma rounds up; `None` from plane 3 and for `Other`).
- `ColourDescription { matrix, range, primaries, transfer, chroma }` — all `Unspecified` by default — with
  `ColourMatrix`, `ColourRange`, `ColourPrimaries`, `ColourTransfer` and `ChromaLocation` (where chroma samples sit).
- `HdrMetadata { mastering, content_light }` (both `None` by default) with `MasteringDisplay` (xy `Chromaticity`
  primaries and white point, min and max luminance in cd/m²) and `ContentLight` (`max_cll`, `max_fall`).
- `ChannelPosition` — one variant per FFmpeg native channel position (ids 0–17, 29–44 and 61–62, named in UpperCamelCase
  with "Centre") plus `Unknown`. Names only; the FFmpeg ids live in the wrapper crate.
- `Command`, `PlayerState`, `PlayerEvent` and `PlaybackError` — what the player is asked and what it reports; every time is Playable time.
  Subtitles have `Command::SetSubtitleDelay` (positive shows them later) and `SetSubtitleStyle(TextStyle)`,
  `PlayerEvent::Tracks` names the subtitle track too, and `PlayerEvent::Subtitles` asks for one redraw: the subtitles
  to show have changed, also while paused.
  `Speed::new(thousandths)` takes 250 to 2,000. `gain(volume, boost)` turns two percentages into the factor for the samples, at most 4.0.
- `fakes::{MemoryRandomAccess, MemorySource, FakeProbe, FakeSearch, FakeDetails, FakePictures}` (feature `fakes`;
  always built for this crate's tests) — bytes, directory trees, probe results, title search answers, details and
  pictures in memory: `MemoryRandomAccess::{new, with_max_read, failing_at}`,
  `MemorySource::{new, with_dir, with_dir_error, with_file}`, `FakeProbe::{new, with_probe, with_error}`,
  `FakeSearch::{new, with_results, with_error}`,
  `FakeDetails::{new, with_details, with_hint, with_error, requests, hints_asked}` (`SeenRequest`; a request that asks
  no provider is answered by what was set for no id and fails only when interrupted) and
  `FakePictures::{new, with_url_error, with_file_error, asked}` (`AskedPicture`; keys as in the real store).
- `redact` ([ADR-0028](../../docs/adr/0028-diagnostics-without-telemetry.md)) — personal data as a log may show it:
  `Redacted::{path, file, title, text}` prints `<kind>#<short hash>[.<extension>]`, with an extension only when it is
  one of `LOGGED_EXTENSIONS`; `short_hash(input)` is the first 8 hexadecimal characters of SHA-256.
- `hw` ([ADR-0049](../../docs/adr/0049-unforgeable-hardware-tokens-in-core.md)) — unforgeable capability tokens
  and zero-copy hardware surface descriptors shared between `koma-render` and `koma-ffmpeg`:
  `SemiPlanarFormat` (`Nv12`, `P010` with `bit_depth`, `bytes_per_component`, `chroma_dimensions`),
  `CropRect` (`full`, `fits_in`), `SurfaceId { pool_id, handle }`, `VulkanQueueFamily`,
  `VulkanDevice` / `VulkanDeviceParts` (`pub unsafe fn new`), `VulkanLockedFrame`, `VulkanCommit`,
  `VulkanSurface<'a>` (`pub unsafe fn new`, `with_locked`), Unix `DmaBufLayer<'a>` / `DmaBufSurface<'a>`,
  and `HwSurface<'a>`.

## Invariants
- Tick conversions compute in `i128` and round to the nearest value with halves away from zero, as FFmpeg's
  `av_rescale_q` (`AV_ROUND_NEAR_INF`); a result that does not fit in `i64` is `None`, never a wrapped value.
- A `VPath` cannot climb out of its source by `..` or by `\` as a Windows separator; each source still joins the
  components safely for its own system (ADR-0026).
- A `Playable` always has at least one segment with `0 <= start < end`, a duration that fits in `MediaTime`,
  chapters strictly increasing inside `[0, duration)`, unique track ids, one stream entry per segment for each
  embedded track, and a sidecar track only when there is one segment.
  `locate` clamps to `[0, duration]`; a time on a boundary belongs to the segment that starts there.
- Error messages carry no paths or other user data (ADR-0028).
- Zero `unsafe` operations, no IO, no unguarded panics in non-test code: `unsafe` appears only on the seal
  constructors `hw::VulkanDevice::new` and `hw::VulkanSurface::new` ([ADR-0049](../../docs/adr/0049-unforgeable-hardware-tokens-in-core.md)).

## How to test
`cargo test -p koma-core`: unit tests in each module, property tests in `tests/properties.rs`. Other crates' tests
use the fakes with `koma-core = { path = "../koma-core", features = ["fakes"] }` under `[dev-dependencies]`.
