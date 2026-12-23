# ADR-0060: Grids create their own cells

- **Status:** Accepted
- **Date:** 2026-12-23
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-23
- **Related:** [ADR-0003](0003-slint-ui-with-skia-wgpu.md) (Slint, spike S2), [ADR-0013](0013-input-model-and-focus.md)
  (focus by model index); [step 7 design §5.4](../superpowers/specs/2026-12-23-koma-ui-step7-design.md#54-lists)

## Context
AGENTS.md §4, the [Slint mapping](../design/slint-mapping.md) and the
[design doc](../superpowers/specs/2026-12-01-koma-design.md) §10.1 build a poster grid as a `ListView` whose items are rows.
The `Grid` of `koma-ui` (step 7) does not: Rust computes which items lie near the visible part, and the screen creates one
element for each of them, at a place that the grid gives. The reasons, found while building it:

- A `ListView` scrolls by itself. In Koma a grid lies in a page between other content, such as a heading and a sort button,
  and all of it scrolls together below the top bar. A `ListView` would be a second scrolling area inside the page, or would
  have to be the page, with everything above the grid as rows of another kind.
- A shelf cannot use `ListView`, which is vertical only, so the items of a long row are created by hand in any case. With
  the same technique, shelf and grid share one component, one id for each item, and the focus by item number.
- The focus engine must know which items exist: it gives the keys to the window while the focused item has no element, and
  Tab goes to items that do not exist yet. `ListView` decides this inside Slint and does not tell.
- The choice of items is a plain Rust function (`focus::list::cells`) with unit tests and mutation tests.

## Decision
- A grid creates only its visible rows and two more at each end, by itself, and scrolls with its page. `ListView` is not used
  for grids or shelves.
- The frame figures of spike S2 were measured with a `ListView` of rows (ADR-0003). They do not carry over to this grid, and
  none are claimed for it. Step 11 must measure the scrolling of a 5,000-poster grid and of long shelves in `koma-ui`
  against the bar of ADR-0003. If the grid misses it because of how it creates its items, this decision is reopened.
- The wording of three documents changes, in a commit of its own, so that it can be dropped if this ADR is rejected:
  - **AGENTS.md §4:** "Lists/grids are virtualised (grids are a `ListView` of rows)" becomes "Lists/grids are virtualised
    (`Shelf` and `Grid` create only the items near the visible part, ADR-0060)", with a link to this ADR.
  - **Slint mapping, wrapping poster grids:** "a `ListView` whose items are grid **rows**; the Rust model re-chunks the items
    when the width changes. A Koma component named `ListView` with the same properties is also virtualised, so scrollbars can
    be Koma's" becomes "`Grid`: Rust gives the numbers of the items near the visible part, the screen creates an element for
    each at the place that the grid computes from its columns, and the grid scrolls with its page (ADR-0060)", with a link to
    this ADR, and the evidence becomes `koma-ui/ui/shell/list.slint` and `koma-ui/src/focus/list.rs`.
  - **Design doc §10.1:** "grids are a `ListView` of rows; long horizontal rows are windowed by hand, because `ListView`
    virtualises vertical lists only" becomes "shelves and grids are windowed by hand, because `ListView` virtualises vertical
    lists only and scrolls by itself (ADR-0060)", with a link to this ADR.
- What records the past stays as it is: ADR-0003, the S2 row of the roadmap and the revision history of the design doc.

## Consequences
- Koma owns the creation and removal of items, including that the elements that stay are kept and stay in order.
- A screen follows a small contract: one element for each number in `cells`, at `cell-x` and `cell-y`, with the id the list
  gives ([koma-ui README](../../crates/koma-ui/README.md#invariants)).
- All items of a grid have the same size.
- The cost of a frame is unknown until step 11 measures it.

## Alternatives considered
- A `ListView` of rows as the whole page, with the content above the grid as its first rows: rejected — each such page would
  need rows of several kinds, and the focus engine still could not see which rows exist.
- A `ListView` with a fixed height inside the page: rejected — two areas would scroll, one inside the other.
- Creating all items: rejected — a library can have thousands of them.
