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

## Generated test clips (committed)
The twenty-seven files in `crates/koma-ffmpeg/tests/media/` are synthetic: FFmpeg's `testsrc2`, `color` (with `geq`)
and `sine` sources, a DSF file written byte by byte by the script, and synthetic subtitle clips and sidecars. They
contain no third-party material except `subs-ass-font.mkv`, which attaches the repository's bundled OFL font
`assets/fonts/InstrumentSans-Medium.ttf`. The media files are licensed MIT with the repository (the attached font
remains under `assets/fonts/OFL.txt`). The system FFmpeg is used only as a tool to make them; it is never linked or
shipped. `generate.sh` recreates them (about 910 KB in total) and writes `generated.txt` (the FFmpeg version line
and the encoders used).

| File | Content | Size (bytes) | SHA-256 |
|---|---|---|---|
| `cover.png` | 64×64 test pattern, the attached picture of the MKV | 2,249 | `537893c5e3619e0c11ff4f13634598c42b2ad27f3469de5b49ebecb41ee9d17c` |
| `h264-aac.mp4` | 2 s, H.264 320×240 25 fps, BT.709 limited, keyframes every 25 frames; AAC stereo 48 kHz | 66,694 | `81cfa709c806c843848a171e353ed1e199dbbbf6bef44edcafedbb189ea2b3bd` |
| `h264-aac.ts` | the same streams remuxed to MPEG-TS (non-zero start time) | 80,840 | `6aa3f61c15bbf4fab56617f473ebfed2a98ef88dcccda798abc8a158a95873e6` |
| `hevc10-features.mkv` | 2 s, HEVC Main 10 with HDR10 tags; AC-3 5.1 and AAC stereo (languages, titles); forced SRT; two chapters; attached PNG | 103,994 | `9a49123b4704b52c0ca31fe7e061c4799b1953d7b8fa306220fbb78e1efd5c5e` |
| `av1-flac.mkv` | 1 s, AV1 320×240; FLAC stereo (1000 Hz left, 500 Hz right) | 38,430 | `22b74a8d56f191fc2c495a0d051d62b4e835fb8c58d96309c0da99fce5c786ec` |
| `sine-1000-500-s16le.raw` | the same audio as raw s16le (decoded FLAC must match it exactly) | 192,000 | `9c150cf4a2ab519a8bbeb43bcebd11ad974c96a80099af1576161bf3f4c4c195` |
| `channels-fr-fl.mov` | 0.1 s PCM stereo, 8 kHz, custom channel order FR+FL | 3,925 | `b140d650b8ca0187ee343e77db09a76d0dfb0409597de40dc3cd834f2b6949d8` |
| `streams-257.mkv` | 257 subtitle streams (over the 256-stream limit) | 44,699 | `ecddf257e644802bb925f2371048210fce9472fd432406e7d3d140cc09e665ea` |
| `opus.ogg` | 0.5 s Opus mono 48 kHz | 1,929 | `3a5a4ed16bd5dac7a3cf5bd4f87bbaca51abc73803346ac15937c8132ca5c91b` |
| `square.dsf` | DSD64 stereo square waves, written by the script itself | 16,476 | `7cb6f89e08e4b99fb9b182c71cb1dd7f2a2fa62922f8f3fb9bf4b29f7b2645b0` |
| `hdr10-meta.mkv` | 1 s, 10 frames, HEVC Main 10 320×240, BT.2020 and PQ, with x265's mastering display (BT.2020 primaries, D65, 0.0001 to 1000 cd/m²) and content light level (MaxCLL 1000, MaxFALL 400) | 22,130 | `7a73bece959921f031fd9fcc1d3a60e5145fe257c3a8f82ebf2af582df2b9b6d` |
| `hlg.mkv` | 1 s, 10 frames, HEVC Main 10 320×240, BT.2020 and HLG, no static metadata | 19,464 | `5a8e99fc0c16a15164d5c89b4edf83915d80bc9980d1d8be5c44c0a22cd69f52` |
| `sd601.mp4` | 1 s, 10 frames, H.264 720×576, BT.601 (`bt470bg`) matrix and primaries, limited, no stated transfer | 42,989 | `b6d44f86af3c57b628c1ca1197a3496f8310ef344b6474327dbbd5543d3c934e` |
| `chroma-centre.mkv` | 1 s, 10 frames, H.264 320×240, centre chroma siting, limited range, no other colour code | 13,914 | `fbdabd737914206c590275a6cd84c50e785377bccd90271f3635352811801220` |
| `hdr10-cuts.mkv` | 4 s, 96 frames at 24 fps, HEVC Main 10 640×360, BT.2020 and PQ, with x265's mastering display (BT.2020 primaries, D65, 0.0001 to 1000 cd/m²) and content light level (MaxCLL 1000, MaxFALL 1000). The pixel values are the source PQ codes (setparams only tags the stream): 5 cd/m² = 281, 100 cd/m² = 509, 1000 cd/m² = 723 (ST 2084 inverse EOTF; 10-bit limited luma). After CRF 32 encoding the decoded codes differ by up to about 7 (frame 59's box decodes to 716; the dark box to 506–508 and backgrounds to 280–283), so tests need a tolerance. A centred 320×180 box over X 160–479, Y 90–269 makes the scene. Frames 0–11: dark, 5 cd/m² background, 100 cd/m² box. Frame 12: hard cut to bright, 100 cd/m² background, 1000 cd/m² box, for frames 12–23. Frame 24: hard cut back to the dark scene for frames 24–35. Frame 36: the box begins growing from 100 to 1000 cd/m² over 1 s, frames 36–59, code `509 + floor((N−36)·214/23 + 0.5)`. Frames 60, 72 and 84: single-frame full-frame 1000 cd/m² flashes, 0.5 s apart; every other frame of 60–95 is the dark scene. Keyframes start at the cuts, the ramp start and the flashes (frames 0, 12, 24, 36, 60, 72, 84) | 27,524 | `eb75dacdd89a98c7814844cf92b877a8d018289c24a77f3826e8bcdc44d4f9b6` |
| `subs-ass-font.mkv` | 2 s, H.264 320×240 25 fps, BT.709 limited; ASS track (`eng`, title `Typeset`) with one `Default` style and two cues (0.2–0.8 s, 1.0–1.8 s); attached `InstrumentSans-Medium.ttf` (`application/x-truetype-font`, OFL) | 128,197 | `70f66661c041892f78b73e32a21cece95fe50e12a2d96cfa8c571e81bf20ec14` |
| `subs-srt.srt` | UTF-8 SRT sidecar with two cues (`Hello, Koma.`, `Second line.`) | 91 | `89da634cf59885c08d87ebc43243b3c16f7f6e2a4a34d94c6b6e74c628ddb146` |
| `subs-webvtt.vtt` | UTF-8 WebVTT sidecar with the same two cues | 95 | `91adca1f69ba3f653d87be636076c7f37e52d1bf041d02f0520e9784fe114394` |
| `subs-ass.ass` | UTF-8 ASS sidecar (`[Script Info]`, one `Default` style, `[Events]`) with the same two cues | 705 | `4a90738505b54e44308b0f1f954bbd55a5e60847acae792e2ca6968319b96a4e` |
| `subs-ttml.ttml` | UTF-8 TTML2 sidecar with the same two cues | 238 | `9158491fc1961563854b0b02c63ee03aa680c3ee239b943ac31529ba1d46825d` |
| `subs-microdvd.sub` | UTF-8 MicroDVD sidecar (`{5}{20}`, `{25}{45}` at 25 fps) with the same two cues | 41 | `490f2f5cdd74e5741c69dd8bce580ceba43f6a99e4ce391fc1968e61f5ad5d0f` |
| `subs-cp1251.srt` | CP1251-encoded SRT sidecar (`Привет`, `Second line.`) | 85 | `22b2fd745f5f7d9cbbc56ecdb82e50e080803cc63131daed4a4395256474d9e4` |
| `subs-shift_jis.srt` | Shift_JIS-encoded SRT sidecar (`こんにちは`, `Second line.`) | 89 | `a367dd6c5a2431005395b9758dc12ef19239526f074127a35d02933945e6410a` |
| `subs-utf16le.srt` | UTF-16LE SRT sidecar with BOM (`Hello, Koma.`, `Second line.`) | 184 | `8413875074fa9b70db189e828559b7a7c978204e01122a451a71672827bb6ba5` |
| `subs-pgs.sup` | Hand-written PGS (320×240), one segment per packet: a 64×16 bitmap at (40, 180) from 0.2 to 0.8 s and a forced 32×8 one at (100, 20) from 1.0 to 1.8 s; in the sets that show one, the later segments are 10 ms after the presentation segment | 480 | `e50886709bd001714c0357f3ebe37a426e29d08accd26dff9f6321b094bb6939` |
| `subs-bitmap.mkv` | 2 s, H.264 320×240 25 fps, BT.709 limited; the two bitmaps of `subs-pgs.sup` as PGS (`eng`, copied), VobSub (`fre`) and DVB (`ger`) tracks | 44,997 | `a366b13d47e72030bd68743367eb70165f2fd3ec7fb1879afbb99467961f1e86` |
| `subs-movtext.mp4` | 2 s, the same video; `mov_text` track (`fre`) with the two cues of `subs-srt.srt` and empty samples between them | 41,487 | `189aa8008907c09894a433e9630d7cf945e7d1c3c8ad221009ab99a11f34a813` |

Encoder output can differ between FFmpeg versions, so the committed files are the reference; regenerate only when a
test needs a new clip, and update this table in the same commit.

## Synthetic subtitle fixtures (`crates/koma-subs/tests/fixtures/`)
The four files in `crates/koma-subs/tests/fixtures/formats/` are synthetic subtitle fixtures for the step 6a
parsers. They contain no third-party material and are licensed MIT with the repository.

| File | Content | Encoding | Size (bytes) | SHA-256 |
|---|---|---|---|---|
| `formats/sample.srt` | Two overlapping cues, one with `<i>` | UTF-8 | 129 | `165c65aee1dcdb37a1f3197e9717558d2d4320ee102fa7833e7da9c8d39def36` |
| `formats/sample.vtt` | `WEBVTT` header, `NOTE`, `STYLE` and `REGION` blocks, one cue with settings and inline tags | UTF-8 | 331 | `87aa3c3c0cda2d7c1f8a0ae38b31e6404cc344c6e2e337606584c606d1febc37` |
| `formats/sample.ttml` | TTML2/IMSC-shaped document with two cues, a style reference and a region with origin, extent and display alignment | UTF-8 | 797 | `dbfa4dd00131e77fadfc1b834c96f1e6b41071093136bd149438abf160b32201` |
| `formats/sample.sub` | MicroDVD frame-rate marker and two cues with style codes | UTF-8 | 104 | `333483564dda69eab5e9cd91cca6756dbd1a16c65fd6b1fa6b369a2f4c133db0` |

The encoding tests build their inputs in code; no encoded text files are committed in 6a (6b Task 8 adds encoded
FFmpeg sidecar clips).

## Gaps to fill with public samples (owner: "collect public samples")
HDR10, HLG, Dolby Vision (profiles 5, 7, 8), HDR10+, AV1, VP9, VC-1, MPEG-2,
PGS, VobSub, DVB subtitles, TrueHD/Atmos, DTS/DTS-HD MA, E-AC-3 (Atmos), FLAC/Opus multichannel,
interlaced content, variable frame rate, very high bitrate 4K. The committed bitmap subtitle clips are synthetic
(the `ffmpeg` CLI encodes no PGS and no bitmap subtitles from text), so real discs' PGS, VobSub and DVB streams are
still a gap. Record sources and licences here when added; commit only redistributable files (prefer
download scripts with checksums).
