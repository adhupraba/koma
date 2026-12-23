# koma-ui

Koma's interface in Slint ([ADR-0003](../../docs/adr/0003-slint-ui-with-skia-wgpu.md)). It holds the theme tokens of the
Marquee design ([ADR-0007](../../docs/adr/0007-centralised-theme-tokens.md)) with its fonts and icons, and plain Rust
modules that decide what the shell does: the focus engine, the key map, the overlays, the pages, the window button
order, the texts and the shell state ([step 7 design](../../docs/superpowers/specs/2026-12-23-koma-ui-step7-design.md)).
The components and overlays in Slint follow.

## Public API
Rust modules, without Slint types; times are passed in, so none reads a clock:
- `focus` — `FocusEngine` (scopes, census, ring), `focus::spatial::nearest`, and `focus::list` with `step` and `visible`
  for virtualised lists; the types `Direction`, `Rect`, `Size`, `Point`, `Scope`
  ([ADR-0013](../../docs/adr/0013-input-model-and-focus.md)).
- `nav` — `Navigation`: the tab and its stack of pages, with their phases and what is visible.
- `overlay` — `Overlays`: sheets, the menu with its submenus, toast and tooltip; `overlay::place` positions them.
- `input` — `command` for keys and `Gamepad` for buttons, stick and repeat.
- `chrome` — `button_order` of the window buttons ([ADR-0020](../../docs/adr/0020-window-chrome-and-resizing.md)).
- `strings` — `Strings`: Fluent messages from `i18n/en/koma.ftl`, with English for missing keys and a pseudo-locale.
- `shell` — `Shell` joins the focus engine, the overlays and the key map, and gives the owner an `Event` for what it does
  not do itself; `reduced` combines the in-app setting and the system's.

Slint:
- `ui/strings.slint` — the `Strings` global, one property for each static message.

`ui/theme/theme.slint` exports the globals; each token of the [catalogue](../../docs/design/theme-tokens.md) loses the
prefix its global already says (`type-body` is `Type.body`, `motion-nav` is `Motion.nav`).

- `Palette` — colours, materials, shades, opacity levels. `room` is the page colour's target; `room-from(artwork)`
  mixes it; `shade-hero-*` and `shade-backdrop-*` take the page's own animated colour.
- `Type` — a `TextStyle` (family, size, weight, line-height factor, letter spacing, italic) per text role;
  `hero-title(window-width)` clamps. Upper case is up to the component.
- `Space`, `Size` (`hero-height(window-height)` clamps), `Radius` (`pill(height)`) and `Elevation` (a `Shadow` per
  token, and the blur of the glass materials).
- `Motion` — durations, all 0 while `reduced` is true, except `idle`. `Easing` holds the curves: `page`
  (`ease-out-quart`) for `nav`, `tab`, `sheet`, `sheet-level`, `thumb`, `switch`, `menu-level` and
  `player`, `exit` (`ease-in`) for `hero-text-out`,
  `standard` (`ease-out`) for the rest.

Where the catalogue gives a range, there is one token per element with the mock-up's value: `surface-hover-*` and
`glow-*`.

- `Icons` — the icon images, and `named` for the icon of a menu line.

## Fonts and icons
`assets/` holds the files with their licences ([ADR-0017](../../docs/adr/0017-fonts-and-icons.md),
[notices](../../THIRD_PARTY_NOTICES.md)); `ui/theme/theme.slint` imports the fonts. All were fetched on 2026-12-23.

| File | Source | SHA-256 |
|---|---|---|
| `BigShouldersDisplay.ttf` | `ofl/bigshouldersdisplay/BigShouldersDisplay[wght].ttf` | `60e208dc276a1c35fc5b62e94f9fb959c40c11783a9eb7548175c14b1fbeb720` |
| `InstrumentSans.ttf` | `ofl/instrumentsans/InstrumentSans[wdth,wght].ttf` | `b24f1812584816958afcf22e22d08e44318c5e51651e25d2438efdde389b33b1` |
| `InstrumentSans-Italic.ttf` | `ofl/instrumentsans/InstrumentSans-Italic[wdth,wght].ttf` | `a74203cc5066a3b2f8de1a7b0887ef897773c2319dc86c911f8e85350cde0d07` |

- The fonts are from `https://github.com/google/fonts` at commit `ba5b6e57f9ba58c967fbe54dafb5eaa12fcc77c9` (OFL 1.1).
- The icons are from the npm package `@phosphor-icons/core` 2.1.1 (MIT), whose archive has the SHA-256
  `313332be6190b724da24107addd781799b48bf76b13963f24501112ffe1baadd`. Only those in use are copied, with LF line ends.

## Invariants
- The last of the active focus scopes is the main one; it gets the focus when it changes. Report the focus of an opener
  (`FocusEngine::gained`) before opening its layer, so that it gets the focus back.
- Each message of `koma.ftl` without variables has a property in `ui/strings.slint`, in the same order (tested). Those
  with variables have none: the view-models format them with `Strings::format`.
- In `.slint` files, colour, length and duration literals exist only in `ui/theme/` (`cargo xtask lint-tokens`). The
  gamepad's dead zone, repeat times and turn threshold are constants in `src/input.rs`: they describe the input, not the
  look.
- Only `Palette.room` and `Motion` change at run time. Set `Motion.reduced` and never a single duration: that would
  replace its binding, and it would no longer follow `reduced`.
- A `Timer` on `hero-rotate` or `chase-step` runs only while that token is above zero.
- Slint skips animations by itself when the system asks for reduced motion on Windows; `Motion.reduced` is for the
  in-app setting, macOS and Linux ([ADR-0016](../../docs/adr/0016-motion-system.md)).
- Every module but the generated `probe` module of `tests/theme.rs` has `#![forbid(unsafe_code)]` ([ADR-0059](../../docs/adr/0059-unsafe-in-generated-slint-code.md)).

## Slint facts (1.19.1, checked 2026-12-23)
- Easing properties are not allowed in a global that Rust can reach (`i-slint-compiler-1.19.1/langtype.rs`,
  `ok_for_public_api`), so `Easing` is a global of its own and is not exported to Rust.
- An animation with a zero duration completes at once (headless test).

## How to test
`cargo test -p koma-ui`: headless, with Slint's testing backend and mocked time; it opens no window and needs no GPU.
`build.rs` compiles `tests/theme-probe.slint`, which only the tests use, because Rust reaches Slint globals through a
component. The headless backend draws nothing, so the look is checked by eye in the gallery that follows.
