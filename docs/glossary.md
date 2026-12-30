# Glossary

| Term | Meaning |
|---|---|
| Playable | What the engine plays: ordered segments + chapters + track map ([ADR-0012](adr/0012-segment-based-playable-model.md)) |
| Segment | A byte source plus in/out time range within a Playable |
| Title resolver | Turns a library item/file set into a Playable (single file, multi-part; Blu-ray later) |
| Frame scheduler | Pure logic that picks the decoded frame for the next display refresh from presentation feedback; in phase 1 it is called from Slint's before-rendering notifier |
| Video layer | Phase-2 candidate: Koma's own surface under a transparent Slint window, where `koma-render` would draw video, subtitles and ambient light ([ADR-0025](adr/0025-video-and-ui-composition.md)) |
| UI layer | Phase-2 candidate: Slint's transparent window above the video layer, drawing the interface |
| Two-layer composition | Phase-2 candidate: video layer plus UI layer in one window, joined by the OS compositor (Wayland subsurface, DirectComposition, Core Animation; spike S7) |
| Koma-owned swap chain | Phase-2 candidate: one HDR swap chain that Koma presents, with Slint's interface rendered off-screen and composited into it (spike S8) |
| Single-layer composition | The frame drawn as a Slint `Image` inside the UI (SDR output); Koma's composition in phase 1, and the fallback on X11 and in safe mode once HDR output exists |
| Fake glass | Phase-2 option: glass over HDR video drawn from a blurred 48 × 24 copy of the current frame, where the UI cannot blur the video |
| Video presenter | Phase-2 option: the code (preferably a dedicated thread) that paces and presents a surface of Koma's own |
| VideoFrame, AudioFrame / GpuFrame | The frame hand-off types: `koma-ffmpeg`'s decoded software frames (`VideoFrame` holds a picture, `AudioFrame` samples; each owns one reusable FFmpeg frame whose buffers return to the decoder's pool) and `koma-render`'s plain descriptor of a hardware frame; the hardware frame type of `koma-ffmpeg` is named in step 5 ([ADR-0005](adr/0005-zero-copy-hw-decode-into-wgpu.md)) |
| Source | A configured location (local folder, SMB share, cloud drive…) exposed through the VFS |
| Media server | Plex/Emby/Jellyfin: a library provider with its own metadata and watch state ([ADR-0021](adr/0021-media-server-libraries.md)) |
| Origin | Whether a library item comes from a scanned file or a media server |
| Picture store | The pictures of titles on disk, in the folder `artwork` of the cache folder, each named by the SHA-256 of its address or of its bytes ([ADR-0071](adr/0071-details-and-pictures-kept-for-180-days.md)) |
| RandomAccess | Koma's blocking, seekable byte-stream trait that FFmpeg reads through (`koma-core`) |
| Interrupt | The flag that stops a stream's blocking reads on stop, seek and close; FFmpeg's interrupt callback reads it too ([ADR-0031](adr/0031-concurrency-and-lifecycle.md)) |
| MediaTime | Koma's time on a media timeline, in nanoseconds; converted from container time bases with FFmpeg's rounding (`koma-core`) |
| Speed | The playback speed in thousandths of normal, 250 to 2,000; the pitch does not change (`koma-core`) |
| Lane | One of the two ways from the demux thread to the viewer, for the picture or for the sound; playback runs when every lane in use is ready (`koma-player`) |
| Epoch | The number a seek or track change raises; pictures, sound and clock readings carry it, so nothing from before a seek is taken for new (`koma-audio`, `koma-player`) |
| Part | What a decoder gets of one segment: its decoder, how far its times move, and where it ends (`koma-player`) |
| Run | The stretch of sound between two silences at the audio output; inside a run the audio clock moves evenly (`koma-audio`) |
| WSOLA | Waveform-similarity overlap-add: changes the speed of sound by joining blocks where their waveforms match, so the pitch stays ([ADR-0040](adr/0040-pcm-audio-pipeline.md)) |
| VPath | A file inside a source: the source's id and a `/`-separated relative path that cannot climb out of it by `..` or `\`; each source joins the components safely for its own system (`koma-core`) |
| Strong tag, weak tag | A release word of a file name that ends the title wherever it stands (`1080p`), and one that could also be a word of the title (`Extended`); `koma-library::name` |
| Plain title | A title in lower case and composed form with only letters and digits and their marks, without accents in Latin, Greek and Cyrillic; for keys and for comparing titles ([ADR-0062](adr/0062-item-keys-and-file-identity.md), `koma-library`) |
| Needs review | The answer of the matcher when no search result is clearly the film or show of a file; `koma-library::score` |
| Sidecar | A subtitle file next to a video file, or in a `Subs` folder beside it, named after the video's stem with optional language, forced or hearing-impaired flags; matched by `koma-subs::sidecar` |
| SDH (hearing-impaired) | Subtitles for the deaf and hard of hearing: text that also names sounds and speakers; sidecar names mark them with `SDH` or `HI` (`koma-subs`) |
| MicroDVD | A frame-based text subtitle format with an `{1}{1}fps` frame-rate line, `{start}{end}` frame timings and vertical-bar line breaks; parsed by `koma-subs::microdvd` |
| TTML | Timed Text Markup Language, an XML subtitle format (including IMSC- and DFXP-shaped documents); parsed by `koma-subs::ttml` without DTDs and with bounded nodes, depth and attributes |
| VerticalAnchor | Which part of a subtitle cue's box sits at its placement line (`Top`, `Center` or `Bottom`); `koma-subs::cue::VerticalAnchor` |
| libass Session | Single public owning handle in `koma-subs` that wraps private `Library`, `Renderer` and `Track` libass handles in safe drop order (`Send`, not `Sync`) ([ADR-0052](adr/0052-subtitles-rendered-through-libass.md)) |
| Subtitle canvas | Reusable premultiplied RGBA8 buffer in encoded sRGB (`koma-subs::SubtitleCanvas`) where rendered subtitle bitmaps composite with gamma-space blending |
| Cue time | The time of a picture minus the subtitle delay; what every time of a subtitle packet or cue is compared with |
| ASS `YCbCrMatrix` mangling | Adjusting subtitle RGB colours through the script's header YCbCr matrix and range into the video's YCbCr matrix and range (`koma-subs::colour`, composed in `f64`) |
| Row (shelf) | Horizontal list on Home and detail pages (Continue watching, Recently added…) |
| Marquee | Koma's visual design: a cinema house at showtime ([ADR-0024](adr/0024-marquee-visual-design.md)) |
| House colour | Koma's own page colour, plum-black `house` |
| Page colour | The colour washed over the top of Home and detail pages, taken from the featured title's artwork (`room`) |
| Bulbs | Koma's motif: small lights that show progress, new titles, chapters, the current item and countdowns |
| Featured hero | The rotating title at the top of Home, with its description and resume bulbs |
| Still | 16:9 Continue-watching card |
| One-sheet | The detail page layout: poster on the left, title, facts and billing block on the right |
| Billing block | Upper-case credits under a title, as on a film poster |
| Genre sign | A Home tile with the genre name, framed by bulbs that light on focus |
| Unwatched bulb | Lit bulb in a poster's corner marking an unwatched title |
| Glass | Translucent panel with backdrop blur (Slint `backdrop-blur`; over playing video, the video frame blurred once per video frame) |
| Mock-up | The interactive HTML reference of the design in `docs/design/mockup/` |
| HUD | Playback statistics overlay (Off/Compact/Full) |
| OSD | On-screen player controls |
| Tokens | Named design values (colour, type, space, radius, motion) in `ui/theme/` |
| Humble object | Thin adapter around untestable IO with no decision logic |
| Spike | Throwaway experiment answering one question, kept outside the repo history ([ADR-0022](adr/0022-spikes-outside-the-gated-workspace.md)) |
| Spike gate | An ADR that is accepted only if its spike passes (ADR-0005 on S1; ADR-0003 and ADR-0025 were gated on S2 and accepted after it on 2026-12-06, although its gate was not met) |
| Tier 1 | Platforms tested on the owner's hardware before every release ([platforms](platforms.md)) |
| Trickplay | Small thumbnails along the timeline, shown in the scrub preview |
| Synced | Remote items downloaded for offline viewing (phase 3); the "Synced" filter in the library |
| WAL | SQLite's write-ahead log mode, used by both database files |
| FTS5 | SQLite's full-text search module, used for Search |
| Stable item key | The key user state is stored under (for example `tmdb:movie:<id>`), so rescans and Fix match keep watch history ([ADR-0027](adr/0027-data-lifecycle.md)) |
| Fingerprint | Size plus a hash of the first and last 64 KiB of a file: the key of a file without a match ([ADR-0062](adr/0062-item-keys-and-file-identity.md)) |
| Set aside | A damaged database file renamed to `*.corrupt`, so that a new one can take its place (`koma-db`) |
| Unavailable | A source that cannot be reached; its items stay in the library and are not treated as deleted |
| Away | A source whose folder cannot be listed or does not answer, such as one on a drive that is not connected: the interface says "Not connected", and its titles stay in the library |
| Offline mode | A setting that stops all requests to third-party services ([privacy](privacy.md)) |
| Diagnostics bundle | A `.zip` with redacted logs and system details that the user exports for a bug report ([ADR-0028](adr/0028-diagnostics-without-telemetry.md)) |
| Safe mode | Start-up with software decoding and the single-layer composition, for driver problems |
| SBOM | Software bill of materials published with each release ([ADR-0030](adr/0030-supply-chain-and-release-engineering.md)) |
| [Verify] | An unconfirmed assumption, listed in the [Verify register](verify-register.md) until resolved |
| Passthrough | Sending compressed audio (AC-3, TrueHD, DTS…) untouched to a receiver via IEC 61937 |
| Data-burst | One IEC 61937 packet: the preamble Pa, Pb, Pc, Pd and a compressed audio frame, padded to the codec's repetition period ([ADR-0037](adr/0037-linux-audio-output-and-iec61937-packer.md)) |
| MAT frame | The 61 440-byte data-burst that carries 24 TrueHD access units, with fixed start, middle and end codes ([ADR-0037](adr/0037-linux-audio-output-and-iec61937-packer.md)) |
| EDR | macOS Extended Dynamic Range (HDR headroom on Apple displays) |
| RPU | Dolby Vision per-frame metadata used for reshaping/tone mapping |
| VRR | Variable refresh rate (display refreshes when a frame is ready) |
| Dynamic peak | The tone curve's source peak measured from the picture, scene by scene, instead of only from static HDR metadata (`koma-render::peak`) |
| Tone mapping | Compressing high-dynamic-range light above the knee into SDR display range while keeping reference white and hue (`koma-render::tonemap`) |
| Ambient light | A soft glow in the bars around a letterboxed picture, from a 48 × 24 copy of the current frame, drawn by `koma-render` under the picture ([UI spec §2.9](design/ui-spec.md#29-player)) |
| Letterbox | Fitting a picture into a target rectangle at its display aspect ratio with black bars on the top/bottom or left/right (`koma-render::layout`) |
| Chroma siting | Where subsampled chroma samples sit relative to the luma samples they cover (`koma_core::ChromaLocation`, `koma_render::colour::Siting`) |
| Semi-planar YUV | `NV12` / `P010` two-plane 4:2:0 hardware decoder layout: full-size luma plane plus half-width, half-height interleaved CbCr plane |
