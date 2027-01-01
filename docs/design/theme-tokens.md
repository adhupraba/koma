# Theme tokens (Marquee)

> Catalogue of Koma's design tokens for the **Marquee** design ([ADR-0024](../adr/0024-marquee-visual-design.md)).
> Implementation: Slint globals in `crates/koma-ui/ui/theme/` ([ADR-0007](../adr/0007-centralised-theme-tokens.md)):
> `Palette`, `Type`, `Space`, `Size`, `Radius`, `Elevation`, `Motion`, `Icons`. Components use **only** these
> tokens (enforced by `cargo xtask lint-tokens`). The [mock-up](mockup/README.md) uses the same values; its CSS
> variable is given where one exists. Units: Slint logical px.

## 1. Palette

A cinema house at showtime: warm plum-black rooms, velvet surfaces, ivory type and one brass accent.

| Token | Value | Mock-up CSS | Use |
|---|---|---|---|
| `house` | #1A0F14 | `--house` | window and page background (Koma's own colour) |
| `room` | runtime, see §2 | `--room` | page colour taken from artwork; equals `house` when "App colour" is chosen |
| `video-black` | #000000 | — | background of the player, around the video |
| `velvet` | #2A1820 | `--velvet` | sheets, tiles, artwork placeholders |
| `velvet-raised` | #3A2230 | `--velvet-2` | top of tile gradients, raised surfaces |
| `velvet-high` | #4A2C3C | `--velvet-3` | cast placeholder faces |
| `tile-fill` | 160°, `velvet-raised` → `velvet` | — | tiles without a picture: sources and folders |
| `surface-control` | `ivory` @ 6% | — | fields, chips, segmented controls, select buttons, ghost buttons (8%) |
| `surface-hover` | `ivory` @ 5–14% | — | hover fills on rows, icon buttons and menu items |
| `surface-round` | `ivory` @ 5% | — | round buttons of detail pages |
| `surface-bar-button` | `house` @ 45% | — | round buttons of the top bar |
| `surface-picture-button` | #22131A @ 82%; hover #403235 @ 84% (`surface-picture-button-hover`: `ivory` @ 12% over it) | `--glass-strong` | the left and right buttons over a row's pictures; the tint of `glass-strong`, without blur |
| `switch-off` | `ivory` @ 16% | — | track of a switch that is off |
| `slider-rail` | `ivory` @ 20% | — | rail of a slider |
| `scroll-bar` | `ivory` @ 18% | — | scroll bar of pages, sheets and menus |
| `line` | `ivory` @ 12% | `--line` | hairline borders and separators |
| `line-strong` | `ivory` @ 22% | `--line-2` | stronger outlines, scrub rail base |
| `corner-bulb-ring` | `house` @ 55% | — | ring around the corner bulb of an unwatched poster card |
| `text-primary` | #F4E9D8 (ivory) | `--ivory` | titles, labels |
| `text-body` | #E8DCCB | `--ivory-2` | descriptions and long text |
| `text-secondary` | #B9A796 (dust) | `--dust` | meta, subtitles, captions |
| `text-tertiary` | #8E7D70 | `--dust-2` | placeholders, decorative only |
| `accent` | #E8B04B (brass) | `--brass` | primary buttons, links, lit bulbs, focus ring, checkmarks, selected states |
| `accent-hover` | #F0BE60 | — | hovered accent fills |
| `accent-deep` | #B9852C | `--brass-deep` | pressed accent, accent on light areas |
| `on-accent` | #2A1408 (ink) | `--ink` | text and icons on accent fills |
| `on-negative` | #2A0D08 | — | text on `negative` fills |
| `on-negative-caption` | #FFFFFF | — | the icon of the flat close button on its `negative` hover fill |
| `bulb-off` | `accent` @ 18% | `--bulb-off` | unlit bulbs |
| `bulb-off-on-accent` | `on-accent` @ 22% | — | unlit bulbs in a spinner on `accent` fills |
| `bulb-off-on-negative` | `on-negative` @ 22% | — | unlit bulbs in a spinner on `negative` fills |
| `positive` | #86BE84 | `--go` | add buttons (Edit Home) |
| `negative` | #E2705F | `--stop` | remove, destructive actions, close caption hover |
| `subtitle-white` | #FFFFFF | `--subtitle-white` | player subtitle text, White (spec §6.5) |
| `subtitle-yellow` | #FFE27A | `--subtitle-yellow` | player subtitle text, Yellow (spec §6.5) |
| `subtitle-outline` | #000000 @ 85% | `--subtitle-outline` | player subtitle 5 px outside stroke (spec §6.5) |
| `subtitle-box` | #0C0609 @ 75% | `--subtitle-box` | player subtitle background box; padding from the outline width (spec §6.5) |

## 2. Page colour from artwork (`room`)

When Settings → Appearance → Page colour is **From artwork** (the default), the top of Home and of detail
pages takes its colour from the featured or opened title:

- `room` = artwork mid colour `.mix(house, 0.4)` → 40% artwork, 60% house, mixed in sRGB (Slint `Color.mix`).
  The artwork colour is chosen once, when the artwork is imported, and stored with the item.
- A wash fills the top of the page with `room` and fades to `house` over 1700 px; it scrolls with the page.
  Hero and backdrop shades fade into `room`, so artwork edges never show.
- Changing title animates `room` with `motion-room`. Grids, Files, Library, Search and Settings use `house`.
- The animation lives on a colour property of the page component: a Slint global cannot hold animations, so
  `Palette.room` only holds the target value.

## 3. Materials, shades and scrims

| Token | Value | Use |
|---|---|---|
| `glass` | #2A1820 @ 62% + `backdrop-blur: 24px` + 1 px `line` | menus, toasts, tooltips, player chips, chapters panel, Up next, stats |
| `glass-strong` | #22131A @ 82% + `backdrop-blur: 24px` | sheets over the player, tooltips |
| `glass-bar` | `house` @ 70% + `backdrop-blur: 20px` + bottom `line` | top bar once the page scrolls under it |
| `scrim-modal` | #0C0609 @ 62% | behind sheets |
| `nav-dim` | `house` @ 55% | over a page that another one covers (`motion-nav`) |
| `shade-hero` | `room` 100% → 0% left to right (0–82%), plus 90% → 0% over 22–64% and 100% → 0% from the bottom (0–40%) | hero artwork into the page |
| `shade-backdrop` | `room` left 0–55% and bottom 0–60% over the backdrop at 50% opacity | detail pages |
| `shade-player-bottom` | #0A0508 @ 88% → 0% over the bottom 34% | player controls |
| `shade-player-top` | #0A0508 @ 70% → 0% over the top 18% | player title |
| `wash-genre` | `house` @ 62% over the genre backdrop | genre signs |
| `ambient-subtle` | 0.3 | ambient light level Subtle: opacity of the glow in sRGB-encoded values ([step 5 design §7.5](../superpowers/specs/2026-12-13-koma-render-step5-design.md#75-ambient-light)) |
| `ambient-balanced` | 0.5 | ambient light level Balanced |
| `ambient-vivid` | 0.75 | ambient light level Vivid |
| `ambient-max` | 1.0 | ambient light level Max (Off is no glow) |
| `focus-ring` | `accent`, 2 px, 3 px offset | keyboard and gamepad focus |

Backdrop blur is drawn by Slint's Skia renderer (FemtoVG implements it too; the software renderer does not). Over
playing video the backdrop is the video frame blurred once per video frame at the same blur level, with the player shades redrawn over it; tint, hairline and
radius stay as listed ([ADR-0025](../adr/0025-video-and-ui-composition.md)).
Rules for blur with opacity and transforms: [slint-mapping.md](slint-mapping.md).

## 4. Contrast (WCAG 2.x, computed 2026-12-01)

| Pair | Ratio | Level |
|---|---|---|
| `text-primary` on `house` | 15.59:1 | AAA |
| `text-primary` on `velvet` | 14.00:1 | AAA |
| `text-primary` on `velvet-raised` | 12.05:1 | AAA |
| `text-body` on `house` | 13.84:1 | AAA |
| `text-secondary` on `house` | 8.05:1 | AAA |
| `text-secondary` on `velvet` | 7.22:1 | AAA |
| `text-secondary` on `velvet-raised` | 6.22:1 | AA |
| `text-secondary` on `surface-control` (over `velvet`) | 6.22:1 | AA |
| `text-tertiary` on `house` | 4.74:1 | AA |
| `accent` on `house` | 9.57:1 | AAA |
| `accent` on `velvet` | 8.59:1 | AAA |
| `on-accent` on `accent` | 8.94:1 | AAA |
| `on-accent` on `accent-hover` | 10.18:1 | AAA |
| `positive` on `velvet` | 7.77:1 | AAA |
| `negative` on `velvet` | 5.37:1 | AA |
| `text-primary` on `glass` (over `house`) | 14.64:1 | AAA |

`room` is at most 40% artwork colour over `house`, so text on it stays dark-background text; artwork
colours are clamped in lightness at import if needed **[Verify]** with real posters.

## 5. Typography

Two families, both SIL Open Font License 1.1 (Google Fonts metadata, checked 2026-12-01), bundled:
**Big Shoulders Display** (condensed display face: titles, headings, numbers) and **Instrument Sans** (UI and
text). Line heights are Slint `line-height-factor` values, relative to the font's natural line height
(Big Shoulders Display 1.197 em, Instrument Sans 1.22 em, from the fonts' own metrics, which Slint and Chrome both use;
checked 2026-12-23, V-16).
Factor 0.835 makes a line of the display face as high as the font's size, which is CSS `line-height: 1`. Titles are 0.845 em
high in the mock-up (0.71 × 1.19, a rounded natural height). Slint rounds the height of a text up to whole pixels and Chrome
does not, so their factor is 0.7045 and not 0.706: it gives the heights of the mock-up
at every fixed size (computed; measured for page titles).

| Token | Family, weight | Size | Line-height factor | Notes |
|---|---|---|---|---|
| `type-hero-title` | Display 900 | clamp(84, 8.6% of window width, 132) | 0.7045 | upper case, −0.005 em |
| `type-detail-title` | Display 900 | 104 (84 below 1240 px or for shows) | 0.7045 | upper case |
| `type-page-title` | Display 900 | 96 (80 for folders, 64 for Settings) | 0.7045 | upper case |
| `type-board-title` | Display 900 | 76 | 0.746 | upper case, 0.04 em |
| `type-pause-title` | Display 900 | 72 | 0.7045 | upper case |
| `type-poster-title` | Display 900 | 46 | 0.726 | upper case, on the one-sheet poster |
| `type-genre` | Display 900 | 44 | 0.835 | upper case, 0.06 em |
| `type-stat` | Display 900 | 64 | 0.835 | Library counts, in `accent` |
| `type-mark` | Display 900 | 30 | 0.835 | "KOMA", 0.04 em |
| `type-splash` | Display 900 | 132 | 0.835 | "KOMA" on the splash, 0.06 em |
| `type-search` | Display 700 | 64 | 0.835 | search field, upper case, 0.02 em |
| `type-pane-title` | Display 700 | 36 | 1 | Settings pane titles |
| `type-sheet-title` | Display 700 | 32 (26 in side panes) | 0.835 (1 in side panes) | sheet titles |
| `type-section` | Display 700 | 30 | 0.835 | row headings (0.01 em), player title (upper case, 0.02 em); the title of the chapters panel and headings inside a page's text take factor 1 |
| `type-score` | Display 700 | 22 | 1 | rating numbers, 0.02 em |
| `type-billing` | Display 300 / 700 | 19 | 1 | billing block, upper case, 0.06 em |
| `type-body-lg` | Sans 400 | 17 | 1.27 | hero description |
| `type-body` | Sans 400 | 16 | 1.27 | overviews, sheet text |
| `type-tagline` | Sans 400 italic | 19 | 1.15 | detail tagline |
| `type-button` | Sans 600 | 16 (14 small) | 1 | buttons |
| `type-nav` | Sans 500 | 15 | 1 | tabs, settings categories, list labels |
| `type-control` | Sans 500 | 14 | 1 | segmented controls and selects |
| `type-meta` | Sans 500 | 15 | 1 | facts row |
| `type-card-title` | Sans 600 | 15 | 1 | card titles |
| `type-menu` | Sans 500 | 14.5 | 1 | menu items; the line that goes back from a submenu is 600 (`type-menu-back`) |
| `type-list-meta` | Sans 400 | 14 | 1 | year and length columns of a titles list row |
| `type-list-score` | Display 700 | 20 | 1 | score column of a titles list row |
| `type-field` | Sans 400 | 15 | 1 | text and placeholder of a field |
| `type-card-subtitle` | Sans 400 | 13 | 1 | card subtitles, hints |
| `type-label` | Sans 500 | 13 | 1 | field labels; spec labels are Sans 400 at 12.5 |
| `type-badge` | Sans 500 | 12 | 1 | certificate and picture badges |
| `type-subtitle` | Sans 500 | 24 / 32 / 42 | 1 | player subtitles (Small/Medium/Large), 24 / 32 / 42 em at a 1080-line reference video rectangle, white or yellow, 5 px outside stroke or `subtitle-box` box |

## 6. Space and size

| Token | Value | Use |
|---|---|---|
| `page-inset` | 48 | left/right page margin |
| `topbar-height` | 68 | top bar |
| `row-gap` | 52 | between rows (first row overlaps the hero by 36) |
| `shelf-gap` | 22 | between cards in a row |
| `grid-gap` | 30 × 24 | rows × columns in library grids |
| `hero-height` | clamp(600, 80% of window height, 820) | Home hero |
| `still` | 320 × 180 | Continue watching |
| `poster-shelf` | 150 × 225 | posters in rows |
| `poster-grid` | 168 × 252 | posters in grids |
| `shelf-tile` | 172 × 91 | Favourites tiles |
| `genre-sign` | 330 × 130 | genre signs |
| `episode-card` | 240 × 135 | episodes |
| `cast-face` | 72 | cast and crew circle |
| `source-tile` | 250 × 120 | Files sources |
| `folder-tile` | 168 × 110 | folders on folder pages (same column width as `poster-grid`) |
| `one-sheet-poster` | 380 × 570 (300 × 450 below 1240 px) | detail poster |
| `button` | 48 high (38 small) | pill buttons |
| `round-button` | 48 | detail actions |
| `icon-button` | 40 | top bar, player top bar and the buttons of a row |
| `player-inset` | 40 | player margins |
| `player-top`, `player-bottom`, `player-gap` | 26, 30, 16 | player: above the top row, below the controls, between back and title |
| `play-button` | 64 | player play/pause |
| `play-icon` | 28 | the icon of play/pause |
| `chapters-panel` | 380 wide | player chapters |
| `scrub-preview` | 256 × 128 | scrub thumbnail |
| `menu-width` | 240–340 | popups |
| `window-min` | 960 × 600 | ADR-0020 |
| `caption-button` | 46 × 68 | Windows window buttons (icon `text-secondary`; hover `surface-hover` with `ivory`; close hover `negative` with `on-negative-caption`) |
| `caption-round` | 24, gap 10, right inset 16 | Linux window buttons (`ivory` @ 10%, hover 20%; close hover `negative` with `on-negative`) |
| `caption-clear` | 14 flat, 22 round | between the top bar's last button and the window buttons |
| `resize-border` | 6; 2 (`scroll-bar-inset`) while the pointer is on a page's scroll bar | at the edges of a frameless window, where the pointer resizes it |
| `mac-buttons-inset` | 100 | top bar left inset on macOS, clearing the system buttons (a constant: Slint reports no safe-area insets on macOS) |

Shell, controls and overlays (from the mock-up, added in step 7):

| Token | Value | Use |
|---|---|---|
| `bar-gap`, `bar-button-gap` | 28, 10 | top bar: between the wordmark and the tabs, and between its buttons |
| `bar-back-gap`, `bar-back-slide` | 20, 8 | top bar: after the back button, and its way when it appears |
| `bar-scroll` | 24 | how far a page scrolls before the top bar turns to glass |
| `tab-inset`, `tab-dot`, `tab-dot-drop` | 8, 6, 4 | above and below a tab's text; the dot of the active tab, and how far below the tab it ends |
| `shelf-inset` | 6 top, 12 bottom | around the cards of a shelf, for their focus rings |
| `page-top`, `grid-top` | 104, 32 | above a page's title; between that and a grid |
| `row-head-gap` | 16 | between a row's heading and its shelf |
| `head-gap`, `page-head-gap` | 24, 36 | beside a page's title; below the Files page's head |
| `page-bottom`, `folder-top` | 72, 96 | below the last of a page; above a folder page's title |
| `section-top`, `section-gap`, `list-head-gap` | 28, 18, 8 | above a section of a folder page (and below a grid); between a heading and its grid, or its rows |
| `note-top`, `note-width` | 56, 560 | what a page says in place of its content |
| `note-sign-gap`, `note-title-height`, `note-actions-top` | 2, 36, 22 | there: below the sign, the line of the heading, above the buttons |
| `tools-bottom` | 4 | below the buttons beside a page's title |
| `tile-inset`, `status-gap`, `status-dot` | 18, 8, 8 | inside a source's tile |
| `tile-name-height`, `tile-texts-height` | 31, 50 | the name, or name and line, below a tile |
| `list-row-height`, `list-row-icon` | 64, 44 | rows of a list and their icon's box |
| `list-inset`, `list-gap`, `list-line-gap` | 12, 20, 4 | inside a row |
| `card-gap`, `card-line-gap` | 10, 3 | below a card's picture; between its title and subtitle |
| `card-lift` | 3 | how far the picture of a poster card rises under the pointer |
| `splash-gap` | 22 | between the wordmark and the bulbs of the splash |
| `beyond` | 20000 | larger than any window: keeps Slint from scrolling a page by itself ([README](../../crates/koma-ui/README.md#slint-facts-1191-checked-2026-12-23)) |
| `close-button` | 36 | close button of sheets and panels |
| `segment` | 32 high, inset 16 | options of a segmented control; its thumb lies 3 (`thumb-inset`) inside the track |
| `switch` | 44 × 26, knob 20 | switches |
| `check-box` | 22, line 1.5 | check boxes |
| `slider` | 22 high, rail 3, knob 16 | sliders |
| `field` | 44 high, inset 14 | text fields |
| `select-inset` | 16 start, 14 end | select buttons |
| `button-inset`, `button-gap` | 26 (18 small), 10 (8 small) | inside pill buttons |
| `overlay-gap` | 8 | from a menu or tooltip to its button and to the window's edges |
| `menu-row` | 40 high, inset 12 | menu lines; separators inset 8 × 6 and, like every separator, a whole number of display pixels high (1 at scale 1.33), the panel 6 (`menu-inset`) |
| `menu-drop`, `menu-level-slide` | 4, 24 | way of a menu that opens, and of a submenu |
| `sheet-height` | at most 86% of the window's height, margin 32 | sheets |
| `sheet-dialog-width` | 480 | confirmation, first-start notice and database recovery sheets |
| `sheet-add-files-width` | 560 | local Add files sheet |
| `stat-width`, `stat-inset`, `stat-gap` | 300 max, 24 × 22, 18 | Library stat panels |
| `group-width`, `opt-height`, `opt-icon-column`, `icon-opt`, `opt-inset`, `opt-gap` | 900 max, 60 min, 28, 22, 20 × 14, 16 | grouped option rows on Library and Settings |
| `lib-actions-gap` | 12 | between Scan for changes and Refresh metadata |
| `settings-cats-width`, `settings-cat-height`, `settings-pane-width`, `settings-top`, `settings-gap` | 240, 44, 880 max, 88, 40 | Settings layout |
| `scroll-bar` | 4 wide, inset 2 | thin bar of a page, sheet or menu that scrolls |
| `scroll-bar-reach`, `scroll-bar-length-min` | 14, 32 | how far from the edge the pointer gets the bar; the least length of its thumb |
| `sheet-inset` | 24; head 22 top, 12 bottom, gap 14; body 8 top; foot 14 top, 22 bottom | inside sheets; the foot has a `line` above it and small buttons at the right, `button-gap` apart |
| `toast` | 52 high, 36 from the bottom, inset 20 start, 10 end, gap 16 | toasts; they rise 12 (`toast-drop`) |
| `tooltip-inset` | 10 × 6 | tooltips |
| `icon-*` | round 20, bar 19, menu 18, field 17, button label 16 (14 small), tick 15, check 14, caret 13, breadcrumb caret 15 (`icon-crumb`), window buttons 15 flat and 12 round (drawn as the next odd number of display pixels, so that their thin lines are sharp) | icons by where they are; in a menu they stand in a column of 20 (`icon-menu-column`) |
| `icon-source`, `icon-tile`, `icon-list-row`, `icon-note` | 30, 38, 20, 64 | on a source's tile, a folder's tile, in a list row, above an empty folder's words |

Title cards and lists (added in step 11):

| Token | Value | Use |
|---|---|---|
| `poster-texts-height` | 50 | title and line below a big poster card's picture |
| `title-row-height` | 92 | a row of a titles list |
| `list-poster-width`, `list-poster-height` | 48 × 72 | poster in a titles list row |
| `title-list-year`, `title-list-length`, `title-list-score`, `title-list-status` | 120, 120, 72, 150 | columns of a titles list row |
| `card-bulbs-gap` | 8 | between a big poster card's texts and its progress bulbs |
| `bulb-corner-inset` | 9 | from the top right corner of a poster card to its corner bulb (the ring extends 2 past it) |
| `list-top` | 24 | above the rows of a titles list |
| `bulb-corner-ring` | 13 | ring around the corner bulb of an unwatched poster card |
| `list-status-gap` | 6 | between the unwatched bulb and its label in a titles list row |

## 7. Radius and elevation

| Token | Value | Use |
|---|---|---|
| `radius-print` | 4 | artwork, tiles, genre signs (printed one-sheets have near-square corners) |
| `radius-badge` | 3 | badges |
| `radius-list-poster` | 3 | poster in a titles list row |
| `radius-check-box` | 6 | check boxes |
| `radius-tooltip` | 8 | tooltips |
| `radius-menu-row` | 9 | menu lines |
| `radius-field` | 10 | fields, list rows |
| `radius-panel` | 14 | menus, source tiles, setting groups, stats |
| `radius-sheet` | 18 | sheets |
| `radius-pill` | height / 2 | buttons, chips, segmented controls, toasts |
| `shadow-poster` | 0 30 60 #000 @ 45% | one-sheet poster, empty-state board |
| `shadow-sheet` | 0 40 100 #000 @ 55% | sheets (`sheet-glass` for glass ones, see below) |
| `shadow-menu` | 0 18 40 #000 @ 45% | menus |
| `shadow-knob` | 0 1 4 #000 @ 40% | knob of a slider |
| `glow-bulb` | 0 0 6–10 `accent` | lit bulbs, active tab dot (10; 9 in code, which Slint draws closest to the mock-up) |
| `glow-corner` | 0 0 10 `accent` | corner bulb of an unwatched poster card |

Slint draws a shadow with the opacity of its panel. The colours in code for menus and glass sheets are therefore 45% / 62% and
55% / 82% black, which gives the values above beside the panel. Unlike CSS, Slint also draws the shadow under the glass.

## 8. Motion

Durations and easings are Slint names ([ADR-0016](../adr/0016-motion-system.md)). Reduced motion (the OS setting or
Settings → Appearance → Motion) turns **every** animation off: all motion tokens become 0, so changes are instant,
looping animations are static and the hero does not rotate. This follows Slint, which switches every animation
off when Windows asks for reduced motion **[Call]**.

| Token | Value | Reduced | Use |
|---|---|---|---|
| `motion-menu` | 100 ms `ease-out` | 0 | popups fade in and drop 4 px |
| `motion-artwork` | 100 ms `ease-out` | 0 | placeholder → artwork crossfade |
| `motion-hover` | 150 ms `ease-out` | 0 | hover fills, play hint, tab dot, poster lift |
| `motion-nav` | 240 ms `ease-out-quart` | 0 | push: new page slides in from the right; old page moves 12% left and dims to 45% |
| `motion-tab` | 240 ms `ease-out-quart` | 0 | switching tabs crossfades pages |
| `motion-sheet` | 260 ms `ease-out-quart` | 0 | sheet fades in and scales 0.92 → 1; scrim fades |
| `motion-sheet-level` | 220 ms `ease-out-quart` | 0 | next level inside a sheet slides 40 px and fades |
| `motion-hud` | 300 ms `ease-out` | 0 | player controls fade out/in |
| `motion-player` | 450 ms `ease-out-quart` | 0 | player slides in from the right |
| `motion-hero` | 700 ms `ease-out` | 0 | featured artwork crossfade; text fades out 180 ms `ease-in`, then in |
| `motion-room` | 900 ms `ease-out` | 0 | page colour change |
| `motion-hero-rotate` | every 10 s | off | Home rotation, paused on pointer or focus |
| `motion-idle` | 3 s | 3 s | player controls hide after no input while playing |
| `motion-chase` | 900 ms per cycle, 150 ms steps | static | bulb spinner (a 150 ms `Timer` steps it) |
| `motion-chase-in`, `-out` | 135 ms, 225 ms `linear` | 0 | a bulb of the spinner lights, goes out; it has no glow |
| `motion-thumb` | 200 ms `ease-out-quart` | 0 | thumb of a segmented control |
| `motion-switch` | 180 ms `ease-out-quart` | 0 | knob of a switch; its track colour fades with `ease-out` |
| `motion-toast` | 200 ms `ease-out` | 0 | toast fades |
| `motion-menu-level` | 160 ms `ease-out-quart` | 0 | a submenu slides 24 px and fades |
| `motion-splash-lead` | 150 ms | 0 | before the first splash bulb |
| `motion-splash-step` | 70 ms | 0 (all lit) | from one splash bulb to the next |
| `motion-splash-bulb` | 120 ms `ease-out` | 0 | one splash bulb lights |
| `motion-splash-hold` | 350 ms | 0 | after the last splash bulb; the fade starts 1200 ms after the window's first frame |
| `motion-splash-out` | 400 ms `ease-out` | 0 | splash fades out |
| `toast-stay` | 4 s | 4 s | a toast stays |
| `tooltip-delay` | 600 ms | 600 ms | hover before a tooltip |

Scales: `sheet-scale` 0.92 (a sheet that enters or leaves), `press-scale` 0.97 (a pressed primary button),
`tab-dot-scale` 0.4 (the dot of a tab that is not active). `nav-shift` 0.12 is how far a covered page moves left, as a share
of the window's width.

## 9. Bulbs

Bulbs are Koma's motif; a lit bulb always means something (progress, new, current, focus, time left).

| Token | Value | Use |
|---|---|---|
| `bulb` | 7 (5 small, 10 large, 9 rotation and corner) | circles, gap 5 (4 small, 7 large) |
| `bulb-row-hero` | 24 bulbs | resume progress in the hero |
| `bulb-row-card` | 18 (stills), 12 (grids), 16 (episodes) | progress under cards |
| `bulb-splash` | 10 | splash, lit one after the other |
| `bulb-countdown` | 10 | Up next countdown, one goes out every ~2 s |
| `bulb-frame` | dots every 15 px (18 on the board), 5 px stroke, 11 px halo | genre signs (lit on focus or hover) and the empty-state board |

## 10. Icons — Phosphor (MIT)

Weights: **regular** for navigation, tools and settings; **bold** for check marks, carets, the skip
buttons and the arrow of **Try again**; **fill** for play/pause, transport and active states. Main glyphs: `magnifying-glass`, `dots-three`,
`caret-left`, `play`, `pause`, `skip-back`, `skip-forward`, `arrow-counter-clockwise`, `arrow-clockwise`,
`speaker-high`, `subtitles`, `list-numbers`, `gear-six`, `picture-in-picture`, `corners-out`, `check-circle`,
`heart`, `list-plus`, `film-strip`, `folder-simple`, `folder-star`, `books`, `film-slate`, `television-simple`.
Controls, menus and window buttons also use `caret-right`, `caret-down`, `check`, `x`, `minus`, `square`, `copy`,
`sliders-horizontal`, `plus`, `keyboard`, `info`, `desktop`, `file-video`, `prohibit` and `star`. The Films and Shows
pages use `squares-four` and `list` for the view buttons, and `funnel` and `tag` for the Show and Genre filters. Bundled
so far are the ones that `koma-ui` uses ([README](../../crates/koma-ui/README.md#fonts-and-icons)).
