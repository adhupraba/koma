# Sample media

## Owner's local files (not committed; location in `docs/private/`)
Inspected 2026-12-01 by file listing only (streams not yet probed; the owner reports embedded subtitles).
Real file names are kept out of the repository; a local, git-ignored listing may live in
`docs/testing/sample-media.local.md`. The set has this shape (names below are synthetic):

| Folder pattern | Main file pattern | Sidecars |
|---|---|---|
| `Title A (2026) [1080p] [BluRay] [5.1] [GROUP]` | `Title.A.2026.1080p.BluRay.x264.AAC5.1-[GROUP].mp4` (H.264 8-bit, AAC 5.1) | none |
| `Title B (2026) [1080p] [WEBRip] [x265] [10bit] [GROUP - GROUP2]` | `Title.B.2026.1080p.WEBRip.x265.10bit.AAC-[GROUP - GROUP2].mp4` (HEVC 10-bit, AAC) | `<video name>.srt`; `Subs/<Language>.<lang>.srt` in several languages, including non-Latin scripts |
| `Title C (2026) [1080p] [WEBRip] [x265] [10bit] [5.1] [GROUP - GROUP2]` | `Title.C.2026.1080p.WEBRip.x265.10bit.AAC5.1-[GROUP - GROUP2].mp4` (HEVC 10-bit, AAC 5.1) | `<video name>.srt`; `Subs/<Language>.srt`, `Subs/Forced.<lang>.srt`, `Subs/SDH.<lang>.HI.srt` in several languages, `Subs/<lang>.srt` |
| `<Series> 1080p Dual Audio BDRip x265-GROUP` with season folders `<Series> S01 1080p Dual Audio BDRip 10 bits DD x265-GROUP` and `… S02 … 10 bits DD+ …` | `S01E01-<Title> [CRC32].mkv`, `S02E02-<Title>, <Title> 2 [CRC32].mkv` — a few episodes (codecs per names: HEVC 10-bit, AC-3 / E-AC-3, dual audio; not probed) | none seen |

The exact titles, counts, sizes and language sets stay in the git-ignored `sample-media.local.md`.

Two of the movie folders also contain a release-group text file and a promotional JPG that the scanner must
**ignore** and never use as artwork.

Coverage these give: H.264 8-bit, HEVC 10-bit, AAC 2.0/5.1, AC-3/E-AC-3 and dual audio (per names), MP4 and
MKV containers, TV season/episode folder layouts with CRC tags, sidecar language/forced/SDH naming, junk-file
filtering, release-group filename noise.

## Public samples
Not committed: download from the source and check the SHA-256. Used by spikes S1 and S2.

| File | Source | Size, SHA-256 | Streams (FFmpeg 8.0.1, 2026-12-06) | Licence |
|---|---|---|---|---|
| `jellyfish-120-mbps-4k-uhd-hevc-10bit.mkv` | [Jellyfin's Jellyfish archive](https://repo.jellyfin.org/archive/jellyfish/media/), downloaded 2026-12-06 | 450 874 733 bytes; `25e4d773c9acd9cf08feb827506f830bcf61263f8273c69c53fc7b4afe701b0c` | HEVC Main 10 (`yuv420p10le`), 3840 × 2160, 29.97 fps, 30.1 s, ≈ 120 Mb/s; colour primaries, transfer and matrix unspecified; limited range | not stated by the source **[Verify]** |

Spike S4 also used audio files from FFmpeg's test suite (`rsync://fate-suite.ffmpeg.org/fate-suite/`, folders
`dts/`, `eac3/` and `truehd/`), downloaded 2026-12-06 and kept local; their licence is not stated **[Verify]**
([ADR-0037](../adr/0037-linux-audio-output-and-iec61937-packer.md#spike-results)).

## Gaps to fill with public samples (owner: "collect public samples")
HDR10, HLG, Dolby Vision (profiles 5, 7, 8), HDR10+, AV1, VP9, VC-1, MPEG-2, MKV with ASS + embedded
fonts, PGS, VobSub, DVB subtitles, TrueHD/Atmos, DTS/DTS-HD MA, E-AC-3 (Atmos), FLAC/Opus multichannel,
interlaced content, variable frame rate, very high bitrate 4K. Record sources and licences here when added;
commit only redistributable files (prefer download scripts with checksums).
