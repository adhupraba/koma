# Koma design source

Koma's interface is the **Marquee** design: a cinema house at showtime. Warm plum-black rooms, velvet
surfaces, ivory type in a tall condensed display face, one brass accent, and marquee **bulbs** that light up to
show progress, new titles, the current item and time left. The owner locked this design on 2026-12-01
([ADR-0024](../adr/0024-marquee-visual-design.md)).

## What is authoritative

| Document | What it defines |
|---|---|
| [ui-spec.md](ui-spec.md) | Every screen, sheet, menu and the player: layout, content, behaviour, input and motion. The contract. |
| [theme-tokens.md](theme-tokens.md) | Colours, page colour from artwork, materials, type, sizes, radii, motion and bulbs; the Slint `theme/` globals mirror it. |
| [mockup/](mockup/README.md) | The interactive mock-up: every screen and transition, clickable, with a real video in the player. The visual reference. |
| [slint-mapping.md](slint-mapping.md) | How each technique maps to Slint 1.19.1, with source references, and what Koma supplies itself. |
| [screens/](screens/) | Stills of the mock-up for quick viewing (below). |

If the spec and the mock-up disagree, the spec wins and the mock-up is fixed in the same change. A new screen
or state is added to both before it is built. The mock-up may only use techniques listed in
[slint-mapping.md](slint-mapping.md).

## Open the mock-up
See [mockup/README.md](mockup/README.md): download the public-domain stand-in video once, then open
`mockup/index.html` in Chrome, Edge or Firefox. The **Mock-up** button (top right) jumps to any screen.

## Screens
Stills of the mock-up at 1470 × 956 (all titles, people and artwork are fictional placeholders).

| | | |
|---|---|---|
| ![Home](screens/01-home.webp) | ![Home, empty library](screens/02-home-empty.webp) | ![Films, grid](screens/03-films-grid.webp) |
| Home | Home, empty library | Films, grid |
| ![Films, list](screens/04-films-list.webp) | ![Film detail (one-sheet)](screens/05-film-detail.webp) | ![Show detail](screens/06-show-detail.webp) |
| Films, list | Film detail (one-sheet) | Show detail |
| ![Search results](screens/07-search.webp) | ![Files](screens/08-files.webp) | ![Settings, Appearance](screens/09-settings.webp) |
| Search results | Files | Settings, Appearance |
| ![Add files sheet](screens/10-add-files.webp) | ![Edit Home sheet](screens/11-edit-home.webp) | ![Sort menu](screens/12-sort-menu.webp) |
| Add files sheet | Edit Home sheet | Sort menu |
| ![Player](screens/13-player.webp) | ![Player gear menu](screens/14-player-menu.webp) | ![Player options sheet](screens/15-player-options.webp) |
| Player | Player gear menu | Player options sheet |
| ![Chapters panel](screens/16-player-chapters.webp) | ![Up next](screens/17-player-up-next.webp) | ![Pause card](screens/18-player-paused.webp) |
| Chapters panel | Up next | Pause card |

Window buttons (top bar, film page) on Windows, Linux and macOS:

![Window buttons on Windows, Linux and macOS](screens/19-window-buttons.webp)

The other stills show the Windows buttons. To refresh the stills, open each screen with `mockup/index.html?shot&os=windows&screen=<name>` (names are in the Mock-up
menu) and capture the window at 1470 × 956. Chrome's `--virtual-time-budget` mode does not finish seeks on a
paused video, so capture player screens in real time.
