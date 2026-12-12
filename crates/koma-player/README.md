# koma-player

Koma's playback engine ([ADR-0012](../../docs/adr/0012-segment-based-playable-model.md), [ADR-0031](../../docs/adr/0031-concurrency-and-lifecycle.md),
[step 4 design](../../docs/superpowers/specs/2026-12-12-koma-player-step4-design.md)): it opens, plays, pauses and seeks, and names the picture to
show. It is being built in phase 1 step 4b; the engine itself follows.

## Public API
- `playable(&[(VPath, MediaInfo)]) -> Result<Playable, PlayableError>` — one film from its files, played one after another. Each file plays whole: from its
  start time (a negative one counts as 0) for the length it claims, else for its longest stream, else for a day. Video, sound and subtitles
  give tracks, numbered from 0 in the order of the first file's streams; attached pictures and other streams give none. The n-th track of a kind in a later
  file continues the n-th of the first, or that part lacks the track.

## Invariants
- The length a file claims can be wrong, so it only fills the timeline: the last file plays to the end of its data.
- Chapters are sorted and moved into Playable time. One that starts before the file's first picture starts with it, because many files begin a little after
  zero while their first chapter starts at zero. One at or after the end is left out, and of two at the same time the first listed counts.
- No time a file claims can overflow: sums stop at the last `MediaTime`, and `Playable::new` refuses what is then too long or empty.

## Testing
`cargo test -p koma-player`, with the library path from `cargo xtask ffmpeg env`. The clips are those of `koma-ffmpeg`
([sample media](../../docs/testing/sample-media.md)).
