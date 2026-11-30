# Theme tokens (design system)

> Catalogue of Koma's design tokens. Implementation: Slint globals in `crates/koma-ui/ui/theme/`
> ([ADR-0007](../adr/0007-centralised-theme-tokens.md)). Components may use **only** these tokens
> (enforced by `cargo xtask lint-tokens`). Values marked **measured** come from the
> [UI spec](ui-spec.md); **provisional** values are Koma's choice where the spec has no measurement and
> may be tuned during UI work.
>
> Units: Slint logical px (= macOS points). Visual mockups: [mockups/](mockups/README.md).

## 1. Palette — default scheme "Koma Aqua"

Neutral dark greys with one accent: slightly cool neutrals and an
aqua accent instead of orange. **Swap the scheme by editing `palette.slint` only.**

| Token | Koma Aqua | Use |
|---|---|---|
| `bg-canvas` | #1B1C1E | page background |
| `bg-sidebar` | #242528 | sidebar (with content tint, see materials) |
| `surface-tile` | #232427 | folder tiles, artwork placeholders |
| `surface-field` | #303135 | search field, inputs |
| `surface-row` | #313236 | list rows in sheets/settings |
| `surface-selected` | #45464B | selected sidebar item, selected row |
| `surface-capsule` | #2A2B2E | toolbar capsule, top-bar buttons |
| `surface-button` | #333438 | circular action buttons |
| `surface-sheet` | #1E1F22 | modal sheet main pane |
| `surface-sheet-aside` | #26272A | modal sheet side pane |
| `border-subtle` | #FFFFFF @ 10% | field outlines, separators |
| `text-primary` | #E1E2E4 | titles, labels |
| `text-secondary` | #9A9BA0 | subtitles, meta, section captions |
| `text-tertiary` | #6E6F74 | disabled / decorative only |
| `text-on-selected-secondary` | `text-primary` @ 75% | secondary text on `surface-selected` rows |
| `accent` | **#33D1BE** | icons, links ("See All"), progress, unwatched triangle, focus ring, checkmarks, section headers in settings |
| `accent-pressed` | #27A898 | pressed/hover-darkened accent fills |
| `on-accent` | #0A1A18 | text/icons on accent fills (white fails contrast on aqua) |
| `positive` | #3DDC84 | add/enable |
| `negative` | #FF5A5F | remove/destructive |

Alternative accents shown in the mockups to prove swap-ability (not defaults):
| Scheme | `accent` | `accent-pressed` | `on-accent` |
|---|---|---|---|
| Iris | #9D8CFF | #7F6CF0 | #14121F |
| Ember | #FF6B57 | #E2523F | #14121F |
White text fails contrast on all three accents, so `on-accent` is always dark.

### Gradients and washes
| Token | Value | Use |
|---|---|---|
| `tile-library` | #12C2B0 → #1E7BD8 | Favourites: Library |
| `tile-films` | #6B5BFF → #A35BFF | Favourites: Films |
| `tile-tv` | #FF5F8F → #FF8A5B | Favourites: TV Shows |
| `tile-other` | #7ED957 → #2FBF71 | Favourites: Other |
| `tile-folder` | #FFC43D → #FF8F3D | Favourites: folders |
| `genre-wash-1` | #6E3CDC @ 75% → #FF6E50 @ 65% | genre tiles (wash over backdrop) |
| `genre-wash-2` | #285ABE @ 75% → #2878D2 @ 60% | genre tiles |
| `genre-wash-3` | #149696 @ 70% → #50BE46 @ 65% | genre tiles |
| `genre-wash-4…6` | crimson, amber, indigo variants (values set in the UI phase) | genre tiles |

### Materials and scrims
| Token | Value | Use |
|---|---|---|
| `scrim-modal` | #000000 @ 55% | behind sheets |
| `scrim-hero` | `bg-canvas` 0% → 100% (bottom 45% of backdrop) | detail hero fade |
| `material-osd` | #1E1F22 @ 72% + 24 px blur of the video layer (Koma wgpu pass) | player bar, Close pill, HUD |
| `material-sheet` | #1E1F22 @ 96% (no blur — Slint cannot blur UI content) | menus and sheets over the UI |
| `sidebar-tint` | dominant artwork colour @ ≤ 8%, radial from bottom-left | content-tinted sidebar |
| `focus-ring` | `accent`, 2 px, 3 px offset | keyboard/gamepad focus |
| `menu-highlight` | `accent` fill, `on-accent` text | hovered/focused menu item |

### Contrast (WCAG 2.x, computed)
| Pair | Ratio | Level |
|---|---|---|
| `text-primary` on `bg-canvas` | 13.16:1 | AAA |
| `text-primary` on `bg-sidebar` | 11.82:1 | AAA |
| `text-primary` on `surface-row` | 9.88:1 | AAA |
| `text-primary` on `surface-selected` | 7.26:1 | AAA |
| `text-secondary` on `bg-canvas` | 6.15:1 | AA |
| `text-secondary` on `bg-sidebar` | 5.52:1 | AA |
| `text-secondary` on `surface-row` | 4.62:1 | AA |
| `text-tertiary` on `bg-canvas` | 3.4:1 | AA large text / non-text only |
| `accent` on `bg-canvas` | 8.94:1 | AAA |
| `accent` on `bg-sidebar` | 8.03:1 | AAA |
| `accent` on `surface-field` | 6.81:1 | AA |
| `accent` on `surface-row` | 6.71:1 | AA |
| `accent` on `surface-tile` | 8.13:1 | AAA |
| `on-accent` on `accent` | 9.37:1 | AAA |
| `on-accent` on `accent-pressed` | 6.08:1 | AA |
| `positive` on `surface-row` | 7.18:1 | AAA |
| `negative` on `surface-row` | 4.19:1 | AA large text / non-text only |
| `text-secondary` on `surface-selected` | 3.39:1 | AA large text / non-text only |

`negative` is used for icons/fills (non-text needs ≥ 3:1). `text-tertiary` is never used for essential text.
On `surface-selected` rows, secondary text uses `text-on-selected-secondary` = `text-primary` @ 75% opacity
(composited #BABBBE, 4.9:1, AA) instead of `text-secondary` (3.39:1 fails AA).

## 2. Typography — Inter (OFL-1.1)
Sizes follow the UI spec's measured cap heights (Inter cap height = 0.727 em, so size = cap height /
0.727). Only cap heights were measured; **weights are estimated by eye**.

| Token | Size / weight | Source |
|---|---|---|
| `type-page-title` | 15 / SemiBold | measured |
| `type-nav-item` | 15 / Medium | measured |
| `type-section-heading` | 21 / Bold | measured |
| `type-link` | 14 / Medium | measured |
| `type-card-title` | 13 / SemiBold | measured |
| `type-card-subtitle` | 11 / Regular | measured |
| `type-subsection` | 15 / SemiBold | estimated ("Cast and Crew", "Season 1") |
| `type-detail-heading` | 22 / Bold | provisional |
| `type-meta` | 14 / Regular | provisional |
| `type-body` | 14 / Regular, line-height 1.4 | provisional |
| `type-button` | 15 / SemiBold | provisional |
| `type-hud` | 13 / Regular, tabular figures | provisional |
| `type-empty-title` | 34 / Bold | provisional |

## 3. Space and size
| Token | Value | Source |
|---|---|---|
| `sidebar-width` | 250 | measured |
| `topbar-height` | 52 | measured (approx.) |
| `page-inset` | 36 | measured (home) |
| `detail-inset` | 32 | measured (detail) |
| `gap-shelf` | 24 | measured |
| `gap-grid` | 21 | measured (approx.) |
| `gap-compact` | 16 | measured (cast, episodes) |
| `hero-card` | 331.5 x 186.5 | measured |
| `fav-tile` | 172 x 91 | measured |
| `poster-shelf` | 105 x 157.5 | measured |
| `poster-grid` | 146 x 219 | measured |
| `cast-photo` | 64 x 64 | measured |
| `episode-card` | 160 x 90 | measured |
| `genre-tile` | 331.5 x ≈ 129.5 | estimated from screenshot coordinates |
| `button-circle` | 36 (top bar), 44 (detail actions, provisional) | measured / provisional |
| `play-pill` | ≈ 259 x 43 | estimated from screenshot coordinates |
| `space-1…8` | 4, 8, 12, 16, 20, 24, 32, 40 | provisional scale |

## 4. Radius and elevation
| Token | Value | Source |
|---|---|---|
| `radius-card` | 12 | measured |
| `radius-tile` | 12 | measured |
| `radius-control` | 10 | provisional (rows, fields) |
| `radius-sheet` | 14 | provisional |
| `radius-osd` | 12 | estimated |
| `radius-pill` | height / 2 | — |
| `shadow-card-hover` | 0 8 24 #000 @ 40% | provisional |
| `shadow-sheet` | 0 24 64 #000 @ 50% | provisional |

## 5. Motion
| Token | Value | Source |
|---|---|---|
| `motion-nav-push` / `motion-nav-pop` | 250 ms, ease-out; outgoing page shifts left (−30%, provisional) and dims to 70% (provisional) | measured 200–250 ms (±50 ms); pop only partly captured |
| `motion-artwork-settle` | 200 ms (hero artwork sharpening after push) | measured (approx.) |
| `motion-player-open` | 450 ms, ease-out, slide from right | measured |
| `motion-sheet` | 250 ms, fade 0→1 + scale 0.9→1.0 | measured range 150–300 ms |
| `motion-menu` | 100 ms fade | measured (≤ 100 ms) |
| `motion-artwork-fade` | 100 ms crossfade | measured (≤ 100 ms) |
| `motion-hover` | 150 ms | provisional |
| `motion-focus` | 120 ms | provisional |
| `easing-standard` | cubic-bezier(0.2, 0.8, 0.2, 1) | provisional (ease-out observed; curve not measurable at 20 fps) |

## 6. Icons — Phosphor (MIT)
Weights: **regular** for navigation and toolbar icons, **bold** for Favourites tile glyphs, **fill** for player transport controls and active states.
Initial mapping (finalised in the UI phase): Home → `play`, Library →
`hard-drives`, Files → `folder`; detail actions → `eye`, `bookmark-simple`, `star`, `copy`, `list-plus`;
player → `speaker-high`, `skip-back`/`skip-forward`, `arrow-counter-clockwise`/`arrow-clockwise`,
`play`/`pause`, `gear`, `picture-in-picture`, `arrows-in`, `list-bullets`.

## 7. Player controls
Scrub and volume tracks: filled portion **white** with a white knob (per the UI spec), unfilled
portion white @ 25%. The accent is not used on player tracks.
