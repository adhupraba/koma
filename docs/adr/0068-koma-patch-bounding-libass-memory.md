# ADR-0068: A patch of Koma's own bounds the memory libass takes

- **Status:** Proposed
- **Date:** 2026-12-28
- **Proposed by:** Claude · **Approval:** pending
- **Refines:** [ADR-0052](0052-subtitles-rendered-through-libass.md)
- **Related:** [ADR-0026](0026-security-model.md), [`koma-subs`](../../crates/koma-subs/README.md), [V-121](../verify-register.md)

## Context
Subtitle scripts are untrusted external input, and libass 0.17.5 offers no per-frame memory budget to callers outside the library.

## Decision
Koma carries one patch of its own, `xtask/patches/libass/koma-memory-bounds.patch`, after the upstream patches:

- **Memory of one frame:** at most 512 MiB for pictures up to 1920 × 1080, scaling with picture area up to 1 GiB,
  covering bitmaps (including blur padding and working buffers), stroked and glyph outlines, combined bitmap keys,
  and output images. What does not fit is left out of the picture; bitmaps are counted before they are allocated,
  outlines right after. Blur sizes are validated before bit shifting. An event whose vector clip did not fit is left
  out rather than drawn unclipped.
- **Glyphs of one event:** an event of more than 65,536 glyphs is left out.
- **Single-outline and rasterizer caps:** a single outline holds at most 4,194,304 points and 4,194,304 segments, and
  each rasterizer line buffer holds at most 1,048,576 segments.
- **Outline cache:** trimmed between frames by bytes (64 MiB at real entry size) as well as by item count.
- **Composite cache:** an entry's size includes the full bitmap cache items its key keeps alive, and each key's array
  is shrunk to its exact length.
- **Fonts:** at most 128 faces are alive, and so at most 128 font entries are added, within a frame; above 64 the
  font cache is emptied when the next frame begins.
- **After a frame that hit a limit:** the next one begins with empty caches, so nothing left out or blank is reused,
  and reports its picture as changed (`Change::Content`).
- **Metrics caches:** trimmed between frames like the others.
- The box of `BorderStyle: 4` gets its image type (`IMAGE_TYPE_SHADOW`), which upstream leaves unset.

A patch of Koma's own is pinned as `{ local = "koma-…", sha256 = "…" }` in `xtask/ffmpeg.toml`, next to the upstream
`{ commit = "…", sha256 = "…" }` entries. Its file is verified by hash before anything is built and applied with the
same flags; the Flatpak manifest applies the same file. The FFmpeg revision is 5.

The budget is per frame, not a limit for the process: what one frame adds comes on top of what the caches held when
it began (128 MiB of bitmaps, 64 MiB of composites and 64 MiB of outlines by default, and the pictures of the previous
frame).

## Consequences
- A frame that asks for too much is drawn in part: events or glyphs are missing, and an event asking for more faces
  or glyphs than a limit allows is missing whole. Ordinary scripts draw the same images as before.
- When more than 64 faces are held, the fonts are reopened between frames. libass picks a fallback face for a missing
  character from the faces already open first, so the picture can then use another fallback face than it would have.
  A script that needs more than 64 faces in every frame reopens them each time, which costs time.
- Not bounded by this patch: the processor time a script costs, memory that grows only with the size of the script
  itself (the parsed events, the active event list and the cache keys made from them), and transient allocations
  freed before the call returns (temporary outlines during stroking or rasterization, blur reallocation overlap, and
  shaper expansion for embedded fonts).
- The patch is Koma's to carry until upstream libass has limits of its own; a libass update must rebase it.

## Alternatives considered
- **Limits on the script before libass sees it** (font sizes, `PlayRes`, tag counts): rejected, many ways add up to a
  large frame and a filter would change good subtitles.
- **Rendering in a memory-capped child process:** bounds everything, but costs a process, shared-memory transport and
  three platform sandboxes; far more than this problem needs.
- **A budget of bytes for fonts:** libass cannot tell what FreeType and HarfBuzz hold for a face; a count is simple.
