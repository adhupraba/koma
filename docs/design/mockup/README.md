# Koma interactive mock-up (Marquee)

The visual reference for Koma's [design source](../README.md): every screen, sheet, menu and the player, with
their transitions. It implements the [UI spec](../ui-spec.md) and [theme tokens](../theme-tokens.md) in HTML/CSS/JS
using only techniques that map directly to Slint 1.19 ([slint-mapping.md](../slint-mapping.md)). All titles,
people, files and artwork are fictional.

## Open it
1. From this folder, download the stand-in video once (public domain, see below; video files are git-ignored):
   ```sh
   curl -L --create-dirs -o media/views-from-space-1080p.webm \
     "https://upload.wikimedia.org/wikipedia/commons/transcoded/f/f5/%27Home%27_-_4K_Views_from_Space.webm/%27Home%27_-_4K_Views_from_Space.webm.1080p.vp9.webm"
   ```
2. Open `index.html` in Chrome, Edge or Firefox. Fonts and icons load from the web, so an internet connection
   is needed.
3. Use the **Mock-up** button (top right) to jump to any screen, sheet or menu, or to switch the page colour,
   the motion setting and the window buttons (Windows, Linux or macOS; by default your own system's).

## Screens and overlays
- **App:** splash, Home (featured film with description, Continue watching, Favourites, Recently added,
  Genres, Unwatched), empty Home, Films and Shows (grid and list, sort, filter, Synced), Files, folders,
  disconnected source, empty folder, Library, titles that need review, Search (recent, results, no results), film detail, show detail
  with season picker and episodes, Settings (nine sections).
- **Sheets:** Add files (source list, share form, connecting), Edit Home, Search metadata, confirm, the notice at the first start, database recovery, About,
  third-party notices, API key, Get more subtitles.
- **Menus:** app menu, sort and filter (with submenus), card context menu (right-click or Menu key),
  season picker, playlists, select lists, tooltips, toasts.
- **Player:** controls that hide after 3 s, chapter bulbs on the scrub bar, scrub preview thumbnails,
  subtitles, subtitle and audio menus, gear menu with submenus, Options sheet (video, audio, subtitles),
  chapters panel with thumbnails, playback stats, volume and skip feedback, pause card, Up next with a bulb
  countdown (shows), picture in picture, full screen, ambient light around letterboxed video. "Player, phase 1"
  (playing, loading, error) is the player as it is until pull request 11 (UI spec 2.9).

## Page colour
By default the top of each Home and detail page takes its colour from the featured or opened title's
artwork, and fades between titles. Settings → Appearance → Page colour (or `&bg=app`) keeps Koma's own
house colour instead.

## Keyboard
Arrow keys move focus between controls; Enter activates; Esc or Backspace goes back or closes; `/` opens
Search; Shift+F10 or the Menu key opens a card's menu; Ctrl+, opens Settings. In the player: Space plays or
pauses, ← → skip, ↑ ↓ change volume, F full screen, C subtitles, I playback stats, M mute.

## Rows
A row scrolls by a sideways swipe on a trackpad, by the wheel with Shift, and by the round left and right buttons that show
at its ends while the pointer is over it. With the arrow keys, → on its last item and ← on its first one stop there, also in
a grid with a single row; ↑ and ↓ change rows.

## URL parameters
`screen=<name>` opens a screen directly (the names are in the Mock-up menu, for example `film:lantern`,
`player-menu`, `sheet:add-share`); `bg=app|art`; `reduced` (reduced motion); `t=<seconds>` (player start);
`feature=<id>` (Home's featured film); `os=windows|linux|macos` (window buttons); `shot` (no transitions and no Mock-up button, for screenshots).

## Video
"'Home' – 4K Views from Space" by NASA Johnson, from
[Wikimedia Commons](https://commons.wikimedia.org/wiki/File:%27Home%27_-_4K_Views_from_Space.webm), licensed
**public domain** there (checked 2026-12-01). The 1080p transcode is 2:00 aspect, 160 s long and has no audio
track. It stands in for every title the mock-up plays.
