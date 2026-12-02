# ADR-0024: Marquee visual design

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-01 ("we can lock this design")

## Context
Koma must have the feature set and polish of premium media players but its own identity: a recoloured copy of
a commercial player is not acceptable (owner requirements §1, AGENTS.md §1). Three directions were explored as
HTML mock-ups: **A · Marquee** (a cinema house at showtime), **B · Ambient** (the window takes its colour from
the focused title, glass panels) and **C · Lightbox** (a backlit light table with film strips).

## Decision
- Koma uses the **Marquee** design: plum-black `house` colour, velvet surfaces, ivory text, one brass accent;
  Big Shoulders Display for titles and Instrument Sans for text ([ADR-0017](0017-fonts-and-icons.md)); tabs in a
  top bar instead of a sidebar ([ADR-0020](0020-window-chrome-and-resizing.md)); a rotating featured hero with
  the description; detail pages laid out as a printed one-sheet with a billing block; **bulbs** as the single
  motif for progress, unwatched titles, chapters, the current item, focus on genre signs and countdowns.
- From direction B it takes the **page colour from artwork** (default, switchable to the house colour) and glass
  panels with backdrop blur where they help (menus, sheets over the player, the scrolled top bar).
- The design source is `docs/design/`: the [UI spec](../design/ui-spec.md) (contract), [theme tokens](../design/theme-tokens.md),
  the [interactive mock-up](../design/mockup/README.md) (visual reference) and the
  [Slint mapping](../design/slint-mapping.md). The mock-up uses only techniques Slint 1.19 can render.

## Consequences
- Layout values measured from the private reference captures no longer bind the UI; the captures stay useful
  only as a private quality bar (text, anti-aliasing, motion smoothness).
- Frosted glass relies on Slint's Skia-only `backdrop-blur` ([ADR-0003](0003-slint-ui-with-skia-wgpu.md)).
- Directions B and C and the earlier "aqua" mock-ups were removed from the repository.

## Alternatives considered
- **B · Ambient:** polished but the closest to what other players already look like.
- **C · Lightbox:** the most original, but a light theme is a poor default for watching at night.
- **Recoloured reference layout (aqua, iris, ember palettes):** rejected by the owner as too close to the
  benchmark product.
