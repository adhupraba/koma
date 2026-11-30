# Glossary

| Term | Meaning |
|---|---|
| Playable | What the engine plays: ordered segments + chapters + track map ([ADR-0012](adr/0012-segment-based-playable-model.md)) |
| Segment | A byte source plus in/out time range within a Playable |
| Title resolver | Turns a library item/file set into a Playable (single file, multi-part; Blu-ray later) |
| Frame scheduler | Pure logic that picks the decoded frame for the next display refresh, run in Slint's render callback |
| Video layer | `koma-render`'s drawing of video + subtitles as the underlay beneath the Slint UI |
| Source | A configured location (local folder, SMB share, cloud drive…) exposed through the VFS |
| Media server | Plex/Emby/Jellyfin: a library provider with its own metadata and watch state ([ADR-0021](adr/0021-media-server-libraries.md)) |
| Origin | Whether a library item comes from a scanned file or a media server |
| RandomAccess | Koma's blocking, seekable byte-stream trait that FFmpeg reads through |
| Shelf | Horizontal row on Home/detail (Continue watching, Recently Added…) |
| Hero card | 16:9 Continue-watching card |
| Clear logo | Transparent title artwork shown on detail pages |
| Unwatched triangle | Accent corner marker on unwatched items |
| HUD | Playback statistics overlay (Off/Compact/Full) |
| OSD | On-screen player controls |
| Tokens | Named design values (colour, type, space, radius, motion) in `ui/theme/` |
| Humble object | Thin adapter around untestable IO with no decision logic |
| Spike | Throwaway experiment answering one question, kept outside the repo history ([ADR-0022](adr/0022-spikes-outside-the-gated-workspace.md)) |
| Passthrough | Sending compressed audio (AC-3, TrueHD, DTS…) untouched to a receiver via IEC 61937 |
| EDR | macOS Extended Dynamic Range (HDR headroom on Apple displays) |
| RPU | Dolby Vision per-frame metadata used for reshaping/tone mapping |
| VRR | Variable refresh rate (display refreshes when a frame is ready) |
