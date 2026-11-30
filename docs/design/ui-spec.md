# Koma UI specification

> Koma's intended layout, components, behaviour and motion. Sizes are in points (pt), which map 1:1 to
> Slint logical pixels. **Measured** values were taken from private reference captures (Retina 2x,
> 1470 x 956 pt window); everything else is a Koma design choice. Colours live in
> [theme-tokens.md](theme-tokens.md). Screens marked *Koma-original* had no reference and are designed in
> the same visual language. Labels: **inferred** = function read from an icon, to confirm during UI work.

## 1. Global structure
- **Sidebar** (left, 250 pt wide, `bg-sidebar`, faint tint from on-screen artwork):
  - Search field (pill, `surface-field`, thin `border-subtle` outline, magnifier icon, clear button while
    typing).
  - Navigation items **Home**, **Library**, **Files**: accent outline icon, label, trailing chevron;
    selected item on a `surface-selected` rounded rectangle.
  - Bottom: a vertical "⋮" menu (Settings, About, …). No upgrade/paywall card.
- **Content area** (`bg-canvas`):
  - Top bar ≈ 52 pt: optional circular back button (≈ 36 pt), page title, optional centred segmented
    control (All | Synced, Library | Synced), right-side toolbar (circular buttons and/or a capsule with
    1–2 icon buttons or a "⋯ ⌄" menu button), sometimes a primary accent button ("Add Files").
  - Scrollable page with left inset 36 pt (home/grids) or 32 pt (detail).
- Window chrome: unified title bar ([ADR-0020](../adr/0020-window-chrome-and-resizing.md)).

## 2. Screens

### 2.1 Home — empty state
Centred app logo, welcome title, one-line hint, accent pill button **Add Files**. Toolbar: sort/filter and
refresh.

### 2.2 Home — populated (vertical stack of rows)
1. **Continue watching** (no heading): 16:9 backdrop cards **331.5 x 186.5 pt**, gap 24 pt; title + subtitle
   (year, or "S2 • E1 - <episode title>"); accent progress bar along the artwork's bottom edge; on hover a
   round play button fades in.
2. **Favourites** (heading + accent "See All"): gradient tiles **172 x 91 pt**, radius 12 pt, gap 24 pt, large
   white glyph, label below (Library, Films, TV Shows, Other, favourited folders).
3. **Recently Added**: 2:3 posters **105 x 157.5 pt**, radius 12 pt, gap 24 pt; title + subtitle
   (year / "2 Seasons"); **unwatched** marker = accent right-triangle in the poster's top-right corner.
4. **Genres**: wide tiles (≈ 331.5 x 129.5 pt) — backdrop under a colour wash, centred bold genre name.
5. **Unwatched**: poster row. Further rows (e.g. top rated) configurable.
- Rows are configurable via **Edit Home Screen** (§2.12).
- Section heading bold; "See All" accent text, right-aligned.

### 2.3 Library category grid (Films / TV Shows / Other)
Top bar: back, title, segmented **All | Synced**, grid/list toggle, "⋯ ⌄" menu (sort, filter, view).
Grid posters **146 x 219 pt** (2:3), radius 12 pt, gap ≈ 21 pt; title + year below. List view is
*Koma-original*. Empty state: large "prohibited" glyph, "Empty Folder", short hint.

### 2.4 Library page (sidebar → Library)
"Last Update: <date/time>"; three stat cards (<n> Films, <n> TV Episodes, <n> Other — number in accent);
per-source group with checkbox rows per share; "Show Library" checkbox row; actions **Scan for Changes**,
**Refresh Metadata** (with confirmation). Checkboxes use the accent.

### 2.5 Files (sidebar → Files)
Grid of shares and favourite folders; top bar: grid toggle, "⋯ ⌄", accent **Add Files**. Folder views mix
**folder tiles** (`surface-tile`, accent outline folder glyph, name below) and media posters. Local images
are used as artwork **only** when they have recognised artwork names (design doc §8.4).

### 2.6 Add Share (modal sheet)
Two panes. Left: close button, **via Direct URL**, **Downloads**, "Saved Shares" with **Add…**, storage bar
"<n> GB available" (accent fill). Right, titled "Add Share": grouped inset lists — **Local Shares**,
**Network Shares** (SMB, FTP, NFS, WebDAV, SFTP), **Media Servers**, **Cloud Services** (design doc §5 for
the full list). Rows: service icon, label, chevron; `surface-row`.

### 2.7 Search
Typing in the sidebar search shows "Search results" with segmented **Library | Synced** and grouped
sections (Movies, TV Shows, Episodes, …) of posters with titles and subtitles ("S2 • E2").

### 2.8 Movie detail
- Full-bleed **backdrop** under the top bar, fading into `bg-canvas` (`scrim-hero`).
- Left column: **clear logo**, wide **Play** pill (≈ 259 x 43 pt, light translucent fill, dark label); when
  partially watched: **"Resume <hh:mm:ss>"** with a white progress fill.
- Five **circular action buttons** (`surface-button`): eye, bookmark, star, stacked squares, list-plus —
  **inferred**: watched, Add to Watching, favourite, versions/collections, add to playlist.
- Right column: meta line "<runtime> · <year> · [<rating badge>] · <resolution> · <genres>"; overview
  (truncated, "MORE"); **ratings row**: TMDB %, IMDb, Rotten Tomatoes critics %, Rotten Tomatoes audience %
  (only those available; design doc §8.5).
- Top bar right: bookmark circle and a separate "⋯ ⌄" capsule: Loop, Mark as Watched, Add to Watching,
  Playlists, Collections, Rate, Edit Metadata, Share, Show in file manager.
- Below: **Cast and Crew** (64 x 64 pt rounded photos, gap 16 pt; name + role; placeholder glyphs for missing
  photos), related row, and a **technical footer**: source name, file name, "<size> · <video codec> ·
  (<resolution>) · <audio codec + channels> · <bitrate> · <fps>".
- Keyboard/gamepad focus: accent outline ring around the focused card.

### 2.9 TV show / episode detail
Same layout; heading "S1 • E1 - <episode title>"; meta "<runtime> · <air date> · [<rating badge>] ·
<resolution> · <genres>"; **Season** dropdown (popup "Select Season" with checkmarks); episode cards
**160 x 90 pt** (16:9), gap 16 pt, "1. <episode title>"; the selected episode (accent ring) drives the header.

### 2.10 Edit Metadata → "Search metadata" sheet
Title, original file name, search field, "Metadata Language" popup (Auto), "- None - use embedded metadata -"
row, candidate cards (poster, title, release date, overview, accent checkmark on the current match).

### 2.11 Player
- **Close** pill top-left; video letterboxed on black.
- Floating **control bar** bottom-centre (`material-osd`, radius 12 pt): volume icon + slider, previous,
  skip back, play/pause, skip forward, next, then settings (gear), picture-in-picture, exit full screen and
  a list icon (**inferred**: chapters/episodes). Second line: elapsed time, scrub bar with round knob,
  negative remaining time. Tracks are white with white knobs.
- **Scrub preview:** hovering the bar shows a large thumbnail with its timestamp.
- **Gear menu** (popup with submenus): Advanced Options; Subtitles ›; Audio ›; Playback Speed › (2x, 1.75x,
  1.5x, 1.25x, Normal, 0.75x, 0.5x, 0.25x); Volume Boost › (+300% … +50%, Disabled).
- **Settings sheet** (two panes; accent section headers on the left, options with accent checkmarks on the
  right), opened from "Advanced Options":
  - **Video:** Zoom Mode (Normal, Crop, Stretch); Aspect Ratio (Auto, 4:3, 16:10, 16:9, 1.85:1, 2.00:1,
    2.35:1, 2.39:1, 2.40:1, 36:10); Vertical Shift (Top, None, Bottom); Chapters; Playback Speed (field +
    slider with −/+); Advanced Upscaling (Auto, Max, High (4K), Normal (HD), Off); AI Upscaling (Auto,
    Enabled, Disabled); Ambient Mode (Off, Subtle, Balanced, Vivid, Max); Playback Stats (Off, Compact, Full).
  - **Audio:** tracks; Volume Boost; Delay (ms field + slider).
  - **Subtitles:** tracks; **Get More…** → online search (results screen *Koma-original*); style settings.
- **Playback stats HUD:** Compact = container, muxer, video (codec, SDR/HDR, resolution, bitrate, fps, bit
  depth), audio (codec, sample rate, channels, bitrate). Full adds source/display frame rate, buffer status,
  decoder path, dropped frames.
- **Picture-in-picture:** video in a floating OS window with small controls; the main window shows a
  centred PiP placeholder.
- **Up Next / end of episode:** *Koma-original*.
- Subtitles bottom-centre, white with dark outline/shadow (style configurable).

### 2.12 Edit Home Screen (modal sheet)
List of home rows with toggles and reorder handles; add (`positive` +) / remove (`negative` −) circular
buttons; scrollable catalogue of available rows; full-width reset button at the bottom.

### 2.13 Other behaviour
- **Launch:** brief splash with the centred logo on dark background.
- **Context menus:** right-click (or menu key / gamepad button) on cards.
- **Artwork loading:** placeholder (BlurHash or tile colour), then crossfade.
- App Settings pages: *Koma-original*.

## 3. Measured layout values
| Item | Value |
|---|---|
| Sidebar width | 250 pt |
| Top bar height | ≈ 52 pt |
| Content inset | 36 pt (home/grids), 32 pt (detail) |
| Card/tile radius | 12 pt |
| Shelf gap / grid gap / compact gap | 24 / ≈ 21 / 16 pt |
| Hero card | 331.5 x 186.5 pt (16:9) |
| Favourites tile | 172 x 91 pt |
| Shelf poster | 105 x 157.5 pt (2:3) |
| Grid poster | 146 x 219 pt (2:3) |
| Cast photo | 64 x 64 pt |
| Episode card | 160 x 90 pt |
| Back button | ≈ 36 pt circle |
| Cap heights | page title 11 pt, nav item 11 pt, section heading 15.5 pt, link 10.5 pt, card title 9.5 pt, card subtitle 8 pt |

## 4. Motion (measured at 20 fps sampling → ±50 ms)
| Interaction | Behaviour | Duration |
|---|---|---|
| Navigate forward | New page slides in from the right over the current one; current page shifts left and dims; sidebar static; hero artwork sharpens after arriving | slide ≈ 200–250 ms; artwork settle ≈ +200 ms |
| Navigate back | Reverse (only partly captured) | same token |
| Open player | Black player view slides in from the right | ≈ 450 ms |
| Sheets | Background dims; sheet fades in while scaling up from ~0.9 | 150–300 ms |
| Popup menus | Quick fade | ≤ 100 ms |
| Artwork load | Placeholder → image crossfade | ≤ 100 ms |
| Card hover | Round play button fades in | not measured (provisional token) |

Easing: decelerating (ease-out) observed; exact curves not measurable at 20 fps.
