# Koma UI specification (Marquee)

> Koma's layout, components, behaviour and motion, in the **Marquee** design locked by the owner on
> 2026-12-01 ([ADR-0024](../adr/0024-marquee-visual-design.md)). This text is the contract; the
> [interactive mock-up](mockup/README.md) shows every screen and transition and the [screen gallery](README.md#screens)
> has stills. Values come from [theme-tokens.md](theme-tokens.md); every technique maps to Slint 1.19 as listed in
> [slint-mapping.md](slint-mapping.md). Sizes are Slint logical px.

## 1. Global structure

- **Built in phases:** this text and the mock-up show the finished product. A control that belongs to a later phase of the
  [roadmap](../roadmap.md) is **hidden** until it is built, never shown disabled; what is left closes the gap. Phase 1 is without:
  - **All | Synced** and **Library | Synced**, and the text for an empty Synced list;
  - **Edit Home** (menu, end of Home, settings);
  - **Trailer**, **Add to playlist**, **Rate**, **Get more…** and picture in picture;
  - in Settings and the options sheet: match display frame rate, upscaling, passthrough and MDBList;
  - in **Add files**: From a URL, Downloads, media servers, cloud services, and network shares other than SMB.

  SMB comes later within phase 1. Until then **Add files** has no Network shares and no Saved shares, and an empty library says "Add a folder. Koma finds the films and shows in it and brings
  their artwork and details here." With SMB the text of §2.1 returns. (Claude under the owner's delegation, 2026-12-28.)
- **Window:** frameless on Windows and Linux; on macOS a transparent title bar with the system buttons; minimum
  960 × 600 ([ADR-0020](../adr/0020-window-chrome-and-resizing.md)). Background
  `house`; Home and detail pages are washed with the page colour taken from artwork (theme tokens §2).
- **Top bar** (68 px, floats over the page, doubles as the title bar and drag region):
  - optional round **back** button (only when a page has been pushed), the **KOMA** mark, then four **tabs**:
    **Home**, **Films**, **Shows**, **Files**. The active tab is ivory with a glowing brass dot under it.
  - right: **Search** and **⋯ menu** (Settings, Manage library, Edit Home, Add files…, Keyboard shortcuts,
    About Koma).
  - transparent at the top of a page; once the page scrolls under it, it turns to `glass-bar` with a hairline.
- **Window buttons** follow each platform ([ADR-0020](../adr/0020-window-chrome-and-resizing.md)). They sit on their own
  layer above pages, the player and sheets, so the window can always be minimised or closed; in the player they
  fade with the controls, and they are hidden in full screen.
  - **Windows:** minimise, maximise (restore when maximised) and close at the right; flat buttons 46 px wide and
    as tall as the top bar; close turns `negative` on hover. Hovering maximise opens Windows 11 snap layouts
    (Koma answers the OS hit-test for the button itself; with the 960 px minimum width Windows offers fewer
    snap zones, an open owner question in ADR-0020).
  - **Linux:** round 24 px buttons, 10 px apart, at the right, in the desktop's order (Ubuntu and GNOME:
    minimise, maximise, close). Koma reads the desktop's button-layout setting itself (access from Flatpak **[Verify]**).
    Buttons that the setting leaves out are not drawn, and the top bar's own buttons move up to those that are left.
  - **macOS:** the system's own close, minimise and full-screen buttons at the left, centred in the top bar by
    Koma's native window code; Koma draws none and starts the top bar 100 px from the left.
  - Dragging the top bar moves the window, a double click beside its buttons maximises or restores it, and dragging
    the window's edges resizes it. A click on a window button leaves the focus where it is; Tab reaches the buttons
    unless a sheet or menu is open, arrow keys do not.
- **Pages:** each tab has a navigation stack. Opening a title, folder, Library, Search or Settings **pushes** a page:
  it slides in from the right while the old page moves left and dims (`motion-nav`). Back, Esc and Backspace pop.
  Switching tabs replaces the stack with a crossfade. Pages scroll vertically; rows scroll horizontally.
- **Scroll bar** of a page, sheet or menu that scrolls: a thin bar at the right, 4 px wide and 2 px from the edge, which
  does not change under the pointer. Its thumb can be dragged; a press beside the thumb brings the thumb's middle there, and
  dragging goes on from that place. The pointer gets it from 14 px off the edge, and a press on it never reaches what is
  below. It takes no keyboard focus. The mock-up shows the browser's own thin bar, which Chrome draws about 6 px wide.
- **Layers above pages:** player, sheets (scrim + panel), menus and tooltips, toasts. Koma draws all of them inside
  the window (no OS popups), so each animates in and out as specified.
- **Launch:** the KOMA mark on `house`, a row of ten bulbs lights left to right (70 ms apart), then the splash
  fades out over Home.

## 2. Screens

### 2.1 Home
1. **Featured hero** (height `hero-height`): full-bleed artwork of one featured title, shaded into the page
   colour from the left and bottom. Bottom-left block, max 760 px wide:
   - title in `type-hero-title` (wraps to two lines when needed);
   - facts row: year, runtime (or "2 seasons"), genres, certificate badge, picture badge;
   - **description**, up to three lines (`type-body-lg`, max ≈ 56 characters per line);
   - resume row: 24 progress bulbs plus "31 min in, 81 min left", or for shows "Season 2, episode 4, “Interference”:
     28 min left", or one lit bulb with "Added this week, not watched yet", or all lit with "Watched";
   - buttons: primary **Resume** / **Resume episode 4** / **Play** / **Play again**, ghost **Details**.
   Bottom-right: five rotation bulbs; the lit one is the current title, clicking one switches. The hero rotates
   every 10 s (crossfade, `motion-hero`) and pauses while the pointer or focus is inside it, with reduced
   motion, or when turned off in Settings. The page colour follows the featured title.
2. **Rows** (order and visibility set in Edit Home, §3.2): **Continue watching** (stills with 18 progress bulbs,
   title, "47 min left" or "Season 2, episode 4"; hover shows a round brass play button), **Favourites** (shelf
   tiles: Library, Films, Shows, Other, favourite folders; "See all"), **Recently added** (posters; a lit bulb in
   the top-right corner marks unwatched titles; "See all"), **Genres** (signs: backdrop under a dark wash, the
   genre in `type-genre`, framed by bulbs that light on hover or focus), **Unwatched**. Optional rows: Top rated,
   Shows, Documentaries.
3. **End of page:** ghost button **Edit Home** and "Choose which rows appear here and in what order."

**Empty library:** a velvet board framed by lit bulbs: "NOTHING SHOWING YET", "Add a folder or a network share.
Koma finds the films and shows in it and brings their artwork and details here.", primary **Add files**.

### 2.2 Films and Shows
- **Phase 1:** the header has **no All | Synced control** and there is no "Nothing synced yet" text (§1);
  the sort button and the grid/list buttons stay. Choosing a card or row does nothing until the detail pages
  exist (pull request 13); the card still takes focus, shows its hover lift and its focus ring, and the item
  menu (right-click, Menu key, Shift+F10) also does nothing yet **[Call]**.
- **Header:** page title (`type-page-title`), count with active filters, and on the right the **All | Synced**
  segmented control (finished product; hidden in phase 1, §1), the sort button and grid/list round buttons.
  The count is one Fluent plural message per kind (`titles-count-films`, `titles-count-shows`, or the
  filtered forms `titles-count-films-filtered`, `titles-count-shows-filtered` with `$filters` joined through
  `titles-filters-join`); the noun, plural form, comma and word order live in Fluent and are never
  concatenated in code. The active filters are listed in the order Genre, then Show ("western, unwatched")
  **[Call]**. In the count the Show filter takes its lowercase Fluent labels (`count-unwatched`,
  `count-in-progress`) and a genre is lowercased with Unicode lowercase, as the mock-up shows ("20 films,
  western"); only the filter labels are lowercased, never the sentence around them. The sort button shows the
  current sort followed by the active filters with the menu's capitalisation and the genre as stored:
  "Recently added", "Recently added, Western, Unwatched". Sort, filter and grid/list mode are kept per tab
  (Films and Shows separately) in memory for the session; nothing is written to `user.db` **[Call]**.
- **Sort menu:** Recently added (ticked by default), Title, Year, Rating, Length, then **Show ›** (All,
  Unwatched, In progress) and **Genre ›** (Any genre and each genre). Choosing an order keeps the menu open,
  moves the tick and keeps the focus; choosing a Show or Genre choice closes the menu (§4). Orders:
  **Length** puts the longest first; shows are ordered by seasons, then episodes, most first; titles without
  a length come last. **Rating** puts the highest first, then by title; titles without a rating come last.
- **Grid:** poster cards 168 × 252 that wrap to the window width; each card shows the title and a subtitle:
  a film's year, or an empty line when the year is unknown; a show's "2 seasons" when it has seasons, or
  "8 episodes" (`N episode(s)`, including "0 episodes") when `seasons` is 0 (specials only). Titles in
  progress show 12 progress bulbs under the texts; the number lit is `clamp(round(12 × position / length),
  1..=12)` for a film (1 when the length is missing or zero) and `clamp(round(12 × watched / episodes),
  1..=12)` for a show (1 when there are no episodes or none were watched); `round` is half away from zero
  in integer arithmetic. An unwatched card shows the 9 px corner bulb and no progress bulbs; a watched card
  shows neither; an in-progress card shows the 12 bulbs and no corner bulb. The grid pitch is uniform: a
  cell is 252 + 50 = 302 px high (poster and two text lines), rows are 30 px apart (`grid-row-gap`), and the
  in-progress bulbs sit 8 px under the texts in that gap (5 px bulbs). The card's control is 315 px high so
  the whole card including its bulbs is clickable and focusable, while rows keep the 302 px pitch (`Grid`
  has one cell height) **[Call]**. A film without a year shows an empty line; a show always shows its
  seasons (`title-seasons`) or episodes (`title-episodes`, including "0 episodes" when it has no seasons
  and no episodes).
- **List:** rows with a 48 × 72 poster, title and genres, year, length, score and status. Title uses
  `Type.button` and genres `Type.card-subtitle`; columns are year (120 px), length (120 px), score (72 px,
  `Type.list-score`) and status (150 px). A film's length is `Xh YYm` with the minutes zero-padded and
  rounded to the nearest minute ("0h 45m" under an hour); a show shows its subtitle ("2 seasons" or its
  episodes) in the length column. Score is `NN%` from `rating_tenths`. Genres are joined with `", "` (no
  locale list separator exists in phase 1). Unknown year, length, score and genres are blank. In progress
  shows the 12 progress bulbs only; unwatched shows one lit bulb and "Unwatched"; watched shows "Watched"
  with no bulbs. A poster card rings only its artwork on focus; a list row rings the whole row.
- **Looking:** "Looking…" (`titles-looking`) in the note area only while no list has been loaded yet for
  that tab; the header keeps its title and controls and shows no count. Once a list exists, sorting,
  filtering, refresh and library-change reads keep the previous grid or list and count visible until the new
  answer arrives.
- **Focus when the list changes:** the focus stays on the same title, else it goes to the next one, else to the
  one before, else to the sort button. Nothing scrolls
  when the focused title moves out of view.
- **Empty library:** when the library has no films (or no shows): heading "No films yet" or "No shows yet"
  (`titles-empty-films`, `titles-empty-shows`), the existing empty-library text (`files-empty`: "Add a
  folder. Koma finds the films and shows in it and brings their artwork and details here."), and a primary
  **Add files** button (`files-add`, node `add-files`) that opens the Add files sheet (§3.1).
- **No matches:** when titles of that kind exist but the filters leave none: heading "No matches"
  (`titles-no-matches`), body "No films match these filters." or "No shows match these filters."
  (`titles-no-match-films`, `titles-no-match-shows`), and below the body on its own line a focusable
  **Clear filters** link (`titles-clear-filters`). It clears Show and Genre (and Synced in the finished
  product); after the new list arrives the note is gone and the focus moves to the sort button, else to the
  next entry.
- **Empty Synced (finished product only; hidden in phase 1):** "Nothing synced yet: films you sync from a
  media server for offline viewing appear here."
- **Accessibility and focus order:** a poster card is `accessible-role: button`, label = the title and
  description = subtitle line + state; a list row is `accessible-role: list-item`, label = title and
  description = its non-empty visible fields joined with `", "`. The progress bulbs are covered by that
  description and add no nested progress indicator. The sort button is `accessible-role: combobox`, label
  its visible text (sort and filters) with description `sort-description`; the grid and list buttons are
  labelled "Grid view" and "List view" with a checked state; loading, empty and no-match notes are plain
  text whose Add files and Clear filters actions are accessible buttons. Focus order is the header controls
  (sort, grid/list), then the grid or list, or the note and its action; Tab enters the grid or list at its
  first item and Shift+Tab at its last (§6).

### 2.3 Files
- Header "FILES", the count of sources ("1 source", "4 sources", "No sources"), primary small **Add files**. Without
  a source, the text of an empty library (§1) is below the header **[Call]**.
- **Sources** row: tiles (250 × 120) with the source icon in brass, a status dot and one status line; name and kind
  ("Folder") below. The line, and the dot, **[Call]**:

  | The source | Status line | Dot |
  |---|---|---|
  | has not been looked at yet | "Looking…" | unlit |
  | can be used | "118 videos" ("1 video", "No videos"): the video files it has | lit |
  | is being scanned | "Scanning…" | lit |
  | cannot be reached | "Not connected", and the icon is dimmed | unlit |
  | is an empty folder although Koma knows files of it | "No files found" | unlit |

  A new status changes this line only; the tiles stay where they are.
- **Favourite folders** row: shelf tiles with a starred folder glyph and the folder's name; not shown without one.
- **Folder page** (pushed): the folder's name as the title (at the source's root, the source's name), a breadcrumb
  (Files › source › folder) in which each entry but the last is a button, then up to three sections: **Folders** (tiles
  168 × 110, so they share the poster grid's columns, by name), **Films and shows** (poster cards in the grid of §2.2,
  in the order of their first file), and **Other videos**
  (rows for files whose name gives no clear title, shown by file name, with "No clear title in the name"; by name).
  Folders and other videos are sorted without regard to capitals, names that differ only there by their exact letters
  **[Call]**. A file with a
  clear title in its name is in Films or Shows as soon as it is scanned, with the title from its name and a placeholder
  poster; details and artwork follow when it is found online. When a search finds nothing for it, it stays there and is
  also listed for review (§2.4) **[Call]**.
  - A folder below a source has a round star button at the right of the title, **Add to favourites** or **Remove from
    favourites** **[Call]**.
  - A breadcrumb more than three folders deep shows the source, "…" and the last two folders **[Call]**.
  - When the source cannot be watched completely, the line "Koma checks this folder every hour." is below the
    breadcrumb.
  - Until anything about the folder is known, the page says "Looking…". If nothing is known to be in the folder and
    the disk has not listed it after 10 s, the page says "No answer from the disk" and "Koma could not read this
    folder. Go back and open it again to try once more." A list that arrives later takes the note's place. When a
    source that was not connected or had no files can be used again, the 10 s count from then **[Call]**.
  - A folder page opens with the focus on the first entry of its lists (folder, film or video). Without one it is on
    **Try again**, else on **Files** in the breadcrumb; the star gets it only when the user goes there. Lists that
    arrive while the focus is still where the page put it take it to their first entry **[Call]**.
  - The cards of **Films and shows** are those of §2.2: they lift on hover, ring their artwork on focus, and show the
    corner bulb or the progress bulbs. Choosing one does nothing until the detail pages exist **[Call]**.
  - Choosing a row of another video plays the video (§2.9); the rows light up under the pointer **[Call]**.
  - The rows of **Other videos** show no picture size yet (roadmap, phase 1) **[Call]**.
  - Names of sources, folders and files are shown as they are, on one line: a control character or a line break becomes
    a space.
  - When the lists change, the focus stays on the same entry, else it goes to the next one, else to the one before.
- **Source not connected:** "Travel drive isn't connected" and "Connect the drive to this computer, then try again.
  Its films stay in your library while it's away." **Try again**, **Remove source** (confirm sheet). **Try again** looks
  at the source again; if it is still the same 3 s later, the toast says "Travel drive is still not connected". Pressing
  it again within those 3 s looks again, but starts no second wait **[Call]**. When the source is removed, Koma leaves its
  folder pages and the toast says "Removed Travel drive" **[Call]**.
- **No files found** (an empty folder where Koma knows files): "No files found" and "Koma finds no files in Films. If
  it is on a drive, connect the drive and try again. Its titles stay in your library until you remove the source." with
  the same two buttons; the toast says "Koma still finds no files in Films" **[Call]**.
- **Empty folder:** a large prohibited glyph, "Empty folder", "Videos you put in this folder appear here after
  the next scan." Local images become artwork only when they have a recognised artwork name (design doc §8.4).

### 2.4 Library (from ⋯ → Manage library, or the Library tile)
"Last updated 2026-12-30 09:12 UTC" (omitted before the first scan); three stat panels (counts in `type-stat`, brass)
for Films, Episodes, Other videos;
when Koma is not sure about titles, a row "4 titles need review" ("Koma is not sure which titles these are") that opens the list
(plain non-interactive text until the review page is built; hidden when the count is 0; row wording and place **[Call]**);
one group per source with a check row per folder (include in library, including left-out folders with no files);
a "Show Library on Home" check row (added with Home customisation);
primary **Scan for changes** (bulb spinner while any scan runs or a requested connected source has not finished; never while
a scan is stuck; away or empty sources do not hold it; when no source is connected a toast says so at once) and ghost
**Refresh metadata** (confirm sheet). After a scan finishes, a toast reports files rather than films:
"Scan finished: 3 new files, 1 missing", "Scan finished: nothing new", "Scan finished: could not read everything" when
incomplete, "Travel drive does not answer" when away, or "Travel drive cannot be read right now" when unavailable while
still connected.

**Titles that need review** (a page of its own, pushed **[Call]**): the titles of which Koma is not sure, and those with a clear name for
which a search found nothing **[Call]**; one that was not searched yet, as in offline mode, is not listed. Header "REVIEW" with the count, then a row per title: the title and year from the file name,
and the file name. Koma never guesses: until the user chooses, such a title keeps the name from its file and a placeholder poster.
A row opens **Search metadata** (§3). A candidate takes the title off the list, with the toast "Details saved for Moons". "None"
takes it off too, with "Kept the file's details for Moons", and it stays off after later scans **[Call]**. The focus then goes to the
next title, else to the one before, else to the back button. An empty list says "Nothing to review", and the row on the Library page is gone.

### 2.5 Search (top bar Search, or `/`)
A large field in `type-search` with a magnifier, underlined (brass when focused), placeholder "Films, shows,
people"; **Library | Synced** and the result count. Empty field: **Recent searches** chips and a "Try one of these"
row. Results update as you type, grouped in rows: Films, Shows, Episodes ("Static Bloom, S2 E4"), People
(opening a person searches for them). No results: "Nothing matches “…”. Check the spelling, or search for a
person, a genre or a year."

### 2.6 Film detail: the one-sheet
- Backdrop at 50% opacity in the top right, shaded into the page colour.
- Left: the **poster** (380 × 570) with the title set over its foot, like a printed one-sheet.
- Right: title (`type-detail-title`), italic tagline, a spec row (Released, Runtime, Rated, Picture, Sound),
  scores (TMDB %, IMDb, Critics %, Audience % — only those available, design doc §8.5), overview clamped to
  three lines with **More**/**Less**, actions, then the **billing block**: "A Halvorsen picture", cast (first two
  bold), music, editor, "directed by" (bold), set upper case in `type-billing` (built as one text item per name or
  phrase in a wrapping row, which keeps the tracking and both weights; see [slint-mapping.md](slint-mapping.md)).
- Actions: primary **Resume from 1:23:50** / **Play** / **Play again**, ghost **Trailer**, round **Mark as watched**
  (filled brass when watched), **Favourite**, **Add to playlist** (popup with playlists and New playlist…),
  **More** (item menu, §4).
- Below: **Cast and crew** (72 px circles with initials until photos load, name, role), **More like this**
  (posters), and the technical footer: source and file path, then size, video codec, dimensions, audio,
  bitrate and frame rate.
- Below 1240 px wide: poster 300 × 450 and title 84.

### 2.7 Show detail
Same one-sheet. Title at 84; the tagline line reads "Season 2, episode 4: Interference"; the spec row shows the
episode's runtime, air date, certificate, picture and genres; the overview is the episode's. **Episodes** row:
heading, **Season 2 ⌄** button (popup "Select season" with ticks and episode counts), cards (240 × 135) with
progress bulbs, "4. Interference" and length; the selected episode has a brass ring and drives the header;
the play hint plays it. Then Cast and crew and the technical footer.

### 2.8 Settings (⋯ → Settings, Ctrl+,)
On macOS the shortcut is ⌘,.

Left: "SETTINGS" and categories with icons (selected: brass-tinted fill, brass icon). Right: pane title and
grouped rows (title, one-line explanation, control on the right).
- **General:** language, start tab, check for updates.
- **Appearance:** **Page colour** (App colour | From artwork), **Motion** (Full | Reduced), rotate the featured
  film, Edit Home.
- **Playback:** skip interval, play next episode automatically (10 s countdown), resume behaviour, hardware
  decoding, match display frame rate.
- **Subtitles:** live preview over artwork, default language, size (Small, Medium, Large), colour (White,
  Yellow), background box.
- **Audio:** output device, preferred language, passthrough (experimental), night mode (left out of phase 1, not defined yet).
- **Library:** sources with status, scan schedule, local artwork names only, Add files, Manage library.
- **Metadata:** language, provider keys (built-in TMDB and Fanart.tv keys unless the user adds one, MDBList with the user's own; keys stored in the
  system keychain), and an **Offline mode** switch:
  "Stops every request to online services. Your own folders and servers keep working." (place and wording **[Call]**;
  the only category and row shown until later pull requests add the rest)
- **Keyboard and gamepad:** the shortcut list (§6).
- **About:** KOMA mark, version, MIT licence, "Koma never sends usage data anywhere…", Slint's **AboutSlint**
  widget, **Third-party notices** ([ADR-0003](../adr/0003-slint-ui-with-skia-wgpu.md), [ADR-0018](../adr/0018-no-telemetry.md)).

### 2.9 Player
- Slides in from the right (`motion-player`); video letterboxed on black. **Ambient light** fills the bars with a
  soft glow from a 48 × 24 copy of the current frame (Off, Subtle, Balanced, Vivid, Max).
- The video, its subtitles and the ambient light are drawn by Koma's renderer into the picture the interface
  shows ([ADR-0025](../adr/0025-video-and-ui-composition.md)); the glow is rendered there by a shader.
- **Glass over the video** uses the same backdrop blur and tint as everywhere else
  ([theme tokens §3](theme-tokens.md#3-materials-shades-and-scrims)), as in the mock-up. In phase 1 its backdrop is the video frame blurred once
  per video frame, with the player shades redrawn over it (ADR-0025). A later HDR mode may draw it differently.
- **Top:** round back button, title in `type-section` upper case with a subtitle line (year and genres, or
  "Season 2, episode 4: Interference"); right: **Subtitles**, **Audio**, **Chapters**, **Playback settings** (gear).
  The row leaves room for the window buttons (§1).
- **Title bar:** the top 68 px of the player (the height of the top bar) move the window as the top bar does, also
  while the controls are hidden: dragging moves it and a double click maximises or restores it; in full screen neither
  does anything. A single click there does nothing, so that a double click never also plays and pauses. The back button
  lies on it as on the top bar: a click goes back, and a drag that begins on it moves the window and is no click. The
  window buttons work as elsewhere, and the pointer over any of them wakes the controls.
- **Bottom:** scrub bar (2 px rail, 4 px while hovered or dragged; buffered part lighter; played part brass; ivory
  knob) with **chapter bulbs** that light once passed; elapsed time and "−remaining" below. Controls row:
  volume (icon; slider opens on hover or focus) at the left; back 10 s, previous chapter, **play/pause** (64 px
  brass circle), next chapter, forward 10 s in the centre; picture in picture and full screen at the right.
- **Scrub preview:** hovering the bar shows a 256 × 128 thumbnail with the chapter name and time.
- **Controls hide** after 3 s without input while playing (`motion-hud`), the cursor hides; subtitles move down.
  (Koma hides the cursor through the window itself: Slint applies a cursor change only on the next pointer event.)
- **Subtitles:** bottom centre, `type-subtitle` at the 1080-line reference scaled with the video rectangle height, white (`subtitle-white`) or yellow (`subtitle-yellow`) with a 5 px (`subtitle-outline`) outside stroke, or a `subtitle-box` box (Settings; padding from the outline width). They are drawn by Koma's renderer with the video; the Settings preview draws the same style with Slint text.
- **Menus** (glass, open under their button): Subtitles (Off, tracks, **Get more…**), Audio (tracks), gear:
  Subtitles ›, Audio ›, Playback speed › (2×, 1.75×, 1.5×, 1.25×, Normal, 0.75×, 0.5×, 0.25×), Volume boost ›
  (+300% … +50%, Off), Ambient light ›, Playback stats ›, **Advanced options…**.
- **Options sheet** (glass, two panes): **Video:** zoom (Normal, Crop, Stretch), aspect ratio (Auto, 4:3, 16:10,
  16:9, 1.85:1, 2.00:1, 2.35:1, 2.39:1, 2.40:1), vertical shift (Top, None, Bottom), playback speed (− slider +),
  upscaling (Auto, Max, High (4K), Normal (HD), Off), ambient light, playback stats. **Audio:** tracks, volume
  boost, audio delay (− slider +). **Subtitles:** tracks, **Get more…**, size, colour, subtitle delay.
- **Chapters panel** (glass, right, 380 px): a close button, numbered chapters with thumbnails and start times;
  the current one in brass; choosing one jumps and plays. The close button, Esc, the Chapters button or a click
  on the picture closes it. While it is open, the controls, subtitles and Up next move left so nothing is hidden
  under it.
- **Playback stats** (glass, top left): Compact = container, video (codec, SDR/HDR, size, frame rate, bit depth),
  audio, position; Full adds display, decoder path, buffer and dropped frames.
- **Feedback chips** (glass): "−10 s"/"+10 s" left or right of centre; volume in the centre with ten bulbs and
  the percentage.
- **Pause card:** 3 s after pausing, bottom left above the controls: "Paused" in brass, the title in
  `type-pause-title`, the description, and "1:30 left, ends at 21:40".
- **Up next** (shows): in the last 22 s, a glass card bottom right with the next episode's still, "S2 E5, Dead
  Air", ten countdown bulbs, **Play now** and **Cancel**; it plays the next episode when the current one ends.
- **Picture in picture:** the video moves to a small separate OS window; the main window shows "Playing in a
  separate window" and **Return to this window**.

**Until pull request 11** the player shows only what already works (mock-up: Player, phase 1) **[Call]**:
- **Controls:** the back button, the title and subtitle line, and play/pause, in the places given above. Everything
  else of this section stays hidden. Play/pause has the focus when the player opens.
- **Input:** Space or K plays or pauses, ← and → skip 10 s, Esc or Backspace closes the player, and ↑ and ↓ move
  the focus (they change the volume once it is there). A click on the picture below the title bar plays or pauses,
  also while the controls are hidden. Hidden controls take no click. A held Space or K plays or pauses once and a held arrow goes
  on skipping; a held Esc or Backspace goes back once from the player, not on through the pages below.
- **Window buttons** (§1) hide and show with the controls. A tooltip of a control goes when the controls hide,
  and the focus goes from the back button to play/pause, so that Enter does not close the player unseen.
- **Skipping:** the first press seeks at once. Each further press within 300 ms of the one before adds 10 s to the
  target and shows the picture near it; 300 ms after the last press the player seeks to the target exactly.
- **Closing:** the video pauses and its position is saved at once. The last picture slides out with the screen, and
  playback stops when the slide has ended (`motion-player`; at once with reduced motion).
- **Loading:** while a film opens, the screen is black and shows the back button and the title. After 500 ms of
  opening, or of waiting for data or a seek, the bulb spinner takes the place of play/pause. No spinner before that.
- **Error:** when a video cannot be opened or played, the player closes and the toast says "This video cannot be
  played".

## 3. Sheets
All sheets: scrim `scrim-modal`, panel `velvet` (glass over the player), radius 18, title in `type-sheet-title`
with a round close button, fade + scale from 0.92 (`motion-sheet`), and the same animation in reverse when closing.
A long title wraps, and the close button stays beside its middle.
Esc or a scrim click closes. Focus stays inside the open sheet. A sheet takes at most 86% of the window's height; what
does not fit scrolls below the title, with a thin bar at the right, and the focused element scrolls into view.
No sheet has a hairline around it, a glass one neither; menus, toasts and tooltips have one.

1. **Add files** (920 × 640, two panes). Left: "Add files", From a URL, Downloads, Saved shares (each source),
   **Add a source** (selected), storage bar "412 GB available on this computer". Right: "Add a source" — "Koma reads
   your videos where they are. Nothing is copied." — groups: On this computer (Folder, External drive), Network
   shares (SMB, NFS, WebDAV, SFTP, FTP), Media servers (Jellyfin, Emby, Plex, UPnP/DLNA), Cloud services. Choosing
   **Folder** opens the system folder dialog; then a form asks for a non-empty editable **Name** (pre-filled from the
   folder name), shows the read-only path, and offers **Cancel** and **Add**. On success the sheet closes and a toast
   says "Films added. Looking for videos." Where no folder dialog exists, "Koma can’t add folders on this system yet."
   stands in place of **Folder**. Picking a network share slides in its form (`motion-sheet-level`): name, address,
   user name, password, Remember password (system keychain), **Cancel**/**Connect**; while connecting, a bulb spinner
   and "Connecting to nas.local…"; on success the sheet closes and a toast says "Living room NAS added. Looking for videos."
2. **Edit Home** (560 wide): "On Home" rows with a red remove button, a show/hide switch and a drag handle
   (drag to reorder); "More rows" with green add buttons; full-width **Reset to default**. Home updates live.
3. **Search metadata** (from the item menu, or from a title that needs review, §2.4): file path, search field with the title and a language select,
   "None — use the details embedded in the file", candidates (poster, title, year, overview); the current match
   has a brass check, and a title that needs review has none.
4. **Confirm** (480 wide): question as title, consequence in plain words, **Cancel** and the action named exactly
   ("Refresh", "Remove"). Closing it in any way is **Cancel**. The two questions, their words **[Call]**:
   - **Remove source**, "Remove Travel drive?": "Its films and shows leave your library. The files on the drive are not
     touched, and Koma remembers what you watched. Its favourite folders and your choice of folders are forgotten."
     **Remove**. A name of more than 80 characters is cut and ends in "…", so that the buttons stay on the sheet.
   - **Refresh metadata**, "Refresh all metadata?": "Koma asks again for the details of the films and shows it found
     online, and gets artwork that is missing or new. What you see now stays until the answers arrive, and your watch
     history is kept." **Refresh**.
5. **About**, **Third-party notices**, **Add your key** (masked field; stored in the system keychain).
6. **Get more subtitles** (glass, over the player): search field, language select, results (language, release
   name, how it matches, rating, downloads, **Use**).
7. **First start notice** (480 wide), shown once, over the empty Home after the splash: "Titles are looked up online", "Koma looks up
   your films and shows at TMDB and gets more artwork from Fanart.tv. It sends titles, years, catalogue ids and your language, never
   your files. To stop this, turn on Offline mode in Settings, Metadata.", ghost **Open Settings** (opens Settings at Metadata) and primary
   **OK**. It informs and does not ask: closing it in any way counts as seen, and only then does Koma ask online. It does
   not come back. While another sheet is open, such as database recovery, it waits and comes after that one. The owner asked for one
   notice that names the services and shows how to turn them off; the sheet, its wording and its buttons are a **[Call]**. What it says
   is sent has to match the [privacy statement](../privacy.md).
8. **Database recovery** (480 wide), shown in place of the splash when `user.db` is damaged or missing and backups exist:
   "Your Koma data is damaged" or "Your Koma data is missing", a plain explanation of the options, **Quit**,
   **Start empty**, and primary **Restore backup** (omitted when no usable backup exists). Closing the sheet with Esc,
   the scrim or the close button quits without changing anything. After restoring, a toast reports the backup number and date.

## 4. Menus, tooltips and toasts
- **Menus** are glass popups (radius 14, 240–340 wide) that fade in and drop 4 px (`motion-menu`) and fade out
  when they close. Items: icon,
  label, optional hint or value, tick column for exclusive choices and on/off items (Loop), caret for submenus. A menu
  or submenu opens with the focus on the ticked choice, else on its first item; an on/off item that is ticked does not
  count. Choosing an action closes the menu, except in the sort menu's list of orders: there it stays open, the tick
  moves and the focus stays. The line under the pointer is filled (`surface-hover`), or the focused one once a key is
  used: a menu opened with the pointer starts without a filled line. **Submenus open in
  place**: the list slides sideways and gains a back row with the submenu's name. Arrow keys move, → or Enter
  opens a submenu, ← or Esc goes back, with the focus on the item that opened the submenu, Esc closes. A menu that is longer than the window has room for, such as a
  select with many options, ends 8 px from the window's edges and scrolls inside, with a thin bar at the right; the
  focused line scrolls into view.
- **The wheel** over an open menu or sheet, or over the page around it, never scrolls the page below.
- **Item menu** (⋯ on detail, right-click, Menu key or Shift+F10 on a card): Play/Resume, Mark as watched/unwatched,
  Add to playlist ›, Loop, Rate ›, Edit metadata…, Show in file manager, and for titles in progress "Remove from
  Continue watching" (red).
- **Tooltips** name icon-only buttons after 600 ms of hover, centred under the button (Koma's own tooltip; Slint's
  built-in one has a fixed 500 ms delay at the pointer).
- **Toasts** are glass pills at the bottom centre with a brass check, the outcome in the past tense ("Marked as
  watched") and **Undo** where the action can be undone; they leave after 4 s.
  Additional source, refresh, and error toasts (**[Call]**):
  - Removal: "Removed {name}"
  - Refresh: "No titles to refresh", "Refreshing metadata for {count} title…" / "Refreshing metadata for {count} titles…" (counts films, shows, and episodes, never "films"), or "Can’t refresh metadata right now."
  - Watch limit: "Koma can’t watch {name} for changes and checks it every hour." (or "Koma can’t watch this folder for changes and checks it every hour.")
  - Persistence and damage: "Koma couldn’t save that change.", "Koma couldn’t save changes to the library.", "Koma’s library database looks damaged and will be checked at the next start."
  - Folder picker refusals: "Koma couldn’t open the folder dialog.", "That folder’s path isn’t valid Unicode.", "Koma can’t add the whole system as a source.", "That folder is already inside {name}." (or "another source"), "That folder already contains {name}." (or "another source"), "Koma can’t read that folder."

## 5. Components
- **Buttons:** primary (brass fill, ink text, pill), ghost (`surface-control` + hairline), danger (`negative`), small
  variants 38 px; round icon buttons 48 px (detail) and 40 px (bars); the round
  close button of sheets and panels (36 px) has no hover fill of its own.
- **Segmented control:** pill track with a brass thumb that slides to the chosen option (200 ms `ease-out-quart`).
- **Switch:** 44 × 26, brass when on; **check box:** 22 px rounded square, brass when checked.
- **Slider:** 3 px rail, brass fill, 16 px ivory knob. **Field:** 44 px, radius 10, brass inner border when focused.
- **Select:** pill with value and caret; opens a menu of options.
- **Focus ring:** 2 px brass, 3 px outside every focusable element, round only where the element is. Cards ring their artwork only, although all of a card can be clicked; text fields
  show focus on their container (the field's brass border, the search underline), never as a box around the text.
- **Card:** the picture and the lines below it are one button: a click anywhere on it opens the title. While the pointer is
  on a poster card, also on its lines, the picture rises by 3 px (`motion-hover`).
- **Row buttons:** while the pointer is over the items of a row that has more of them on a side, a round button (40 px, a
  caret, `surface-picture-button` with a hairline) shows at that end of the row, centred on the page margin and on the
  height of the pictures. It fades (`motion-hover`). There is none at an end that is reached, nor when all items fit. A
  click scrolls by about a page of whole items: to the right, the first item that did not show whole becomes the first
  one; to the left, the item before the first whole one becomes the last. No item is left out, and quick clicks add up. A
  double click never opens the card below or gives it the focus, also when the first click makes the button go. The buttons have no blur:
  a page keeps its content as one picture while a sheet or menu covers it, and glass in it would be wrong. They have a
  tooltip ("Scroll left", "Scroll right"), which is also their accessible label.
- **Artwork:** placeholder is `room-from(wash)` (`mix_room_rgb(wash)`: 40 % wash, 60 % house) when the card
  has a wash, else `velvet`; then the image fades in (`motion-artwork`). `Card.blurhash` is not decoded or
  drawn yet (a later state may use it).

## 6. Input
One focus engine for keyboard, gamepad and remotes ([ADR-0013](../adr/0013-input-model-and-focus.md)): arrow keys
move focus to the nearest control in that direction and scroll it into view; Tab enters a row or grid at its first item and
Shift+Tab at its last one, however it is scrolled; in a row, → on the last item and ← on the first one stop there, however
the rows around it are scrolled, and bring that item back into view if it was scrolled away; only ↑, ↓ and Tab leave a row. A grid
whose items all fit in one row counts as a row; → from a control outside a row that leads to a row goes to
its first item and ← to its last one; Enter activates; Esc or Backspace goes back or closes the top layer; `/` opens Search; Ctrl+, (⌘, on macOS) opens Settings; Shift+F10 or the Menu key
opens the focused card's menu. The mouse's back button does what Esc does, wherever the pointer is: it goes back one page or
one level of a menu, or closes the top layer. Its forward button does nothing. Player: Space or K play/pause, ←/→ skip, ↑/↓ volume, F full screen, M mute, C subtitles,
I playback stats. In the player Space plays or pauses whatever has the focus, and Enter activates the focused
button. Gamepad: stick or D-pad moves focus, A selects, B goes back.

**Rows with the pointer:** a sideways swipe on a trackpad, the wheel with Shift held, and the row buttons (§5) scroll a
row. The wheel without Shift, or a swipe that goes more up or down than sideways, scrolls the page, also over a row and
over its buttons. **Exception:** every other control can be reached by keyboard and gamepad, but the row buttons are for the
pointer only. They never take the focus: the arrow keys and Tab already go through the items and scroll the row, and two
more stops in every row would only be in the way.

## 7. Responsive behaviour
Rows scroll horizontally (§6); grids wrap to the window width; the hero title scales with the window width (84–132)
and the hero height with the window height; the detail page uses the smaller poster and title below 1240 px.
The minimum window is 960 × 600.

## 8. Motion summary
Push/pop 240 ms, tab crossfade 240 ms, sheets 260 ms, sheet levels 220 ms, menus 100 ms, artwork 100 ms, hover
150 ms, player 450 ms, player controls 300 ms, hero crossfade 700 ms, page colour 900 ms, hero rotation 10 s.
Easings: [theme tokens §8](theme-tokens.md#8-motion). With reduced motion every animation is off and changes are instant.
