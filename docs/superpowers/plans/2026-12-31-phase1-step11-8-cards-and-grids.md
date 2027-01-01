# Phase 1 Step 11, Pull Requests 8a and 8b: Cards, Grids, Films and Shows, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task by task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Films and Shows become real pages: a wrapping grid of poster cards and a list of rows, with a sort menu and Show and Genre filters, in Koma's Marquee design. Cards load and fade in their artwork over the title's dark placeholder colour, the grid creates only the cards near the visible part, and every control is reachable by keyboard and screen reader. The folder page's "Films and shows" section becomes a poster grid too.

**Architecture:** Two pull requests. **8a** puts the states in the UI spec and mock-up first, then adds the data types and the pure `TitlesPage` view-model to `koma-ui-model` (no Slint type, ADR-0075), new theme tokens and icons, the Slint components (`PosterCard`, `TitleListRow`, `LinkButton`, sort button), `TitlesScreen`, `TitlesBridge` and the bind adapters. It is not wired into `koma-app` yet. **8b** wires it: `koma-db` gets `raise_enrich`, the folder page switches to poster cards, `koma-store` reads title lists, genres and cards, `actions` coordinates pages, menus, visible ranges and requests, `pictures` maps `PictureRequest` to `Wanted`/`PictureId` and the arrived pictures back, `koma-jobs` raises visible enrichment jobs, and `window.rs` connects the bridges, the rendering notifier and the mode change.

**Tech Stack:** Rust 1.95 (edition 2024), Slint 1.19.1, `koma-artwork` (`PictureId`, `SizeBucket`, `Wanted`, `mix_room_rgb`), `koma-render` (`StagedPicture`), `rusqlite` with bundled SQLite, std threads. No new third-party dependency.

**Spec:** [step 11 design](../specs/2026-12-28-step11-app-integration-design.md) sections 4.1 to 4.4 and 6 (row 8: cards, grids, Films and Shows with sort and filters; needs pull requests 3 and 6; at most 300 mutants); [UI spec](../../design/ui-spec.md) sections 1, 2.2, 2.3, 4, 5, 6, 7 and 8; [theme tokens](../../design/theme-tokens.md); [Slint mapping](../../design/slint-mapping.md); [mock-up](../../design/mockup/README.md); [step 11 plan 3](2026-12-28-phase1-step11-3-db-reads.md), [plan 6](2026-12-29-phase1-step11-6-artwork-service.md), [plan 7](2026-12-29-phase1-step11-7-sources-and-scans.md); [ADR-0007](../../adr/0007-centralised-theme-tokens.md), [ADR-0013](../../adr/0013-input-model-and-focus.md), [ADR-0016](../../adr/0016-motion-system.md), [ADR-0024](../../adr/0024-marquee-visual-design.md), [ADR-0025](../../adr/0025-video-and-ui-composition.md), [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0031](../../adr/0031-concurrency-and-lifecycle.md), [ADR-0060](../../adr/0060-grids-create-their-own-cells.md), [ADR-0066](../../adr/0066-named-threads-instead-of-tokio.md), [ADR-0075](../../adr/0075-interface-logic-without-slint.md), [ADR-0077](../../adr/0077-linux-and-windows-arm64-support.md).

**Branches:** **8a** on `feat/titles-ui-step11` from `main` (the branch this plan is written on; `main` is at `b242234` on 2026-12-31). **8b** on `feat/titles-wiring-step11` from `main` after 8a is merged (a stacked pull request). Update 2027-01-01: 8b is split into 8b-1 (Tasks 10–11, folder posters) and 8b-2 (Tasks 12–16). Each pull request is independently reviewed and merged before the next.

**Written:** 2026-12-31, after the arm64 pull request #188 merged. 8a was merged as pull request #189 on 2027-01-01.

## Pull Requests and Their Order

| Pull request | Content | Tasks | Needs |
|---|---|---|---|
| **8a** | UI spec and mock-up states; `koma-ui-model::data` and `titles`; theme tokens and icons; Slint cards, link and sort button; `TitlesScreen`, `TitlesBridge`, `Screen`; bind adapters; gallery, fixture and headless tests | 1 to 9 | nothing in code: pull requests 3, 6 and 7 are merged |
| **8b-1** | `koma-db::raise_enrich`; folder title poster grid and data, with the span callback of the grid | 10, 11 | 8a merged (#189); branch from `main` |
| **8b-2** | `koma-store` and `Outbox` read slots; `actions` coordination; `pictures` wire and visible job wish; `window.rs` wiring; integration test and documents | 12 to 16 | 8b-1 merged; branch from `main` |

Where this plan says 8b it means both; see [Split of 8b](#split-of-8b).

## Split of 8b

Decided 2027-01-01, after 8a. The limit that binds is the 900 s of each of the two shards per x64 OS ([ADR-0050](../../adr/0050-mutation-budget-900-s-and-in-place-ci.md)); `koma-app` mutants take about 10 s each there, and `koma-ui` mutants rebuild the generated Slint code.

| Pull request | Branch | Tasks | Estimate (up to) | Stop and split above |
|---|---|---|---|---|
| **8b-1** folder posters | `feat/titles-folder-step11` | 10, 11 | 50 (85) | 90 in total, or 25 in `koma-ui` |
| **8b-2** Films and Shows wiring | `feat/titles-wiring-step11` | 12 to 16 | 85 (130) | 130 in total, or 110 in `koma-app` |

8b-1 is of use alone: folder pages show poster cards with titles, bulbs and placeholder colours. The cards have no pictures until 8b-2.

**Files both pull requests touch:** 8b starts after 8a, so there is no parallel edit. Within 8a the tasks are sequential: `ui/strings.slint` and `bind.rs` are changed in Task 3 (Ftl parity) and in Task 8 (bridge wiring); `ui/pages/bridge.slint` is changed in Task 7 and again in 8b Task 11 (folder cells). `Cargo.lock` is not expected to change (no new dependency).

## Scope

| In | Left out, and where it goes |
|---|---|
| Films and Shows pages: header title and count with filters, sort button, grid and list view buttons, grid of 168 × 252 posters, list rows, sort menu with Show and Genre submenus, empty and loading states | Home hero, rows, "Other" page: pull request 12 |
| Poster card, list row, link button and corner bulb components; progress bulbs; unwatched corner bulb; hover lift; focus ring on the artwork (cards) or the row (list) | Still cards, episode cards, genre signs, shelf tiles: pull requests 12 and 13 |
| Folder page "Films and shows" as a poster grid of 168 × 252 cards (in 8b) | Folder page "Other videos" and folder tiles: already built in pull request 7f, unchanged |
| Artwork service used by screens: `Artwork::want` for the visible span, textures applied to the models, removal before un-want, mode and page cleanup, scale change | Frame timing with real cards, V-125 and `cargo xtask perf`: pull request 9 |
| `Databases::raise_enrich` and `JobInbox::visible` for cards on screen | All other job kinds and priorities: unchanged |
| Click/Enter on a card emits `TitlesIntent::Activate` and does nothing until the detail page exists (D2) | Detail pages, Search, item menu (right-click, Menu key, Shift+F10) with Play, Mark as watched, Edit metadata, file manager, Remove from Continue watching: pull requests 10, 12, 13, 14, 18. `Event::ItemMenu` stays ignored |
| Phase 1 controls only: **no `All | Synced` segmented control** and no "Nothing synced yet" text on Films and Shows | `All | Synced`, `Library | Synced`, empty Synced list: when a Synced library is built (UI spec §1 hides them in phase 1) |
| Sort and filter state kept in memory for the session, per tab (Films and Shows separately) | Storing the choice in `user.db` or Settings: not in phase 1 design |
| `Card.wash` → `mix_room_rgb` as the placeholder colour; `Card.blurhash` stays unused (D1) | BlurHash decoding to an image or colour: not in pull request 8; a later state might use it |
| 12-bulb progress from `Card.state.position`, `Card.length`, `CardKind::Show` and `Progress` (D5) | Fractional progress values in `Card`: not added; no `koma-core` change |
| No schema change or migration in `library.db` or `user.db` | `titles()`, `cards()`, `genres()` and their indexes already exist from pull requests 3 and 4 |

## Global Constraints
- `#![forbid(unsafe_code)]` in every new module of a crate that allows it. **Slint-generated code** stays in the existing modules (`koma-ui/src/ui.rs`, ADR-0059). No `unwrap`, `expect` or `panic!` outside tests and documented invariants; no `print!`/`println!`.
- **100 % coverage** of lines, regions and functions (ADR-0008). Only `crates/koma-app/src/window.rs` stays excluded; its reason is updated if its wiring grows. No new exclusion row. A test that fails a `?` or closure must cover the failure path.
- **View-models are pure** in `koma-ui-model` (ADR-0075): no Slint type, no database, no thread, no file; time is passed in when a decision needs it. `koma-ui` keeps only the `.slint` files and the bind adapters; `koma-app` holds the threads, channels and wiring.
- **UI thread rules:** no database, no file IO, no decode, no waiting for a worker; the interface's thread ≤ 2 ms per frame at p99 (`docs/testing/performance.md:14`); only the UI thread submits to `wgpu` (ADR-0025).
- **Theme tokens only** (ADR-0007): no colour, length or duration literals in `.slint` outside `crates/koma-ui/ui/theme/` (checked by `cargo xtask lint-tokens`). Every new value goes into `theme/*.slint`, `docs/design/theme-tokens.md` and `crates/koma-ui/tests/theme.rs`.
- **Strings:** every user-visible string is a Fluent key in `koma-ui-model/i18n/en/koma.ftl`; static keys have a `Strings` property of the same name in the same order (`crates/koma-ui/ui/strings.slint`), dynamic text is formatted in the view-model and passed through the bridge. No `@tr`; `cargo xtask lint-tokens` rejects literal user-visible text in `.slint` outside `Strings`. No literal in the new `.slint` files.
- **Overlays:** menus, tooltips, sheets and toasts are Koma's in-window overlays. No `PopupWindow`, `ContextMenuArea` or built-in `Tooltip`; the sort menu uses `Shell::open_menu`/`refresh_menu` and `overlay::Item`.
- **Input and accessibility:** every interactive element is a `Control` with `scope`, `node`, focus ring and accessible label; no pointer-only control; focus is never lost when a list or note changes (ADR-0013); `Bulbs` inside cards and rows are described by the card's accessible description (no nested duplicate progress indicator); the UI spec's keyboard rules hold (Tab enters a grid at its first item, Shift+Tab at its last, arrows stay in a row, Esc closes the menu).
- **Motion:** only `Motion` tokens; reduced motion turns lift, artwork fade, menu slides and scrolling animations off through the existing tokens (ADR-0016). No timer or animation runs while idle.
- **Privacy and logs (ADR-0028):** no title, genre, picture key, path or source name in a log line, error or `Debug` output. `Card`'s `Debug` shows only its id already (`crates/koma-core/src/library.rs:123-129`); all new data and view types redact titles, genres and keys and have tests for it.
- **Test data must not agree by accident:** ids, titles, genres and sort keys are not in insertion order; two items share a title or genre only when the test is for that; times and counts are explicit. No test sleeps to order threads; gates are channels; every wait has a timeout. Slint headless tests use the mock clock (`Stage::pass`, `Stage::settle`).
- **Mutant budget:** pull request 8 as a whole at most **300** mutants (`docs/superpowers/specs/2026-12-28-step11-app-integration-design.md:207`). This plan splits it: 8a targets at most 200 and 8b at most 150 (combined upper estimate 263, see [Mutant Estimate](#mutant-estimate)). 8a came to 219 listed mutants. The 300 is a limit to plan with for one pull request, not one pot for 8a and 8b that a check holds: only the 900 s of a shard is a gate. 8b is therefore split in two with limits of their own (2027-01-01, see [Split of 8b](#split-of-8b)), and row 8 as a whole may go over 300. Run `cargo mutants --list --in-diff` after each task; cut the pull request at the task boundary before it passes the target, not at the end. `koma-app` mutants link FFmpeg and are slow: keep `koma-app` mutants per pull request around 100 or fewer so the Windows 900 s shard stays comfortable ([ADR-0050](../../adr/0050-mutation-budget-900-s-and-in-place-ci.md), [progress](../../progress.md)).
- **Commits:** `AGENTS.md` section 6. Conventional Commits, lowercase imperative subject ≤ 50 characters, at most five bullets of ≤ 72 characters, no personal data, no chat links.
- **Documents say what was measured** on which machine, with which data and date. PR 8 adds no measurement; pull request 9 measures real card frames.
- **Verify rows:** V-124 stays open until the 8b validation run; the next free register number is **V-139** (`docs/verify-register.md` has V-132 to V-138 from arm64; V-135 is open). V-46 (arm64 hosted runners and the post-merge release dry run) was closed on 2026-12-31 by release dry run 52988220822 on `main`.

## Decisions
All are **[Call]** made by Claude under the owner's delegation of 2026-12-28; they can be changed by the owner. D1 to D10 were settled for this plan; D11 to D16 are technical calls of this plan and may be revised during review.

| # | Decision | Reason |
|---|---|---|
| D1 | **Placeholder colour:** a card with `Card.wash` shows `room_from(wash)`, that is `koma_artwork::mix_room_rgb(wash)` (40 % artwork, 60 % house, `crates/koma-artwork/src/colour.rs:43-49`, re-exported at `crates/koma-artwork/src/lib.rs:16`; the same mix as `Palette.room-from` at `crates/koma-ui/ui/theme/palette.slint:87-89`). Without a wash the placeholder is `Palette.velvet` (`crates/koma-ui/ui/components/artwork.slint:7`). `Card.blurhash` is **not decoded or drawn** in pull request 8. The UI spec §5 wording "placeholder in the title's dark colour" is replaced by this rule; a dated note goes into Step 11 design §4.4 (`docs/superpowers/specs/2026-12-28-step11-app-integration-design.md:110`) that the `BlurHash` string stays unused and the placeholder is the wash colour darkened like the page. | `mix_room_rgb` and `Palette.room-from` are the existing dark wash-colour helpers; `Card.wash` is the stored luminance-clamped mean (`koma-artwork/src/colour.rs:8-39`). The mock-up's `pal[2]` is the dark palette colour (`docs/design/mockup/app.js:47`). Decoding a BlurHash into a picture is a larger feature with its own texture budget and is not needed for a dark placeholder. |
| D2 | **Card activation before the detail pages exist:** poster cards, list rows and folder title cards are focusable `Control`s with the hover lift and a focus ring; Enter or a click calls `TitlesBridge.chosen` and the view-model returns `TitlesIntent::Activate(ItemId)`. `koma-app` ignores that intent in pull request 8; no `Route::Film`/`Route::Show` page is pushed. Documented as a deferred finding in `docs/progress.md` and in the plan notes. `Event::ItemMenu` (right-click, Menu key, Shift+F10) stays ignored. | `Screen` has no content for `PageKind.film`/`show` until pull request 13 (`crates/koma-ui/ui/pages/screen.slint`); pushing one would show a blank page with a back button. Existing folder rows follow the same rule (`docs/progress.md:150`). |
| D3 | **Missing UI states go into the UI spec and mock-up first (Task 1):** (a) **Loading:** "Looking…" (`titles-looking`) in the note area only while no list has ever been loaded; after a list exists, sort, filter, refresh and library-change reads keep the previous grid/list and count visible until the new answer arrives. (b) **Empty library:** heading `No films yet` / `No shows yet` (`titles-empty-films`, `titles-empty-shows`), the existing `files-empty` body, and a primary **Add files** button (existing `files-add` label, node `add-files`) that opens the existing Add files sheet through `Event::AddFiles`. (c) **Filtered empty:** heading `No matches` (`titles-no-matches`), body `No films match these filters.` / `No shows match these filters.` (`titles-no-match-films`, `titles-no-match-shows`), and a focusable `Clear filters` `LinkButton` below the body (`titles-clear-filters`); after the new list arrives the note is gone and the focus moves to the sort button (`sort`), else the next entry. (d) **No `All | Synced` control** and no "Nothing synced yet" text in phase 1 (UI spec §1 already hides them; the mock-up stays the finished product). | AGENTS.md section 4 and Step 11 design constraint 44: a screen or state the UI spec lacks goes into the UI spec and mock-up before it is built. The mock-up currently shows "No matches" for an empty library too (`docs/design/mockup/app.js:468`) and has no loading state. |
| D4 | **Show subtitle:** `N season(s)` when `CardKind::Show.seasons > 0` (`title-seasons` Fluent plural); when `seasons == 0` (specials only) `N episode(s)` (`title-episodes`, including `0 episodes`). A film shows its year, or an empty line when the year is unknown. Add both keys and tests. | `CardKind::Show.seasons` is 0 for specials-only shows or when episodes are counted through seasons (`crates/koma-core/src/library.rs:136-145`); the mock-up's `fmtLen` would print "0 seasons" (`docs/design/mockup/app.js:113`). One rule in the view-model and UI spec. |
| D5 | **Progress bulbs:** a film in progress lights `clamp(round(12 * position / length), 1..=12)`; `length` `None` or zero lights 1. A show in progress lights `clamp(round(12 * watched / episodes), 1..=12)`; `episodes == 0` or `watched == 0` lights 1. `round` is half away from zero (integer arithmetic in `i128`/`u128` to avoid overflow). `Progress::Unwatched` shows the 9 px corner bulb and **no** progress bulbs; `Progress::Watched` shows neither; `Progress::InProgress` shows 12 bulbs and no corner bulb. Document in UI spec §2.2. | `Card.progress` is only the three states (`crates/koma-core/src/item.rs:134-141`); the mock-up uses a fractional `x.progress` (`docs/design/mockup/app.js:115, 124-131`). `Card.state.position` and `Card.length` give the film fraction; `CardKind::Show { watched, episodes }` gives the show fraction. |
| D6 | **Grid pitch:** `Grid` uses one uniform `cell-height = Size.poster-grid-height + Size.poster-texts-height` (252 + 50 = 302 px) and `Space.grid-row-gap` 30 px. In-progress bulbs sit in the gap under the texts (margin `Space.card-bulbs-gap` 8 px, bulbs `Size.bulb-small` 5 px); the `PosterCard` control itself is 315 px high so the whole card including its bulb row is clickable and focusable, while `Grid` positions rows at its 302 px pitch. No per-row pitch change. Verified against the mock-up at rest and in progress. | Slint `Grid` uses one fixed cell height (`crates/koma-ui/ui/shell/list.slint:233-255`); the mock-up now keeps the same 302 px cell pitch in flex rows too (`docs/design/mockup/app.css:194`), with the 315 px card control overhanging into the row gap. A uniform pitch keeps `Grid` simple and virtualised and matches the mock-up at rest and in progress. |
| D7 | **Sort button and menu:** the button shows the current sort and the active filters, e.g. `Recently added, Western, Unwatched` (sort label + joined active filters; the mock-up's sort button does this at `docs/design/mockup/app.js:465`). The default ticked order is **Recently added**. Order choices keep the menu open, move the tick and keep the focus (`Item.keep_open`); Show and Genre submenu choices close the menu. Sort and filter state and grid/list mode live in `AppState` per kind (Films and Shows separately) for the session; nothing is written to `user.db`. Add the sentence to UI spec §2.2. | The mock-up's per-tab `libState` (`docs/design/mockup/app.js:439`) and UI spec §4 ("except in the sort menu's list of orders: it stays open, the tick moves and the focus stays"). UI spec §2.2 currently mentions only the current sort. |
| D8 | **List view:** columns per UI spec §2.2 and mock-up: 48 × 72 poster, title (`Type.button`) and genres (`Type.card-subtitle`), year, length, score and status. Empty fields (unknown year, length, rating, genres) are blank strings. Film duration is `Xh YYm` with the minutes zero-padded (rounded to the nearest minute; under an hour shows `0h 45m`); score is `NN%` from `rating_tenths`; shows show their subtitle (D4) in the length column. Genres are joined with `", "` (no locale list separator exists in phase 1; record in `docs/i18n.md`). A poster card is `accessible-role: button`, label = title, description = line + state; a list row is `accessible-role: list-item`, label = title, description = non-empty visible fields joined with `", "`. The focus ring of a poster card goes around the artwork only; a list row rings the whole row. Dynamic parts and state labels use Fluent keys (`title-seasons`, `title-episodes`, `duration-hours-minutes`, `title-rating`, `state-unwatched`, `state-watched`, `state-in-progress`, etc.). | `docs/design/ui-spec.md:87-90`, `docs/design/mockup/app.css:242-250`, `docs/design/mockup/app.js:455-470`; existing `ListRow` uses `accessible-role: list-item` (`crates/koma-ui/ui/components/tile.slint:64`). |
| D9 | **New tokens and icons:** exact tokens in `theme/*.slint`, `theme-tokens.md` and `tests/theme.rs`: `Space.card-bulbs-gap: 8px`, `Space.bulb-corner-inset: 9px`, `Space.list-top: 24px`; `Size.bulb-corner-ring: 13px`, `Size.list-status-gap: 6px`, `Size.title-row-height: 92px`, `Size.list-poster-width: 48px`, `Size.list-poster-height: 72px`, `Size.poster-texts-height: 50px`, `Size.title-list-year: 120px`, `Size.title-list-length: 120px`, `Size.title-list-score: 72px`, `Size.title-list-status: 150px`; `Radius.list-poster: 3px`; `Type.list-meta` (Sans 400, 14 px, factor 1, weight 400) and `Type.list-score` (Display 700, 20 px, factor 1); `Palette.corner-bulb-ring` (`house` @ 55 %); `Elevation.glow-corner` (`offset-y 0`, `blur 10px`, `accent`). Icons: `squares-four`, `list`, `funnel`, `tag` from Phosphor `@phosphor-icons/core` 2.1.1 (MIT), the same npm package and archive already pinned in `crates/koma-ui/README.md:78-80` (archive SHA-256 `313332be6190b724da24107addd781799b48bf76b13963f24501112ffe1baadd`; the mock-up uses `ph-squares-four`, `ph-list`, `ph-funnel`, `ph-tag` at `docs/design/mockup/app.js:466-467, 736-737`, checked 2026-12-31). When fetching, record the four file names and the date 2026-12-31 in `crates/koma-ui/README.md` and add `Icons.named` arms for `funnel` and `tag`. | Values from `docs/design/mockup/app.css:134-139, 189-194, 236-250` and `docs/design/mockup/app.js`; existing token patterns in `crates/koma-ui/ui/theme/{size,space,type,palette,elevation,icons}.slint`; `crates/koma-ui/tests/theme.rs` checks every token. |
| D10 | **Verify rows:** V-124 stays open in 8a and is closed in 8b after the Vulkan validation-layer check with real cards (or left open with the finding if it fails). The next free register number is **V-139**; use V-139 for the scale-factor change on a multi-monitor setup if it is not checked on real hardware (Linux and Windows). V-46 was closed on 2026-12-31 by the post-merge release dry run (run 52988220822), recorded with pull request 8a; V-135 stays open. | `docs/verify-register.md:58-59, 86, 110`; the arm64 dry run of 2026-12-31 closed V-46 and left V-135 open; the task instructions reserve V-139. |
| D11 | **Data shapes and request protocol:** `data.rs` gains `TitleData { card, placeholder }`, `TitlesListData`, `TitlesGenresData`, `TitlesCardsData`, `PictureSize { Grid, Row }` and `PictureRequest { key, item, size }`. `TitlesPage` owns `visit`, one `list_request`/`genres_request`/`cards_request` serial and pull-style `needs_*` methods; responses are accepted only when `visit` and serial match. A request in flight is not repeated until accepted or superseded. The card cache is an LRU capped at 512 entries and never evicts an id in the current span. | Keeps the view-model pure and testable, drops stale answers without a cancel channel, and bounds memory while scrolling a 50,000-item library. |
| D12 | **Bridge lifetime:** `TitlesBridge.films`/`.shows` are fixed properties (one `TitlesState` per tab), each with a `[TitleCardCell]` cells model aligned one-to-one with the `Grid`/`Rows` `cells` model. Folder pages keep a per-scope model in `Bridge.folders` like today. `Bridge::show_titles` takes an image resolver; `Bridge::apply_pictures` matches requests to rows; `Bridge::clear_pictures(scope, clear_titles)` drops a gone page's images and requests. | Only one Films tab page or one Shows tab page exists at a time; a fixed bridge property avoids per-scope model lookup in Slint and mirrors `FilesBridge.files`. A rapid tab switch back while a page fades is transient and accepted; tests cover it. |
| D13 | **Pictures wire:** new `koma-app/src/pictures.rs` owns `Wants` (page → requests and `PictureId` reverse map): `set(page, requests, scale) -> Vec<Wanted>`, `remove(page)`, `requests_for(arrived)`, `size_bucket(PictureSize)`. Page number is `scope.0 as u64`. In the notifier hook, after `Artwork::on_phase` returns arrived ids, drop the service borrow, clone the matching `slint::Image`s and requests into owned pairs, then call `Bridge::apply_pictures`. Pages are cleared only after their navigation ends; scale changes re-render active picture pages and resend wants at the new `window.scale_factor()`. | Pull request 6b left `Artwork::want` and the arrived ids unused (`koma-app/src/artwork.rs:393, 457, 508`; `window.rs:641-689`); this is the first screen that needs them. Re-borrowing `pictures` during a model change would panic or call back into the service. |
| D14 | **Visible job wish:** `Databases::raise_enrich(&[ItemId])` runs one `UPDATE jobs SET priority = max(priority, ?VISIBLE) WHERE kind = 'enrich' AND target IN (SELECT value FROM json_each(?))`; it **only raises existing jobs**, never creates one. `JobInbox` gets a `visible: BTreeSet<ItemId>` slot; `koma-jobs` applies the wish at the start of a step (before `missing` and picking a job), through the job thread and not `koma-store` (plan 7 note 1022). | `enqueue_job` inserts even when no job exists (`koma-db/src/jobs.rs:508-514`), so raising cannot use it; an already-enriched title would be re-fetched on every visit. A running job keeps its row until completion, and a raise applied after it is safe. |
| D15 | **Menu and callback plumbing:** `TitlesBridge` callbacks are `open-sort(scope, kind, anchor: Place)`, `chosen(scope, kind, node)` and `visible(scope, kind, first, end)`. `AppState` stores `(menu_scope, kind)` when it opens the sort menu, handles `Event::Chosen { menu, token }`, calls `shell.refresh_menu` for order choices (keep-open) and clears the stored menu when `shell.overlays().current_menu()` no longer names it. `AppState::on_event` gains `strings: &Strings` (needed to rebuild menu labels); callers and tests update. | `Shell::open_menu` returns a scope (`shell.rs:667-678`), `Shell::refresh_menu` needs the open scope (`683-696`), and labels come from Fluent. |
| D16 | **Folder title cards reuse the same cell pipeline:** `FolderData.titles: Vec<TitleData>`; `FolderPage` builds `TitleCardCell`s only for the visible span and exposes `titles_visible(first, end)`, `titles_count` and `wanted_titles()`. Folder page uses the shared `TitleCardCell` Slint struct and `PosterCard`; old `TitleCell { title, year }` is removed. | Plan 7 line 1021 asks for posters in the folder page; reusing the same formatting/bulb/placeholder code avoids two card styles and keeps the folder grid virtualised. |

## What Was Checked
On 2026-12-31 in the worktree for `feat/titles-ui-step11` from `main` `b242234` (pull request #188 merged). Nothing was built or measured for this plan.

| Fact | Source |
|---|---|
| `Card` fields: `id, kind, key, title, show_title, year, state, progress, poster, backdrop, blurhash, wash, length, rating_tenths, genres`; `Debug` shows only `id` | `crates/koma-core/src/library.rs:88-129` |
| `CardKind::Show { seasons, episodes, watched }`; `Episode` has show/season/episode; `Progress::{Unwatched,InProgress,Watched}`; `ItemState { position, watched, favourite }` | `crates/koma-core/src/library.rs:132-157`; `crates/koma-core/src/item.rs:134-152` |
| `TitleQuery { kind, progress, genre, favourite, order, limit }`; `TitleOrder::{Added,Title,Year,Rating,Length}`; `Genre { name, title }`; `TitleKind::{Film,Show}` | `crates/koma-core/src/library.rs:159-230` |
| `Databases::titles(&TitleQuery)` returns ordered/filtered `Vec<ItemId>`, uses covering indexes; `TitleQuery` default is everything by `Added` | `crates/koma-db/src/queries.rs:488-505`; `crates/koma-core/src/library.rs:600-611` |
| `Databases::cards(&[ItemId])` keeps requested order, omits items not in the library, borrows episode backdrop/wash from the show, reads poster/blurhash/wash/length/rating/genres in three statements inside one `with_hidden` snapshot | `crates/koma-db/src/queries.rs:584-625` |
| `Databases::genres(TitleKind)` returns genre names alphabetical with a title id per genre (one pass; filter menu only needs `.name`) | `crates/koma-db/src/queries.rs:516-533` |
| Indexes already exist: `item_genres_by_genre`, `titles_by_added/title/year/rating/length`, `others_by_title`, `episodes_by_show`, `user_state_in_progress` | `crates/koma-db/src/schema.rs:73-79, 144-149, 299` |
| `Databases::enqueue_job` is an upsert that creates a row; `job_priority::VISIBLE = 100`, `DETAILS = -10`; `queue_all_details` queues every matched/kept title | `crates/koma-db/src/jobs.rs:268-274, 508-514`; `crates/koma-core/src/jobs.rs:205-214` |
| Jobs trigger `enrich_added`/`enrich_changed` creates `Enrich` jobs at `-10` for episodes/other and matched/kept films/shows | `crates/koma-db/src/schema.rs:244-254` |
| `koma-artwork::mix_room_rgb` is public and mixes 40 % artwork, 60 % house; `Palette.room-from` uses `artwork.mix(house, 0.4)`; `Artwork.placeholder` defaults to `Palette.velvet` | `crates/koma-artwork/src/colour.rs:43-49`; `crates/koma-artwork/src/lib.rs:16`; `crates/koma-ui/ui/theme/palette.slint:87-89`; `crates/koma-ui/ui/components/artwork.slint:7` |
| `SizeBucket::Row` is 48 × 72, `Grid` 168 × 252; `PictureId::new(key, bucket, scale)`; `Wanted { id, item }`; `TEXTURE_BYTES = 256 MiB`; `FRAME_BYTES = 4 MiB`, `FRAME_PICTURES = 16` | `crates/koma-artwork/src/decode.rs:21-58`; `crates/koma-artwork/src/cache.rs:10-24, 40`; `crates/koma-artwork/src/queue.rs:13-28` |
| `Artwork::want(page, Vec<Wanted>)` (highest page number first), `picture(&PictureId)`, `before_frame`, `on_phase` returns `Vec<PictureId>`, `retry`; `Loaded::{Ready,Missing,Failed}`; `StagedPicture::new/record`; `slint::Image::try_from` in `window.rs` | `crates/koma-app/src/artwork.rs:30-42, 325-337, 393-435, 447-525`; `crates/koma-render/src/artwork.rs:8-93`; `crates/koma-app/src/window.rs:52-55, 611-689` |
| Nothing calls `Artwork::want` in production code yet (only tests and the lifecycle test) | grep of `crates/koma-app/src` |
| `koma-ui-model` has only `fluent-bundle`, `koma-core`, `tracing`; no Slint dependency; `koma-core::Card` is re-exported | `crates/koma-ui-model/Cargo.toml`; `crates/koma-core/src/lib.rs:35-39` |
| `TitlesBridge` can use `OverlayBridge`'s `Place` type (already used by `Select` and `TopBar`); `Menu` items support `Item::opening`, `tick`, `toggle`, `keep_open`, `danger`, `icon`, `hint`; `Overlays::activate_in_menu` leaves the menu unless `keep_open`; `refresh_menu` matches the level and selected row by position | `crates/koma-ui/ui/overlays/bridge.slint:10-15`; `crates/koma-ui-model/src/overlay.rs:84-153, 397-403, 518-533`; `crates/koma-ui-model/src/shell.rs:667-696, 752-773` |
| `Shell::open_menu`/`refresh_menu` and `Event::Chosen { menu, token }`; `Event::ItemMenu` exists and `AppState` ignores it (`_ => {}`); `AppState::on_event` currently takes no `Strings` | `crates/koma-ui-model/src/shell.rs:32-65, 301, 667-696, 752-773`; `crates/koma-app/src/actions.rs:244-271` |
| `AppState` has `sync_active_page` (`&mut self`), `re_show_active` (`&self`), `on_updates`, `on_tick`, `RefreshGate` 1 s; `re_show_active` currently handles only Files/Folder/Library | `crates/koma-app/src/actions.rs:28-71, 275-378, 582-725` |
| `Outbox::Updates` has `files`, `folder`, `listing`, `library`, `settings`, `sources`, `library_changed`, `picked`, `retry`, `messages`; `StoreInbox` replaces one waiting request per `View` discriminant | `crates/koma-app/src/outbox.rs:97-123`; `crates/koma-app/src/store_thread.rs:101-113, 164-168, 259-268` |
| `Store::view` handles Files, Folder, Library, Settings and puts one slot; a failed view sets `read_again` and retries after rest | `crates/koma-app/src/store_thread.rs:501-529` |
| `Store::folder` already calls `databases.cards(&ids)` to separate titles from other videos | `crates/koma-app/src/store_thread.rs:572-616` |
| `JobInbox`/`Asked` hold `missing` and `refresh`; `Jobs::work` queues missing items at `VISIBLE` before `pick_job`; `Workers::picture_missing` forwards to it | `crates/koma-app/src/job_thread.rs:79-200, 253-262`; `crates/koma-app/src/workers.rs:404-410` |
| `Grid` columns = `max(1, floor((width - 2*page_inset + grid-column-gap) / (cell-width + grid-column-gap)))`; `Rows` uses one column; 2 rows overscan (`OVERSCAN = 2`); `ListBridge.slide` fills the `cells` model with `span.first..span.end`; `ListBridge.slide` also calls `shell.list_shows` | `crates/koma-ui/ui/shell/list.slint:14-66, 209-255`; `crates/koma-ui-model/src/focus/list.rs:45-70`; `crates/koma-ui/src/bind.rs:205-212, 254-269, 521-538` |
| Existing `Control` gives focus ring, pointer, Enter, accessible action and `takes-focus`; `RoundButton` has kinds `detail` (48 px), `bar` (40 px), `close`, `picture`; `Card` has `lifts`, ring on artwork and children over art; `Artwork` fades with `Motion.artwork` when `source.width > 0`; `Bulbs` has `accessible-role: progress-indicator` and `accessible-label` | `crates/koma-ui/ui/components/control.slint:6-126`; `button.slint:76-122`; `card.slint:8-57`; `artwork.slint:4-25`; `bulbs.slint:34-52` |
| `Strings` static properties must equal the no-variable keys of `koma.ftl` in order (tested); `show_strings` sets every property; `lint-tokens` rejects colour/length/duration literals and literal user-visible strings outside `Strings` | `crates/koma-ui-model/src/strings.rs:219-228`; `crates/koma-ui/src/bind.rs:800-914`; `xtask/src/tokens.rs:1-200` |
| Existing theme tokens and theme test cover `Space`/`Size`/`Type`/`Palette`/`Elevation`; `bulb-row-grid = 12`; `poster-grid` 168 × 252; `tile-texts-height` 50 exists but is documented for tiles; `icon-caret` 13; `glow-bulb` 6 px | `crates/koma-ui/ui/theme/*.slint`; `crates/koma-ui/tests/theme.rs:645-714`; `docs/design/theme-tokens.md` |
| Folders page currently shows "Films and shows" as `Rows` of `ListRow` (title/year), and rows have `lights: false`; `FolderView.titles` is a full `Rc<Vec<TitleEntry>>`; `TitleRow` has only `item,title,year` | `crates/koma-ui/ui/pages/folder.slint:222-251`; `crates/koma-ui-model/src/files.rs:95-103, 155-174, 228-244, 697-717`; `crates/koma-ui-model/src/data.rs:86-103` |
| `TestPage` in `test-window.slint` builds its own Films/Shows grids and also embeds `Screen`; `Gallery` uses its own `FilmsPage`; `Page` calls `FocusBridge.inserted` in `init` | `crates/koma-ui/tests/test-window.slint:216-319`; `crates/koma-ui/examples/gallery.slint:601-617`; `crates/koma-ui/ui/shell/page.slint:20-24` |
| Verify register: V-124/V-125 open for pull request 8/9; V-46 closed (run 52988220822), V-135 open; no V-139; `docs/verify-register.md` last reviewed 2026-12-31 | `docs/verify-register.md:58-59, 86, 110` |
| Progress notes for pull request 8: take a picture out of models before it is no longer wanted; send the list again when scale changes; check scrolling/page changes with Vulkan validation layer (V-124); this is where `StagedPicture`, `slint::Image::try_from` and a real window meet; UI spec gets orders by rating/length (D4/D5 plan 3); thousands separator decision was listed for pull request 8 | `docs/progress.md:150-152, 202, 233` |
| Performance budgets: list/row p95 ≤ 10 ms (10k), ≤ 30 ms (50k); UI thread ≤ 2 ms p99; VRAM ≤ 256 MiB; RSS ≤ 400 MB browsing 10k; grid query measured 14.0/16.0 ms p95 at 50k (films), 14.7/16.6 (shows), cards of 60 shows 1.3/1.4 ms, genres of films 24.1/26.4 ms (52 ms for 50k films finding) | `docs/testing/performance.md:13-25, 878-918`; `docs/progress.md:238-239` |
| `cargo xtask check-docs` checks links and anchors (relative files, code spans ignored), every crate has a README and the ADR index matches | `xtask/src/docs.rs:1-213` |
| `cargo xtask ci` runs fmt, clippy, exclusions, lint-tokens, check-docs, identity, features, tests, doc tests, mutants; `--no-mutants` exists for arm64; `cargo xtask windows --base origin/main` and `cargo xtask macos` are the local cross checks | `xtask/src/gates.rs:103-106`; `docs/superpowers/plans/2026-12-29-phase1-step11-7-sources-and-scans.md:832-884`; `AGENTS.md` section 2 |

**Not confirmed [Verify]:**
- **V-139:** changing the window's scale factor (moving the window between monitors of scale 1 and 1.33/2) re-renders the active cards and resends the wanted list at the new physical size, and no old-size texture stays in a model. This is implemented in 8b Task 15 and tested with a fake scale in `pictures.rs`, but not checked on a real multi-monitor desktop. If not checked by hand in 8b, add V-139 to `docs/verify-register.md` (next free number) and leave it open.
- V-124: whether an element that keeps an old picture source stays harmless when its texture is gone is checked with Vulkan's validation layer in 8b Task 15; close only if the run is clean.
- Whether Slint 1.19.1 renders `[TitleCardCell]` indexed by `for index[i] in grid.cells` without a spurious default cell during a span change is tested headlessly in 8a Task 8; a manual gallery check follows. No new register row unless it fails on hardware.

## Findings and Notes That Name This Pull Request
- **From pull request 7f** (`docs/progress.md:150-152`): titles and videos in a folder are rows until pull request 8; choosing one does nothing until detail pages and a player exist; decisions on large counts (thousands separator) were assigned to pull request 8. **Decision for this plan:** no thousands separator is added in pull request 8 (existing `library-counts` and `files-count` have none; changing all counts is a separate UI decision); record it in `docs/progress.md` again for Settings/About or a later screen. Card activations do nothing until pull request 13 (D2).
- **From pull request 6b** (`docs/progress.md:202`): take a picture out of the models before it is no longer wanted; send the list again when the scale factor changes; check scrolling and page changes once with Vulkan's validation layer (V-124); this is the first place where `StagedPicture`, `slint::Image::try_from` and a real window meet. **Tasks 11, 14, 15.**
- **From pull request 3** (`docs/progress.md:233`): pull request 8's UI spec gets the rules of D4/D5 of plan 3 (orders by length/rating). **Task 1 adds them** (Length: longest first; shows by seasons then episodes, most first; missing lengths last. Rating: highest first, then title; missing ratings last) and corrects the mock-up note if needed (the mock-up sorts shows by an episode's minutes; it follows D4).
- **From pull request 3 known limits** (`docs/progress.md:238-239`): genres of films take 24.1/26.4 ms p95 at 50k items (52 ms for 50k films), and the mixed unchecked grids of both kinds are at ~29 ms; Films and Shows pages ask for one kind, so the mixed grids are not used by this pull request. The filter menu uses `genres(kind)`; the 50k-film case is an accepted finding, noted in Risks.
- **From plan 7** (`docs/superpowers/plans/2026-12-29-phase1-step11-7-sources-and-scans.md:1021-1022`): folder "Films and shows" gets posters; ask for pictures only through `Artwork::want` and put the ids that `on_phase` returns into the models; raise what is on the screen to `VISIBLE` through the inbox of the job thread, not from `koma-store`.
- **From pull request 7g/7h** (`docs/progress.md:43, 47, 55`): view-models live in `koma-ui-model` (ADR-0075) so their mutants rebuild in 0.8 s instead of 5.8 s; `window.rs` stays coverage-excluded and free of decisions. **8a Tasks 3–4 and Task 8; 8b Task 14–15.**

## Review Focus
1. **Virtualisation:** does any screen create a model row or element for a card off the visible span? Does `state.cells` always have one row per `grid.cells`/`rows.cells` entry in the same order? Does `Grid`/`Rows` `count` equal `ids.len()` even before cards load? Are only `ids[span]` cards requested and only `span` pictures wanted? Does a 50,000-item library stay within memory and 2 ms UI-thread work?
2. **Focus and keyboard:** page entry focus, Tab/Shift+Tab into and out of grid/list, arrow moves by columns/rows, focused cell scrolled away and back, sort menu focus on the ticked item, keep-open tick move keeps focus, submenu back with focus on opener, Clear filters focus moves to sort, no lost focus after library refresh, no focusable pointer-only elements.
3. **Accessibility:** poster card button label/description; list row list-item label/description; no duplicate progress-indicator semantics inside cards/rows; grid/list round buttons have labels and checked state; sort button has a name and description; empty/loading notes are reachable/read; focus rings are visible and never clipped.
4. **Redacted Debug and logs:** every new data/view/action type omits titles, genres, picture keys and paths from `Debug`; no log line in `actions`, `store_thread`, `pictures`, `job_thread` names a title or key; `TitleQuery` Debug already hides genre; new tests assert it.
5. **No literals outside theme:** `cargo xtask lint-tokens` passes; new tokens have exact values and tests; icons are the four SVGs only and their README entry is updated; no raw `#hex`, `px`, `ms` or user-visible string in new `.slint` files.
6. **Strings parity and order:** every static Fluent key has a `Strings` property in the same order; every dynamic string is formatted in `koma-ui-model` with tests; pseudo-locale check of the Films/Shows header and cards at 960 px finds no overflow; no title/genre in logs.
7. **Image requests and ordering:** `RenderTitles`/`RenderFolder` (model update) always precedes `Want` for the same page; when a span changes, rows leaving are removed before the want list drops their pictures; `apply_pictures` runs after all service borrows are dropped; `PageGone` clears wants and model images only after the transition; scale change clears old-size images before new wants.
8. **Reduced motion:** card lift, artwork fade, menu and scroll animations use `Motion` tokens and become instant with `Motion.reduced`; no timer runs when idle.
9. **Coverage and mutants:** 100 % regions/lines/functions; only `window.rs` excluded with updated reason; `cargo mutants --list --in-diff` per task and under the split budgets; headless tests include every new branch (stale visit/serial, missing cards, genre disappearance, empty states, focus moves, scale).
10. **Data correctness:** `TitleQuery` mapping (kind, progress, genre, favourite false, limit none, order), bulbs formula boundaries and rounding, show seasons 0, unknown fields blank, placeholder from wash, no schema change.

---

# Pull Request 8a: Models, Tokens, Components and the Titles Screen

Branch `feat/titles-ui-step11` from `main` (`b242234`). The app does not show the new page until 8b; `Screen` renders `TitlesScreen` with empty bridge state, which is harmless (the Films and Shows tabs show the loading note until 8b wires reads). Every task keeps the workspace compiling and tests green.

### Task 1: UI Spec, Mock-up and Design Notes for the New States
**Files:** `docs/design/ui-spec.md`, `docs/design/mockup/app.js`, `docs/design/mockup/app.css`, `docs/superpowers/specs/2026-12-28-step11-app-integration-design.md`

- [x] Update `docs/design/ui-spec.md`:
  - §1/§2.2: no `All | Synced` control in phase 1 (already hidden in §1); note that activating a card does nothing until detail pages are built (D2).
  - §2.2 header/count/sort: count with active filters in lowercase as in the mock-up (`20 films, western`); sort button shows current sort plus active filters; default ticked order **Recently added**; order choices keep the menu open, Show/Genre choices close it (D7).
  - §2.2 grid: bullet formula from D5 (`12` bulbs for in progress, `clamp(round(12*...), 1..=12)`, corner bulb for unwatched, none for watched/in-progress); uniform grid pitch rule D6 (if it needs wording in the spec).
  - §2.2 show subtitle D4 (`N seasons` when seasons > 0, `N episodes` when seasons == 0); notes that length/score/year/genres show blank when unknown.
  - §2.2 loading, empty library and filtered-empty states from D3 with exact wording and buttons; Clear filters is a focusable link below the body and focus returns to the sort button.
  - §2.2 orders by length and rating from plan 3 D4/D5 (longest/highest first, missing last; shows by seasons then episodes).
  - §5 Artwork: replace "placeholder in the title's dark colour" with D1 wording (`room-from(wash)`, `velvet` without artwork; `BlurHash` not decoded yet).
  - §5/§2.2 list row fields and formats D8 (duration `Xh YYm`, score `NN%`, genres `, `).
- [x] Update `docs/design/mockup/app.js` and `app.css`:
  - Films/Shows only show "Looking…" before any list exists; keep previous view when sorting/filtering (a small loading example or comment is enough if the mock-up's static state can show it; add a state reachable from the Mock-up menu if it adds a new screen state).
  - Empty library (`No films yet` / `No shows yet` + `Add files`) versus filtered empty (`No matches` + body + `Clear filters` on its own line, focusable); currently `app.js:468` shows "No matches" for an empty library.
  - Show subtitle for `seasons === 0` → episodes (`fmtLen` / `posterCard`, `app.js:113, 124-131`); unknown year/length/rating blank; remove nothing else from the mock-up's finished-product controls.
  - Keep `All | Synced` in the mock-up as the finished product (UI spec §1 hides it in phase 1).
- [x] Add dated notes (2026-12-31) to `docs/superpowers/specs/2026-12-28-step11-app-integration-design.md`: §4.4 says `Card.blurhash` is not decoded in pull request 8 and the placeholder is `room-from(wash)`/`velvet` (D1); §6 row 8 is split into 8a and 8b at a later note when 8a lands.
- [x] Refresh `docs/design/screens/` stills only if a still changes visually (03, 04 and 12 are expected to stay visually the same; record why if not refreshed).
- [x] **Verify:** `cargo xtask check-docs`; open `docs/design/mockup/index.html?screen=films` and `?screen=shows` by hand for the new states.
- [x] **Commit:** `docs(design): add films and shows states`
  - add loading, empty and no-match states to UI spec and mock-up
  - record placeholder, bulbs, pitch and sort button rules in the spec
- **Expected mutants:** 0.

### Task 2: Data Types for Titles and Pictures (`koma-ui-model`)
**Files:** `crates/koma-ui-model/src/data.rs`, `crates/koma-ui-model/src/data.rs` tests

Write tests first, then add (all with custom `Debug` redacting titles, genres and keys; `Clone`, `PartialEq`, `Eq`):
```rust
pub struct TitleData { pub card: Card, pub placeholder: Option<[u8; 3]> }
pub struct TitlesListData { pub visit: u64, pub request: u64, pub kind: TitleKind, pub ids: Vec<ItemId> }
pub struct TitlesGenresData { pub visit: u64, pub request: u64, pub kind: TitleKind, pub names: Vec<String> }
pub struct TitlesCardsData { pub request: u64, pub kind: TitleKind, pub cards: Vec<TitleData> }
pub enum PictureSize { Grid, Row }
pub struct PictureRequest { pub key: String, pub item: ItemId, pub size: PictureSize }
```
- [x] `TitleData::Debug` prints only `card: ItemId(…)` and whether a placeholder exists; use `koma_core::Card` (its `Debug` is already redacted, `library.rs:123-129`).
- [x] `TitlesListData`/`TitlesCardsData` `Debug` shows `kind`, `visit`/`request` and counts, not `ids` contents or titles; `TitlesGenresData` shows the count and no genre names; `PictureRequest` shows `item` and `size`, never `key`.
- [x] `TitleKind`, `Card`, `ItemId` come from `koma-core`; no new dependency.
**Tests:** `debug_output_holds_no_titles_genres_or_keys` (Secret title, "Secret genre", "secret-key"), `fields_are_kept_for_equality` (two `TitleData` differ by placeholder or card), `picture_size_distinguishes_grid_and_row`, `title_data_empty_placeholder`. No accidental agreement: different ids, titles, genres and keys.
- [x] **Verify:** `cargo test -p koma-ui-model data`
- [x] **Commit:** `feat(model): add title data types` (29 chars)
  - add TitleData, list, genre and card read snapshots
  - add PictureSize and PictureRequest with redacted debug output
- **Expected mutants:** 5.

### Task 3: Formatting, Strings and Menu Items (`koma-ui-model`, `koma-ui`)
**Files:** new `crates/koma-ui-model/src/titles.rs` (primitives only) and `titles/tests.rs` (or `#[cfg(test)] mod tests`); `crates/koma-ui-model/src/lib.rs`; `crates/koma-ui-model/i18n/en/koma.ftl`; `crates/koma-ui/ui/strings.slint`; `crates/koma-ui/src/bind.rs` (`show_strings`)

Write tests first for every formatter and menu. Add pure functions/types (names may be adjusted, but keep the API reference in this plan in step):
```rust
pub enum TitlesMode { Grid, List }
pub enum ShowFilter { All, Unwatched, InProgress }
pub enum TitleState { Unwatched, InProgress(u8), Watched }
impl Film/Show helpers:
pub fn query(kind: TitleKind, order: TitleOrder, show: ShowFilter, genre: Option<&str>) -> TitleQuery
pub fn state(card: &Card) -> TitleState
pub fn subtitle(card: &Card, strings: &Strings) -> String
pub fn length_label(card: &Card, strings: &Strings) -> String
pub fn score_label(card: &Card, strings: &Strings) -> String
pub fn genres_label(card: &Card) -> String
pub fn count_label(kind: TitleKind, count: usize, show: ShowFilter, genre: Option<&str>, strings: &Strings) -> String
pub fn sort_label(order: TitleOrder, show: ShowFilter, genre: Option<&str>, strings: &Strings) -> String
pub fn state_label(state: TitleState, strings: &Strings) -> String
pub fn description_card(card: &Card, strings: &Strings) -> String
pub fn description_row(card: &Card, strings: &Strings) -> String
pub fn picture_request(card: &Card, size: PictureSize) -> Option<PictureRequest>
pub fn menu_items(order: TitleOrder, show: ShowFilter, genre: Option<&str>, genres: &[String], strings: &Strings) -> Vec<overlay::Item>
pub fn menu_choice(token: i32, genres: &[String]) -> Option<TitlesChoice>
```
- [x] `query`: `kind: Some(kind)`, `progress: Some(Unwatched|InProgress)` or `None`, `genre` exact string, `favourite: false`, `order`, `limit: None`.
- [x] D5 bulb rule in `state` with integer arithmetic (clamp 1..=12; missing/zero denominator → 1; show `watched=0`/`episodes=0` → 1). `state` returns `InProgress(lit)` only when `Card.progress == Progress::InProgress`; `Unwatched`/`Watched` otherwise.
- [x] D4 subtitle (film year or `""`; show seasons plural or episodes plural when 0 seasons).
- [x] D8 formats: length rounds nanoseconds to minutes (`(nanos + 30e9) / 60e9` or `MediaTime` millis), minutes zero-padded, `Xh YYm`; shows use subtitle; rating `{rating_tenths}%`; genres and descriptions joined with `", "` with empty pieces omitted; description card = non-empty `[line, state_label]`; description row = non-empty `[genres, year, length, score, state_label]`.
- [x] Fluent keys in `koma.ftl` (order kept with `strings.slint`): static `sort-added`, `sort-title`, `sort-year`, `sort-rating`, `sort-length`, `sort-show`, `sort-genre`, `filter-all`, `filter-unwatched`, `filter-in-progress`, `filter-any-genre`, `view-grid`, `view-list`, `titles-looking`, `titles-no-matches`, `titles-empty-films`, `titles-empty-shows`, `titles-no-match-films`, `titles-no-match-shows`, `titles-clear-filters`, `sort-description`, `state-unwatched`, `state-watched`, `state-in-progress`, `count-unwatched`, `count-in-progress`; dynamic `titles-count-films`, `titles-count-shows`, `titles-count-films-filtered` (`{ $count }` plural, `{ $filters }`), `titles-count-shows-filtered`, `titles-filters-join` (`{ $first }, { $second }`), `title-seasons`, `title-episodes`, `duration-hours-minutes` (`{ $hours }h { $minutes }m`), `title-rating` (`{ $rating }%`). The exact key list is finalised when the test `the_pseudo_locale_is_longer_and_has_accents` and `every_static_key_has_a_property_and_every_property_a_key` pass.
- [x] Count line: `N films` / `N films, western, unwatched` (count-lowercase progress words via `count-unwatched`/`count-in-progress`; genre via `to_lowercase()` as mock-up does; filters order: genre then Show filter as mock-up `libState` note; join max two filters with `titles-filters-join`); sort label: `Recently added, Western, Unwatched` (menu casing, genre as stored; filter order genre then Show per mock-up `filt` at `app.js:465`). No filters → no suffix.
- [x] Menu items: orders tokens `0..=4`, `keep_open: true`, tick current; separator; `Show` (`Item::opening`, icon `"funnel"`) with tokens `10..=12` and ticks; `Genre` (`icon: "tag"`) with `Any genre` token `100`, each genre token `100 + index + 1`, tick current; no `keep_open` on submenu items. `menu_choice` returns `Order/Show/Genre` for valid tokens, `None` otherwise (bounds checked). `TitlesChoice` enum with redacted Debug.
- [x] `Strings` properties added in the same order as `koma.ftl`; `show_strings` sets all of them exactly once.
**Tests:** `query_maps_every_order_and_filter`, `unknown_values_are_blank`, `film_subtitle_is_its_year`, `show_subtitle_seasons_and_episodes_zero`, `bulbs_round_and_clamp_at_boundaries` (film 0, tiny, half, 0.99, no length, exactly full; show 0/0, watched 0, 2/3, all but one), `watched_and_unwatched_have_no_bulbs`, `durations_round_and_pad` (`59m→0h 59m`, `119.5m→2h 00m`, zero/None), `score_percent`, `genres_and_descriptions_join_without_empty_pieces`, `count_and_sort_labels_with_filters_in_lower_and_stored_case`, `menu_ticks_keep_open_icons_and_tokens`, `menu_tokens_out_of_range_are_none`, `strings_parity_and_order` (existing test passes), `placeholders_redact`. Verify pseudo-locale count labels do not panic.
- [x] **Verify:** `cargo test -p koma-ui-model titles` and `cargo test -p koma-ui-model strings` and `cargo test -p koma-ui` (strings test in `koma-ui-model` includes `strings.slint`; `cargo test -p koma-ui --lib` checks build).
- [x] **Commit:** `feat(model): format titles and menus` (35 chars)
  - format counts, seasons, episodes, durations, scores and descriptions
  - build sort menu items, ticks, tokens and their string keys
- **Expected mutants:** 12.

### Task 4: `TitlesPage` View-Model (`koma-ui-model`)
**Files:** `crates/koma-ui-model/src/titles.rs`, `crates/koma-ui-model/src/titles/tests.rs`, `crates/koma-ui-model/src/lib.rs`

Write the state-machine tests first. Add:
```rust
pub const CARD_CACHE: usize = 512;
pub enum TitlesIntent { SetView(TitlesMode), ClearFilters, Activate(ItemId), AddFiles }
pub struct ListRequest { pub visit: u64, pub request: u64, pub kind: TitleKind, pub query: TitleQuery }
pub struct GenresRequest { pub visit: u64, pub request: u64, pub kind: TitleKind }
pub struct CardsRequest { pub request: u64, pub kind: TitleKind, pub ids: Vec<ItemId> }
pub struct VisibleChange { pub cards: Option<CardsRequest>, pub items: Vec<ItemId>, pub changed: bool }
pub struct TitleCell { pub index: usize, pub loaded: bool, pub title: String, pub line: String, pub genres: String, pub year: String, pub length: String, pub score: String, pub state: TitleState, pub picture: Option<PictureRequest>, pub placeholder: Option<[u8; 3]>, pub description: String }
pub struct Note { pub title: String, pub body: String, pub clear_filters: bool, pub add_files: bool }
pub struct TitlesView { pub count: String, pub sort_label: String, pub grid: bool, pub total: usize, pub cells: Rc<Vec<TitleCell>>, pub note: Option<Note> }
pub struct TitlesPage { /* kind, visit, query/applied query, serials, ids, genres, cards, span, shown entries, focused-after-clear... */ }
```
Methods:
- `new(kind, visit)`, `kind()`, `visit_number() -> u64`, `visit(&mut self, visit)` (new visit; bump all serials; keep old content and displayed note; mark list and genres due; request cards again after new list), `refresh()` (same list+genres due, same visit; keeps old grid).
- `needs_list() -> Option<ListRequest>`, `needs_genres() -> Option<GenresRequest>`, `needs_cards() -> Option<CardsRequest>`: set an in-flight serial only when needed; return `None` while in flight; a new need bumps the serial.
- `list(TitlesListData) -> bool`, `genres(TitlesGenresData) -> bool`, `cards(TitlesCardsData) -> bool`: accept only matching visit/serial; `list` stores `ids` and `applied` query/count, prunes card cache to ids; `genres` stores sorted names and, if the chosen genre is no longer present, clears `genre` and returns true with a new list need; `cards` merges `TitleData` into the bounded LRU (never evicts current span). Reject stale returns false.
- `visible(first, end) -> VisibleChange`: clamps to ids length (0 before ids), stores span, returns missing card ids for ids[first..end] via `needs_cards`, visible ids in span order, whether span/cells changed. Repeated same range yields `changed: false` and no new cards request while one is in flight; a new range supersedes the previous cards request.
- `chosen(node) -> Option<TitlesIntent>`: `"grid-view"`, `"list-view"`, `"clear-filters"`, `"add-files"`, `"titles/N"` (index parsed, in-range id → `Activate`). Out-of-range/unknown → `None`.
- `set_view(mode)`, `clear_filters()`, `apply(choice: TitlesChoice) -> bool`: `clear_filters` leaves `order` untouched, sets `show = All`, `genre = None`, and marks the list due; `apply` sets order/show/genre and marks the list due on change (a genre not in `genres` is ignored). Per-tab state is the caller's two `TitlesPage`s.
- `menu_items(strings)`, `menu_choice(token)` delegates to Task 3 with current state/genres.
- `show(strings, focused) -> (TitlesView, Moved)`: uses the applied query and ids for count/note/list (the previous grid stays during a pending read) and the current query for `sort_label`. It builds one `TitleCell` per index in the clamped span. A card not yet loaded has `loaded: false`, empty strings, `description: ""`, `picture: None`, `placeholder: None` and `state: TitleState::Unwatched`; bind maps `loaded: false` to Slint `TitleStateUi::loading` before reading `state`, and tests cover both the unloaded and the loaded row.
  - `note`: `None` if applied ids non-empty; `Loading` if ids `None` (note body `titles-looking`, empty title, no buttons); `NoTitles` if empty and applied filters all default (title `titles-empty-films/shows`, body `files-empty`, add_files true); `NoMatches` if empty and any filter active (title `titles-no-matches`, body `titles-no-match-*`, clear_filters true). While a pending read after clear filters, applied query still shows old NoMatches note until list accepted (then note follows new applied query) — focus `Moved` from `clear-filters` to `"sort"` when new entries lack it.
  - Focus entries in reading order: `sort`, `grid-view`, `list-view`, plus `clear-filters` or `add-files` when the note shows them; `follow` like `files.rs:316-327`; `Moved` only when old focused entry exists and new node differs.
- `wanted() -> Vec<PictureRequest>`: the picture request of every loaded span cell, in span order, one per row (no dedupe: `PictureQueue::ask` merges two entries with the same picture id and keeps both items for `retry`, and the order decides loading priority). A fixture with two items sharing a poster key checks that both are kept in order.
- `visible_items() -> Vec<ItemId>` span ids for raise.
- `Debug` for `TitlesPage` redacts genre/titles/keys.
**Tests:** fresh page is loading and requests list+genres once; list accepted only for visit+serial; stale list/genres/cards dropped; `visit` drops old answers and keeps old grid until new accepted; sort/filter change keeps old grid and updates sort label; filter+genre menu choices; genre disappears → cleared and new list request; empty library note + add-files; filtered empty note + clear-filters + focus moves to sort after new list; loading note only before first list; `visible` clamps, requests only missing cards, supersedes in-flight, repeated range quiet, out-of-range end; cards cache cap with 512 entries and current span kept; `wanted` order/pictures; `chosen` nodes; activate returns id in index order not id order; Debug redaction. No `TitlesPage` API accepts a real database.
- [x] **Verify:** `cargo test -p koma-ui-model titles`
- [x] **Commit:** `feat(model): add titles page state` (33 chars)
  - add request serials, stale answer drops and span card requests
  - add filter, menu, cache, note and focus state with tests
- **Expected mutants:** 18.

### Task 5: Theme Tokens and Icons (`koma-ui`)
**Files:** `crates/koma-ui/ui/theme/size.slint`, `space.slint`, `type.slint`, `palette.slint`, `elevation.slint`, `icons.slint`; new `crates/koma-ui/assets/icons/{squares-four,list,funnel,tag}.svg`; `crates/koma-ui/tests/theme.rs`; `docs/design/theme-tokens.md`; `crates/koma-ui/README.md`

- [x] Add exact tokens/values from D9 (`Space`, `Size`, `Radius`, `Type`, `Palette`, `Elevation`) to the theme globals and the corresponding tables in `theme-tokens.md`; add assertions in `tests/theme.rs` (types and colours compared as the file does; note `palette.room-from` test remains).
- [x] Add `Icons.squares-four`, `Icons.list`, `Icons.funnel`, `Icons.tag`, and `Icons.named` arms `"funnel"`/`"tag"`; copy the four Phosphor SVGs from the pinned archive (`@phosphor-icons/core` 2.1.1, MIT, archive SHA-256 at `crates/koma-ui/README.md:79-80`), LF line ends; update the README's fetch date (2026-12-31) and `theme-tokens.md` §10; verify the SVGs parse in Slint and have no external references.
- [x] `Type.list-meta = { family: text-family, size: 14px, weight: 400, line-height-factor: 1, letter-spacing: 0px, italic: false }`; `Type.list-score = { family: display-family, size: 20px, weight: 700, line-height-factor: 1, letter-spacing: 0px, italic: false }`; `Palette.corner-bulb-ring = root.house.with-alpha(55%)`; `Elevation.glow-corner = { offset-y: 0px, blur: 10px, color: Palette.accent }`.
**Tests:** `cargo test -p koma-ui --test theme`; `cargo xtask lint-tokens`; `cargo xtask check-docs`.
- [x] **Verify:** above commands and `cargo check -p koma-ui`.
- [x] **Commit:** `feat(ui): add title card tokens and icons` (41 chars)
  - add card, list and corner bulb tokens to theme and docs
  - add squares-four, list, funnel and tag icons from Phosphor
- **Expected mutants:** 0 (theme/Slint and test-only edits; no Rust library source).

### Task 6: Slint Components (`PosterCard`, `TitleListRow`, `LinkButton`, Sort Button)
**Files:** new `crates/koma-ui/ui/components/poster-card.slint`, `title-row.slint`, `link.slint`, `sort-button.slint`; edits `crates/koma-ui/ui/components/artwork.slint` (maybe no change), `bulbs.slint` (add `described`/hide semantics), `button.slint` (`RoundButton.checkable`); no Rust

- [x] `Bulbs` gets `in property <bool> described: false` (when true `accessible-role: none` and empty label) so cards and rows are read once through their own description; existing `Bulbs` uses keep the default role/label. Add test usage in Task 8.
- [x] `RoundButton` gets `in property <bool> checkable: false`; `accessible-checkable: root.checkable; accessible-checked: root.lit`; default false leaves existing buttons unchanged.
- [x] `PosterCard` (inherits `Control`): properties `title`, `line`, `source: image`, `placeholder: color: Palette.velvet`, `unwatched: bool`, `bulbs: int` (0 none; 1..=12 lit), `description: string`; fixed 168 × 252 art + `Space.poster-texts-height` texts + bulbs in gap; control height = `Size.poster-grid-height + Size.poster-texts-height + Space.card-bulbs-gap + Size.bulb-small` (315), `ring-radius: Radius.print`, `ring-y: -lift`, `ring-height: Size.poster-grid-height`; hover lift `Space.card-lift` with `Motion.hover`; `Artwork` with `placeholder` and `source`; `CornerBulb` child when `unwatched` (13 px ring `Palette.corner-bulb-ring`, 9 px accent bulb with `Elevation.glow-corner`, inset `Space.bulb-corner-inset` 9 px right/top, `accessible-role: none`); title `Type.card-title`/line `Type.card-subtitle`, `accessible-role: button`, label title, description; bulbs row `Bulbs { count: 12; lit: bulbs; size: small; described: true; visible: bulbs > 0 }` positioned at y `Size.poster-grid-height + Space.poster-texts-height + Space.card-bulbs-gap`; all text inside role none; clickable area includes bulbs.
- [x] `TitleListRow` (inherits `Control`): properties `title, genres, year, length, score, state: TitleListState (enum from bridge or component enum), lit: int, description, source, placeholder`; height `Size.title-row-height` (92), padding top/bottom `Space.card-gap` (10), left/right `Space.list-inset` (12), gap `Space.list-gap` (20); hover fill `Palette.surface-hover-row`; ring radius `Radius.field` around full row; artwork 48 × 72 `Radius.list-poster`; title `Type.button`, genres `Type.card-subtitle`; columns `Type.list-meta` widths 120/120 and `Type.list-score` width 72; status width 150: in-progress → `Bulbs { count: 12; lit; size: small; described: true }`, unwatched → one small lit bulb + `Strings.state-unwatched` (`Type.card-subtitle`, `text-secondary`, gap `Size.list-status-gap`), watched → `Strings.state-watched`; list-state loading → empty status. Accessible role `list-item`, label title, description. All inner labels role none.
- [x] `LinkButton` (inherits `Control`): `text`, `accessible-role: button`, label text, `Type.button-small` accent colour, no fill, ring radius `Radius.badge` (or pill around text), hover no colour change unless spec says; used for Clear filters.
- [x] `SortButton` (inherits `Control`): properties `text`, `description`; pill height `Size.button-height-small` (38), `surface-control`, hairline, insets `Space.select-inset-start/end`, spacing `Space.button-gap-small` (8), `Type.control` text, `Icons.caret-down-bold` (`Size.icon-caret` 13, `text-secondary`), role `combobox`, label text, description; `clicked` is raised to parent (the screen opens the menu with its anchor).
- [x] No literals outside theme; no user-visible text literals (all text from properties/Strings).
**Tests:** `cargo test -p koma-ui --test theme`, `cargo xtask lint-tokens`, `cargo check -p koma-ui` (compiles Slint). Component behaviour is tested headlessly in Task 8.
- [x] **Verify:** above commands.
- [x] **Commit:** `feat(ui): add poster and title row cards` (40 chars)
  - add poster card, title list row, link and sort button components
  - hide described bulbs from accessibility and mark view toggles
- **Expected mutants:** 0.

### Task 7: `TitlesScreen`, `TitlesBridge`, `Screen` and Strings Wiring (`koma-ui`)
**Files:** new `crates/koma-ui/ui/pages/titles.slint`; edits `crates/koma-ui/ui/pages/bridge.slint`, `ui/pages/screen.slint`, `ui/app.slint`, `ui/strings.slint`, `crates/koma-ui/src/bind.rs` (`show_strings` for new static props if not complete)

- [x] `pages/bridge.slint`: add `import { Place } from "../overlays/bridge.slint";`; enums `TitleKindUi { films, shows }` and `TitleStateUi { loading, unwatched, inProgress, watched }`; struct
```slint
export struct TitleCardCell {
    title: string, line: string, genres: string, year: string, length: string, score: string,
    state: TitleStateUi, lit: int, source: image, placeholder: color, description: string,
}
export struct TitlesState {
    count: string, sort-label: string, grid: bool, total: int,
    note: bool, note-title: string, note-body: string, note-clear-filters: bool, note-add-files: bool,
    cells: [TitleCardCell],
}
export global TitlesBridge {
    in property <TitlesState> films;
    in property <TitlesState> shows;
    callback open-sort(scope: int, kind: TitleKindUi, anchor: Place);
    callback chosen(scope: int, kind: TitleKindUi, node: string);
    callback visible(scope: int, kind: TitleKindUi, first: int, end: int);
}
```
(Keep existing `TitleCell { title, year }` for the folder rows in 8a; 8b Task 11 replaces it with `TitleCardCell` and removes the old struct.)
- [x] `pages/titles.slint`: `TitlesScreen` inherits `VerticalLayout`; props `scope: int`, `viewport: length`, `films: bool`, `state: TitlesState`; page-bottom padding `Space.page-bottom`; header as described (title `Strings.tab-films/tab-shows` upper-case `Type.page-title`; count `Type.meta` bottom-padded `Space.card-gap`; tools horizontally right: `SortButton` with `text: state.sort-label`, `description: Strings.sort-description`, anchor from its absolute position/width/height passed to `TitlesBridge.open-sort(scope, kind, …)`; two `RoundButton kind: detail` grid/list with `Strings.view-grid/list`, icons `squares-four/list`, `lit: state.grid` / `!state.grid`, `checkable: true`, nodes `"grid-view"`/`"list-view"`, click → `TitlesBridge.chosen`).
  - Note area for `state.note` using `Space.note-top`, page inset, heading `Type.section` when non-empty, body `Type.body` width `Size.note-width` wrap, `LinkButton` node `"clear-filters"` when `note-clear-filters`, `Button kind primary` icon `Icons.plus` text `Strings.files-add` node `"add-files"` when `note-add-files`; padding top `Space.note-actions-top`.
  - Grid when `state.grid && state.total > 0`: wrapper `padding-top: Space.grid-top`; `grid := Grid { scope; node: "titles"; count: state.total; viewport: root.viewport; cell-width: Size.poster-grid-width; cell-height: Size.poster-grid-height + Size.poster-texts-height; for index[i] in grid.cells: PosterCard { … x: grid.cell-x(index); y: grid.cell-y(index); width: Size.poster-grid-width; height: Size.poster-grid-height + Size.poster-texts-height + Space.card-bulbs-gap + Size.bulb-small; scope; node: grid.id(index); title: cell.title; …; click → chosen } }`; local `property <Span> grid-span: grid.span; changed grid-span => TitlesBridge.visible(root.scope, kind, root.grid-span.first, root.grid-span.end)`; cell = `root.state.cells[i]` (bind model of same length/order; add a guard/test for out-of-range default).
  - List when `!state.grid && state.total > 0`: wrapper `padding-top: Space.list-top`; `rows := Rows { scope; node: "titles"; count: state.total; viewport: root.viewport; cell-height: Size.title-row-height; for index[i] in rows.cells: TitleListRow { x: rows.cell-x(index); y: rows.cell-y(index); width: rows.cell-width; height: Size.title-row-height; … } }`; local `list-span` changed handler calls `visible`.
  - Both share node `"titles"` so the focus list index survives the view toggle; nodes `grid-view`, `list-view`, `sort`, `clear-filters`, `add-files` are not numeric and do not clash with `titles/N` (README invariant).
- [x] `pages/screen.slint`: for `PageKind.films` and `PageKind.shows` render `TitlesScreen { scope: page.scope; viewport: root.viewport; films: page.kind == PageKind.films; state: page.kind == PageKind.films ? TitlesBridge.films : TitlesBridge.shows }`.
- [x] `app.slint`: export `TitleCardCell`, `TitleKindUi`, `TitleStateUi`, `TitlesBridge`, `TitlesState`; `strings.slint`: all new static properties in the exact FTL order (if not already done in Task 3); `show_strings` sets all.
- [x] **Verify:** `cargo check -p koma-ui`; `cargo test -p koma-ui-model strings`; `cargo xtask lint-tokens`; `cargo xtask check-docs`.
- [x] **Commit:** `feat(ui): add titles screen and bridge` (38 chars)
  - add TitlesBridge state, callbacks and the titles screen
  - route Films and Shows pages through the new screen
- **Expected mutants:** 0 (Slint files and static strings; Rust `show_strings` lines were counted in Task 3).

### Task 8: Bind Adapters, Gallery, Fixtures and Headless Tests (`koma-ui`)
**Files:** new `crates/koma-ui/src/bind/titles.rs`; edits `crates/koma-ui/src/bind.rs`, `src/lib.rs`; `crates/koma-ui/examples/gallery.slint`, `gallery.rs`; `crates/koma-ui/tests/test-window.slint`; `crates/koma-ui/src/bind/tests.rs` and new `crates/koma-ui/src/bind/tests/titles.rs`; updates to existing `bind/tests/{shell,shelf,pointer,files}.rs` where the `Screen`/fixture changes touch them

- [x] `bind/titles.rs`:
```rust
pub(super) struct Titles {
    films: TitleModel,
    shows: TitleModel,
}
struct TitleModel { cells: Rc<VecModel<ui::TitleCardCell>>, requests: Vec<Option<PictureRequest>> }
impl Bridge {
    pub fn show_titles(&self, scope: Scope, kind: TitleKind, page: &mut TitlesPage, strings: &Strings, image: impl Fn(&PictureRequest) -> Option<slint::Image>);
    pub fn apply_pictures(&self, pictures: &[(PictureRequest, slint::Image)]);
    pub fn clear_titles(&self, kind: TitleKind);
    pub fn clear_pictures(&self, scope: Scope, titles: Option<TitleKind>);
}
```
  - `show_titles`: `focused_in(scope)` → `page.show`; convert view to `ui::TitlesState`/`TitleCardCell` rows via `keep`/rows helper so existing elements keep their identity; resolve `image` per row's `PictureRequest`; placeholder colour `Color::from_rgb_u8` or `Palette::get(&window).get_velvet()`; update `TitlesBridge.films`/`.shows`; `move_focus_to` via `shell.renamed` when `Moved`; never call the pictures service (resolver closure only).
  - `apply_pictures`: for each model row with a matching request, update only that row's `source` in the `VecModel` (preserve other fields); ignore unknown/duplicate requests; rows whose request is absent stay unchanged; tests count row updates (no full model rebuild).
  - `clear_titles`: empty the cells model/state for a kind and drop requests; `clear_pictures`: clear folder model by scope (if present) or titles by kind if `titles` is `Some`.
  - `Bridge` fields: `titles: Titles`; `show_pages` retains/clears folder models only for scopes still in `views()` as now (`bind.rs:470-490`); titles state is cleared by app `PageGone` action, not by `show_pages` (avoid clearing a newly opened same-kind page while an old one fades).
  - `lib.rs`: re-export `titles` from `koma-ui-model`.
- [x] `test-window.slint`: prevent the production `Screen` from rendering `TitlesScreen` over `TestPage`'s fixture grids for `PageKind.films/shows` (e.g. show `Screen` only for the other kinds or add a fixture page kind); export new bridge types; add a `TitlesPage` fixture (or use a dedicated test window page) showing the real `TitlesScreen` with a fake `TitlesState` for layout/focus tests. Existing `shell.rs`/`pointer.rs` fixture tests keep their own grids and node names (`films/N`) unchanged.
- [x] `gallery.slint`/`gallery.rs`: add a `TitlesScreen` demo (grid, list, sort menu dummy/real overlay, loading, empty, no matches) with generated placeholder colours and sample `Image`s and callback logging for `open-sort`/`chosen`/`visible`; keep existing posters shelf and frame-measure scenes working (check `crates/koma-ui/examples/gallery/measure.rs` references before changing `FilmsPage`).
- [x] `bind/tests/titles.rs` headless tests with `Stage` / mock clock:
  - virtualisation: 10,000 ids, grid creates only the span rows (`cells` length = span length, model row count matches, only visible span nodes exist), scrolling down/up changes `visible` callbacks with clamped ranges, columns at 960 and wider window (4 and 7 columns), `state.cells` and `grid.cells` ordering/indices agree, no off-span cards requested.
  - layout: poster art 168 × 252, card control 315, grid pitch 302 + 30 gap, title/line positions; list row height 92, 48 × 72 art, column labels/values; 0 seasons show shows episodes; unknown fields blank.
  - header: titles `FILMS`/`SHOWS`; count text; sort button label/description; grid/list button labels, checked/lit state, node callbacks; tooltips.
  - states: loading note shows `Looking…` only with no list; empty library shows No films yet/Add files button and `chosen("add-files")`; filtered empty shows No matches/body/Clear filters and `chosen("clear-filters")`; note disappears after list accepted and focus moves to `sort`; list empty with a filter vs no filter distinction.
  - sort menu: `open-sort` receives scope/kind/anchor; with a test handler opening `Shell::open_menu` from the task 3 items, ticks move and menu stays open on order choice, submenu icons/ticks, filter choice closes menu; focus stays on chosen order/ticked item.
  - pictures: placeholder colour from wash (or velvet), source empty until `apply_pictures` sets matching row, non-matching row unchanged, `clear_titles`/`clear_pictures` clears source and requests, re-showing keeps row elements where possible; no service call from bind.
  - accessibility: roles/labels/descriptions for card, row, buttons, link; no duplicate progress indicator labels (Bulbs described true); keyboard focus ring geometry for poster art only and whole list row.
  - reduced motion: `set_motion_preference`/`Motion.reduced`: lift and artwork opacity change without animation (assert value only; existing theme tests cover token values).
  - existing tests: update `bind/tests/files.rs` only if `Screen`/fixture changed; `shell.rs`/`shelf.rs`/`pointer.rs` still pass.
- [x] **Verify:** `cargo test -p koma-ui-model`, `cargo test -p koma-ui` (includes headless), `cargo xtask lint-tokens`, `cargo xtask check-docs`; `cargo run -p koma-ui --example gallery` by hand (compare Films/Shows grid, list, sort menu, states at 960 px and wider; reduced motion via Settings mock toggle).
- [x] **Commit:** `feat(ui): bind titles page to its models` (42 chars)
  - bind titles state, cells, pictures and callbacks to Slint
  - test grid and row virtualisation, focus, menus and empty states
  - add the titles demo to the gallery and fixture window
- **Expected mutants:** 14.

### Task 9: Documents and Gate of 8a
**Files:** `crates/koma-ui-model/README.md`, `crates/koma-ui/README.md`, `docs/architecture/overview.md`, `docs/progress.md`, this plan (checkboxes are ticked only as tasks are completed)

- [x] Document in `koma-ui-model/README.md`: `titles` module, `data` types, request protocol, `CARD_CACHE`, D1–D8/D11–D12 rules in brief; in `koma-ui/README.md`: new components, `TitlesScreen`/`TitlesBridge`, bind methods, icons and tokens; `docs/architecture/overview.md` if it lists the interface modules/components (add `titles`).
- [x] `docs/progress.md`: record 8a in flight/done; note that Films/Shows tabs are not wired until 8b (so the app shows the bridge's empty state), and record the deferred activation finding (D2) and the thousands-separator decision deferred again (pull request 8 does not add it).
- [x] Check `cargo mutants --list --in-diff` against the estimate; if 8a is over 200 or the Windows shard risks 900 s, split at the model/UI boundary (Tasks 1–4 vs 5–9) and record it in the plan update.
- [x] **Verify:** `cargo fmt --check`; `cargo clippy --workspace --all-targets --all-features`; `cargo test -p koma-ui-model`; `cargo test -p koma-ui`; `cargo xtask lint-tokens`; `cargo xtask check-docs`; `cargo xtask ci --base origin/main`; `cargo xtask windows --base origin/main` (after `cargo xtask cross-setup` as needed); `cargo xtask macos`; `cargo mutants --list --in-diff`. Report actual outputs.
- [x] **Commit:** `docs(ui): document titles view-model and gate` (45 chars)
  - document titles view-model, screen, bridge and tokens
  - record unwired tabs and deferred activation finding in progress
- **Expected mutants:** 2 (documentation, test and string-parity edits; the table reserves 4 as slack).

## Changed while building (8a)
- `count_label` takes no order parameter: `(kind, count, show, genre, strings)`, since the count line shows only filters.
- `TitlesPage` exposes `visit_number() -> u64` as the getter and `visit(&mut self, visit)` as the setter (the earlier `visit() -> u64` name was stale).
- Task 7: `TitleListState` is a component-local enum in `title-row.slint` (mapped from `TitleStateUi` in `titles.slint`), not exported from `bridge.slint`; `TitlesGrid` and `TitlesRows` subclass `Grid` and `Rows` and defer the first span report with a 0 ms `Timer`; `TitlesScreen` has an explicit `empty-cell` fallback (loading state, velvet placeholder) for out-of-range cell indices.
- Task 8: `TitleKind` is re-exported from `koma-ui-model::titles` (and `koma-ui::titles`); `Bridge` stores `RefCell<Titles>`; `show_titles` is a public generic wrapper delegating to the private dyn helper `show_titles_in`; `clear_pictures(scope, Some(kind))` calls `clear_titles(kind)` (resetting the tab to the default "Looking…" state) while `None` drops the folder model by scope; `apply_pictures` matches rows by shared `(key, size)` so titles sharing a poster key all receive the picture; the test window has a `titles-screen` fixture property and `TitlesFallbackProbe`; the gallery demo lives in `examples/gallery/titles.rs` with `titles-grid`, `titles-list`, `titles-loading`, `titles-empty` and `titles-no-matches`.
- Focus (from the 8a review): `TitlesPage::show` moves the focus of a `titles/N` node with its title when the list changes (else the next title still there, else the one before, else the sort button), from the ids it showed last. The gallery demo follows the pseudo-locale switch.
- Tests and mutants: `cargo test -p koma-ui-model` 385 passed; `cargo test -p koma-ui` 284 lib + 4 `sheets` + 20 `theme` passed; coverage 100 %. `cargo mutants --list --in-diff` lists 219 mutants (207 in `koma-ui-model`: 202 `titles.rs` and 5 `data.rs`; 12 in `koma-ui` bind). That is 19 over 8a's 200 target, accepted because it is under the 250 split rule of [Mutant Estimate](#mutant-estimate). What that leaves for 8b is settled in [Split of 8b](#split-of-8b).

---

# Pull Request 8b: Wiring, Folder Posters, Pictures and Visible Jobs

Branch `feat/titles-wiring-step11` from `main` after 8a merges. Every task keeps the workspace compiling; callers outside a task's files are adapted minimally and finished in the named later task (stated explicitly).

### Task 10: Raise Enrich Jobs for Visible Titles (`koma-db`)
**Files:** `crates/koma-db/src/jobs.rs`, `crates/koma-db/src/jobs/tests.rs`, `crates/koma-db/README.md`

Write tests first:
- [x] Add `impl Databases { pub fn raise_enrich(&self, items: &[ItemId]) -> Result<usize, DbError> }` in `jobs.rs` near `enqueue_job` (`jobs.rs:508-514`):
```sql
UPDATE jobs SET priority = max(priority, ?1)
WHERE kind = 'enrich' AND target IN (SELECT value FROM json_each(?2))
```
  with priority `job_priority::VISIBLE` and JSON array of ids (same `format!("{ids:?}")` + `json_each` pattern as `queries.rs:615-616`; check `rusqlite` JSON feature already used in jobs/queries tests). Empty `items` returns `Ok(0)` without a statement. No new job rows. `Debug`/errors carry no ids in messages.
- [x] Tests: rows with `Enrich` at `-10`/`0` raised to `100`; a row at `200` stays 200; `Match`/`Probe` rows untouched; items without a job remain without a job (row count unchanged); mixed known/unknown items; empty slice; `attempts`/`not_before` untouched; return count matches rows updated. Also check no SQL error with many ids.
- [x] README: document `raise_enrich` ("raises only existing enrich jobs to VISIBLE; never queues").
- [x] **Verify:** `cargo test -p koma-db raise_enrich` and `cargo test -p koma-db jobs`
- [x] **Commit:** `feat(db): raise visible enrichment jobs` (39 chars)
  - add Databases::raise_enrich for queued enrich jobs only
  - test priority capping, other job kinds and unknown items
- **Expected mutants:** 6.

### Task 11: Folder Title Poster Grid and Data
**Files:** `crates/koma-ui-model/src/data.rs` (`FolderData.titles: Vec<TitleData>`, remove `TitleRow`), `crates/koma-ui-model/src/files.rs` (`FolderView`/`FolderPage`, remove `TitleEntry` or turn it into shared cell view), `crates/koma-ui-model/src/files/tests.rs`; `crates/koma-ui/ui/pages/bridge.slint` (`FolderState.title-cells`, `titles-count`, `FilesBridge.titles-visible`, remove old `TitleCell`), `crates/koma-ui/ui/pages/folder.slint` (poster grid), `crates/koma-ui/src/bind/files.rs`, `bind/tests/files.rs`; `crates/koma-app/src/store_thread.rs` (`Store::folder` builds `TitleData` with placeholder), `store_thread/tests.rs`; minimal `crates/koma-app/src/window.rs` call adaptation if the `show_folder` signature changes

Write tests first.
- [x] `data.rs`: `FolderData.titles: Vec<TitleData>`; redacted Debug as Task 2. `store_thread::folder` wraps each `Card` from `databases.cards(&ids)` in `TitleData { placeholder: card.wash.map(koma_artwork::mix_room_rgb), card }` — use the public `mix_room_rgb` (`crates/koma-artwork/src/colour.rs:43`, re-exported `koma-artwork/src/lib.rs:16`); other videos unchanged. Tests: placeholder from wash/none, title debug redaction, titles keep folder path order.
- [x] `files.rs`: `FolderPage` computes title cells for the visible span using the shared `titles` helpers (title/line/year/genres, placeholder, `PictureRequest { key: poster, item, size: Grid }`, description, state/bulbs via D4/D5). It keeps the full `Vec<TitleData>` internally (ordering as returned by the store, path order; no new sort) and exposes in `FolderView` `titles_count: usize` and `title_cells: Rc<Vec<TitleCell>>` (reusing Task 4's `TitleCell`, one row per index in the current visible span); `FolderPage::titles_visible(first, end)` sets the span and reports missing cards/visible ids (cards are already read with the folder), and `titles_wanted() -> Vec<PictureRequest>` returns requests for the visible span. With no titles there is no grid. Old `FolderView.titles` full list is replaced.
- [x] `pages/bridge.slint`: `FolderState` gets `titles-count: int`, `title-cells: [TitleCardCell]`; `FilesBridge` gets `callback titles-visible(scope: int, first: int, end: int);`; old `TitleCell` removed; `app.slint` export updated (`TitleCell` removed, `TitleCardCell` exported from 8a).
- [x] `folder.slint`: replace the `Rows` + `ListRow` "Films and shows" block (`folder.slint:222-251`) with `Grid` using `Size.poster-grid-*`, node `"titles"`, `count: root.folder.titles-count`, `viewport`, wrapper padding top `Space.section-top`/`list-head-gap` per mock-up, same `PosterCard` layout as `TitlesScreen` (cell height 302, card height 315, bulbs in grid gap), `for index[i] in grid.cells: PosterCard { card: root.folder.title-cells[i]; node: grid.id(index); clicked => FilesBridge.chosen(...) }`, local `property <Span> titles-span: titles.span; changed titles-span => FilesBridge.titles-visible(root.scope, ...)`. Focus list node stays `"titles"`; heading `Strings.folder-titles` unchanged.
- [x] `bind/files.rs`: the `Folder` model holds `title_cells` and their picture requests; `show_folder` takes an image resolver `image: impl Fn(&PictureRequest) -> Option<slint::Image>` and updates rows with `keep`; `apply_pictures` also updates folder title cells by request; `clear_pictures(scope, None)` clears folder model images; tests cover the folder poster grid. The `window.rs` call passes a resolver (real lookup wired in Task 15).
- [x] `bind/tests/files.rs`: update folder expectations from rows to poster cards (accessible labels/descriptions, node `titles/0`, grid columns, focus/Tab through grid, no `ListRow` for titles; "Other videos" rows still `ListRow`), `lit` titles etc.
- [x] **Verify:** `cargo test -p koma-ui-model`; `cargo test -p koma-ui`; `cargo test -p koma-app store_thread`; `cargo xtask lint-tokens`.
- [x] **Commit:** `feat(ui): show folder titles as poster cards` (45 chars)
  - replace folder title rows with a virtualised poster grid
  - carry TitleData and placeholder from the folder card read
  - update folder headless tests for cards and grid focus
- **Expected mutants:** 10.

### Changed while building (8b-1)

- `raise_enrich` returns `Result<(), DbError>`, not a count, has no early return for an empty slice, and raises only jobs below `VISIBLE` (`priority < ?1`), so that a call with nothing to raise writes nothing.
- A new `ui/pages/poster-grid.slint` (`PosterGrid`, `EmptyTitle`) serves the folder page and the Films and Shows screen. It says its first span a turn after it is made, without a scroll.
- `FolderPage` has `titles_visible`, `visible_titles` and `wanted_titles`. The span starts again at nothing when the page shows no grid.
- `AppState::on_folder_titles_visible` and `FilesBridge.titles-visible` are wired here, not in Task 13 and Task 15: without them the cards would stay empty. `Want` and `RaiseVisible` follow in 8b-2.
- A folder answer is moved to the one page with its visit instead of being cloned for every folder page.
- A title with a line break is put on one line on every card, not only on folder pages.

### Task 12: Store and Outbox Reads for Titles (`koma-app`)
**Files:** `crates/koma-app/src/outbox.rs`, `outbox/tests.rs`; `crates/koma-app/src/store_thread.rs`, `store_thread/tests.rs`

Write tests first.
- [x] `View` (`store_thread.rs:73-87`) gains:
```rust
TitlesList { kind: TitleKind, query: TitleQuery, request: u64 },
TitlesGenres { kind: TitleKind, request: u64 },
TitlesCards { kind: TitleKind, request: u64, ids: Vec<ItemId> },
```
  `Updates` (`outbox.rs:97-123`) gains `titles_list: Option<TitlesListData>`, `titles_genres: Option<TitlesGenresData>`, `titles_cards: Option<TitlesCardsData>`; `Debug`/`PartialEq`/`Eq` still hold (redacted data types). `StoreInbox::same_kind`/`replace_or_push` behaviour unchanged (one waiting request per variant; Films and Shows list requests share the variant so the latest active page wins; tests).
- [x] `Store::view` (`store_thread.rs:501-529`) arms:
  - `TitlesList`: `databases.titles(&query)` → `TitlesListData { visit, request, kind, ids }` put into `updates.titles_list`.
  - `TitlesGenres`: `databases.genres(kind)` → names only → `TitlesGenresData`.
  - `TitlesCards`: if `ids.is_empty()` skip DB and return empty data (or put empty cards); else `databases.cards(&ids)` → `TitleData` with placeholder `mix_room_rgb` → `TitlesCardsData`.
  - Errors log through `self.log(&error)` (redacted), set `read_again` as other views; configured `read_again` retries all reads after rest.
  - Empty `TitlesList` is `ids: []`, not an absent slot; tests distinguish `None` from empty.
- [x] Outbox tests: each new slot is latest-wins (two puts, second replaces first), independent slots coexist, `take` clears them, Debug has no title/genre/key, `put` wakes once when a new slot appears.
- [x] Store tests (real temp DBs, existing style): `titles` returns ids in the requested order/filter (use a library with multiple films/shows, ratings, lengths, genres, progress, favourites ignored); empty result; `genres` names sorted and excludes genres of hidden/left-out titles; `cards` returns requested order, omits a removed id, placeholder `mix_room_rgb(wash)` or none; Debug redaction; a damaged DB takes the damage path and sets `read_again` (as existing tests do).
- [x] **Verify:** `cargo test -p koma-app outbox`; `cargo test -p koma-app store_thread`; `cargo test -p koma-app --lib`.
- [x] **Commit:** `feat(app): read title lists and cards` (38 chars)
  - add title list, genre and card views to the store thread
  - add matching outbox slots and redacted tests
- **Expected mutants:** 8.

### Task 13: Actions Coordinator for Titles, Menus, Wants and Cleanup (`koma-app`)
**Files:** `crates/koma-app/src/actions.rs`, `actions/tests.rs`; `crates/koma-ui-model` small additions only if missing from Task 4 (avoid unless required); update `window.rs` call sites for changed signatures (compiles; full wiring Task 15)

Write tests first. This is the largest coordination task; keep functions small and pure where possible.
- [x] `Action` (`actions.rs:96-155`) gains (names indicative, keep Debug redacted):
```rust
RenderTitles { scope: Scope, kind: TitleKind },
Want { page: u64, requests: Vec<PictureRequest> },
RaiseVisible(Vec<ItemId>),
ForgetPictures { scope: Scope, clear_titles: Option<TitleKind> },
```
  where `page` for `Want` is `scope.0 as u64` and `ForgetPictures.clear_titles` is `Some(kind)` only if no page view of that kind remains in `shell.pages().views()` (so a new same-kind page is never cleared by an old one leaving).
- [x] `AppState` fields: `films: TitlesPage`, `shows: TitlesPage`, `titles_scope: Option<(Scope, TitleKind)>`, `sort_menu: Option<(Scope, TitleKind)>`, `picture_pages: BTreeMap<u64, Option<TitleKind>>` (tracked picture pages for cleanup; `Some(kind)` for a Titles page, `None` for a folder page), `last_raised: Option<(TitleKind, Vec<ItemId>)>`, `last_raised_folder: BTreeMap<Scope, Vec<ItemId>>`, `cleanup_at: Option<Duration>`.
  `AppState::new` initialises both pages with visit 0; helpers `titles(kind) -> &TitlesPage`, `titles_mut(kind)`, `titles_page_mut(&mut self, kind: TitleKind) -> &mut TitlesPage` (for window `RenderTitles`).
- [x] `on_event(event, shell, now, strings)`: signature gains `strings: &Strings` (D15); update window.rs caller (Task 15 can pass `&ui.strings`? `create_bridge` event closure uses `run_step`, which provides strings) and existing tests. Event paths:
  - `Event::AddFiles` existing.
  - `Event::Chosen { menu, token }`: if `sort_menu` is `Some((scope, kind))` and `scope == menu`: `let choice = titles(kind).menu_choice(token)`; on `Order`/`Show`/`Genre`: `page.apply(choice)`; for an Order, `shell.refresh_menu(menu, page.menu_items(strings))` (keep open, tick moved, focus stays via shell); for a filter, the menu closes, the list need is bumped (`page.needs_list()` → `Action::Show(View::TitlesList { kind, query, request }, visit)`), and `Action::RenderTitles { scope, kind }` keeps the old grid until the data arrives. If `shell.overlays().current_menu()` no longer names `scope`, clear `sort_menu`. Unknown tokens/menus are ignored; `Event::ItemMenu` stays ignored.
  - `Event::PageChanged`: existing; also schedule cleanup (`cleanup_at = Some(now + PAGE_CLEANUP)`; `PAGE_CLEANUP = 300 ms`, after 240 ms nav/tab + margin, reduced motion still waits at most that unless tests advance); maybe use constant from `Motion`? Fixed `Duration::from_millis(300)` documented; `next_wake` includes it.
- [x] `sync_active_page` (`630-697`): handle `Route::Tab(Tab::Films|Shows)`:
  - `let kind = ...; self.titles_scope = Some((current, kind)); let visit = self.take_visit(); let page = titles_mut(kind); page.visit(visit);`
  - push `Show(View::TitlesList { kind, query, request, visit }, visit)` from `page.needs_list()`, `Show(View::TitlesGenres { kind, request }, visit)` from `page.needs_genres()`, and `Action::RenderTitles { scope: current, kind }`. No `Want` is sent yet: the page has a new scope with no pictures, and the old scope is cleaned up when it is gone.
  - For folder/library/files existing; set `titles_scope = None` when current is not a Titles tab (so stale callbacks ignored); update `active_page` logic (current code returns early if `active_page == Some(current)`). When `library_changed` `re_show_active` called while already on page, handle separately.
- [x] `re_show_active(&mut self, shell, out)` (change `&self`→`&mut self`; update calls in `on_updates:368`, `on_tick:585` and tests): for `Route::Tab(Films|Shows)`: `page.refresh()`, push `Show(TitlesList…)`, `Show(TitlesGenres…)`, `RenderTitles`, `Want(page.wanted())`; if sort menu open for this page, `shell.refresh_menu(menu, page.menu_items(strings))` requires strings: `re_show_active` may need `strings: &Strings` param (update `on_updates`/`on_tick`/`refresh` callers/tests) or skip menu refresh on library change until next open; simpler pass strings when available (`on_updates` has strings; `on_tick` has strings). Update signatures and tests. For folder/library/files unchanged.
- [x] `on_updates` (`275-378`): before library_changed, accept `updates.titles_list`, `updates.titles_genres`, `updates.titles_cards`:
  - Determine the active kind/scope from `shell.pages()`/`self.titles_scope`; for each accepted page data (`page.list(data)`/`genres(data)`/`cards(data)`), if accepted and active for that kind: if `page.needs_cards()` returns a request, push `Show(View::TitlesCards { kind, request, ids }, page.visit_number())`; push `RenderTitles`; push `Want { page: scope.0 as u64, requests: page.wanted() }`; push `RaiseVisible` with the visible ids when they differ from `last_raised`; update `picture_pages` for the active page scope.
  - `library_changed` (existing `refresh.mark(now)`): if throttled, `on_tick` calls re_show when due; when `re_show_active` runs on a titles page refresh as above; tests for throttle with titles.
  - Folder `updates.folder` etc unchanged except `FolderData.titles` type.
- [x] `on_titles_visible(scope, kind, first, end, shell, now)` (public for window): ignore unless `titles_scope == Some((scope,kind))`; `let change = page.visible(first,end)`; push `Show(TitlesCards…)` if `change.cards` Some; push `RenderTitles`; push `Want { page: scope.0 as u64, requests: page.wanted() }`; if `change.items` differs from last raised for kind, push `RaiseVisible(change.items.clone())`.
- [x] `on_folder_titles_visible(scope, first, end, shell, now)`: find folder slot, call `page.titles_visible(first,end)`; push `RenderFolder(scope)`; `Want { page: scope.0 as u64, requests: page.titles_wanted() }`; update `last_raised_folder`/push `RaiseVisible` if visible ids changed (map per scope; remove on page gone).
- [x] `on_titles_chosen(scope, kind, node, shell, now)`:
  - ignore unless active scope/kind; `let intent = titles(kind).chosen(node)`; `SetView`: `page.set_view(mode)`, push `RenderTitles`, `Want(page.wanted())` (row size changes Grid ↔ Row; models drop old images before want); `ClearFilters`: `page.clear_filters()`, push `Show(TitlesList…)` from `page.needs_list()`, `RenderTitles` (keep old note/grid until accepted); `AddFiles`: call `open_add_files(shell, now, out)`; `Activate(_)`: nothing (D2).
- [x] `on_titles_open_sort(scope, kind, anchor: Rect, shell, now, strings)`: ignore unless active; `let menu = shell.open_menu(titles(kind).menu_items(strings), Anchor { rect: anchor, at_right: false }, now); self.sort_menu = Some((menu, kind));` (no action).
- [x] `on_scale_changed(shell, now) -> Vec<Action>`: re-render active picture pages and re-send wants at the current window scale: Titles → `RenderTitles` + `Want(page.wanted())`; Folder → `RenderFolder` + `Want(page.titles_wanted())`; ignores if no active picture page.
- [x] `on_tick`: existing refresh due + folder timeouts; add cleanup: when `cleanup_at` due, compare tracked picture pages (Titles scope + folder scopes) with `shell.pages().views()`; for gone pages push `ForgetPictures { scope, clear_titles: Some(kind) if no remaining view of that tab kind and titles_scope is not that kind else None }`; remove tracked entries; reset `cleanup_at` to the next needed time or none. `next_wake` includes the cleanup time; `on_event(PageChanged)` schedules cleanup when any picture page was visible.
- [x] Tests (`actions/tests.rs`, update existing call sites for signatures): entering Films/Shows asks list+genres, renders, updates titles_scope and visit; visible range requests missing cards + render + want order; sort menu open stores scope, chosen order keeps menu open with new ticks and keeps query, chosen filter closes/changes query/requests list; stale menu token ignored; `library_changed` refresh with throttle (same visit, new request serial), old grid kept; page leave cleanup after 300 ms and not before; rapid tab switch leaves new title page untouched; folder titles visible/wants; scale change emits Render+Want; Event::ItemMenu ignored; `Action` Debug no title/key; add-files/clear-filters intents; focus moves not needed here (view-model tests).
- [x] **Verify:** `cargo test -p koma-app actions`; `cargo test -p koma-app --lib`.
- [x] **Commit:** `feat(app): coordinate titles pages and menus` (45 chars)
  - route Films, Shows and folder title requests through AppState
  - handle sort menu choices, refresh, cleanup and scale changes
  - emit render, want and visible job actions in a fixed order
- **Expected mutants:** 14.

### Task 14: Pictures Wire and Visible Job Wish (`koma-app`)
**Files:** new `crates/koma-app/src/pictures.rs` (with `#[cfg(test)] mod tests` or `pictures/tests.rs`), `crates/koma-app/src/lib.rs`; `crates/koma-app/src/workers.rs`, `workers/tests.rs`; `crates/koma-app/src/job_thread.rs`, `job_thread/tests.rs`

Write tests first.
- [x] `pictures.rs`:
```rust
pub struct Wants { /* per page: requests + Vec<Wanted>; by_id: HashMap<PictureId, PictureRequest>; */ }
impl Wants {
    pub fn new(scale: f32) -> Self;
    pub fn set(&mut self, page: u64, requests: &[PictureRequest], scale: f32) -> Vec<Wanted>;
    pub fn remove(&mut self, page: u64);
    pub fn requests_for(&self, arrived: &[PictureId]) -> Vec<(PictureId, PictureRequest)>;
    pub fn page_count(&self) -> usize;
    pub fn scale(&self) -> f32;
}
pub fn size_bucket(size: PictureSize) -> SizeBucket; // Grid -> SizeBucket::Grid, Row -> SizeBucket::Row
```
  `set`: map each request to `Wanted { id: PictureId::new(request.key.clone().into(), size_bucket(request.size), scale), item: request.item }`, preserve request order exactly, update reverse map only for ids used by any page (remove old ids no page uses; shared ids across pages stay until all pages drop them); return the `Wanted` list for `Artwork::want(page, …)`. `remove`: drop page and reverse entries no other page uses (caller still calls `Artwork::want(page, Vec::new())`). `requests_for`: return only arrived ids currently mapped, in arrived order (dedupe if same id arrives once); unknown ignored. Debug omits keys. Tests: mapping Grid/Row and scales 1/1.33/2 (168/252, 48/72 sizes via PictureId::size), order preserved, two pages sharing an id, removing one page keeps reverse mapping, removing last removes it, re-set replaces old page ids, `requests_for` order/filter/unknown, empty page, Debug redaction.
- [x] `Workers::visible(&self, items: &[ItemId])` (`workers.rs` near `picture_missing:404`): forwards to `self.jobs.visible(items)`; no DB.
- [x] `JobInbox` (`job_thread.rs:79-200`): `Slots.visible: BTreeSet<ItemId>`; `Asked.visible`; `JobInbox::visible(items: &[ItemId])` inserts and wakes unless `stopped`; `take()` drains; `Jobs` gets `visible: BTreeSet<ItemId>` (like `missing`); `Jobs::work` at the top (before missing handling, `job_thread.rs:253-262`): if `!self.visible.is_empty()`, `self.databases.raise_enrich(&self.visible)?`, clear set; on `StoreError` propagate through existing `work` → `store_failed` path; still no new job rows. Tests in `job_thread/tests.rs`: visible wish raises an existing `Enrich` job to `VISIBLE` before a pick; does not create a job for an item with none; empty/stopped ignored; a visible wish after stop does nothing; existing `missing` behaviour unchanged.
- [x] **Verify:** `cargo test -p koma-app pictures`; `cargo test -p koma-app workers`; `cargo test -p koma-app job_thread`.
- [x] **Commit:** `feat(app): map wants and raise visible jobs` (44 chars)
  - add Wants mapping between PictureRequest and artwork ids
  - add the visible wish to the job inbox and raise enrich jobs
- **Expected mutants:** 10.

### Task 15: Window Wiring, Rendering Notifier and Validation Run (`koma-app`)
**Files:** `crates/koma-app/src/window.rs` (coverage-excluded), `docs/testing/coverage-exclusions.md` (update the `window.rs` reason), `crates/koma-app/src/actions.rs` tiny call-site adapters if Task 13 left any; record the validation outcome in `docs/verify-register.md` in Task 16

No new logic in `window.rs`; everything it calls is tested in `pictures.rs`, `actions.rs`, `bind/titles.rs`, `bind/files.rs`.
- [x] `Env`/UI state gains `wants: Rc<RefCell<Wants>>` and a `last_scale: Cell<f32>` (tiny comparison state in `window.rs`; `Wants` stays the tested state). `Wants::new(window.scale_factor())`.
- [x] `execute_actions` (`window.rs:119-181`):
  - `RenderTitles { scope, kind }`: with the window, borrow the UI state, get `page = ui.app.titles_page_mut(kind)`, and call `ui.bridge.show_titles(scope, kind, page, &ui.strings, |request| resolve_picture(&env.pictures, scale, request))`. `resolve_picture` borrows `pictures` only for the lookup and returns `Option<slint::Image>` (a clone of `Artwork::picture(id)`); the id is `PictureId::new(request.key.clone().into(), size_bucket(request.size), scale)`. No borrow is held across a model change: the closure is called per row while `show_titles` builds cells, and no Slint callback runs during that loop; the short per-call borrow keeps it safe if one does.
  - `Want { page, requests }`: `let scale = window.scale_factor(); let wanted = env.wants.borrow_mut().set(page, &requests, scale); if let Some(p) = env.pictures.borrow_mut().as_mut() { p.want(page, wanted); }`; drop borrows before returning. Must run after `RenderTitles`/`RenderFolder` in the action list.
  - `RaiseVisible(items)`: `env.workers.visible(&items)`.
  - `ForgetPictures { scope, clear_titles }`: `env.wants.borrow_mut().remove(scope.0 as u64)`; if a service exists, `p.want(scope.0 as u64, Vec::new())`; then `bridge.clear_pictures(scope, clear_titles)` (folder model by scope, or titles by kind when `clear_titles` is `Some`).
  - Existing arms adapt `RenderFolder` to pass the same resolver; `show_folder` signature from Task 11.
- [x] `wire_pages` (`window.rs:377-454`): add `TitlesBridge` callback wiring:
  - `on_open_sort(scope, kind, place)` → run_step `app.on_titles_open_sort(Scope(scope), kind_from_ui(kind), rect_from_place(place), shell, now, strings)`.
  - `on_chosen(scope, kind, node)` → `app.on_titles_chosen(...)`.
  - `on_visible(scope, kind, first, end)` → `app.on_titles_visible(...)`.
  - `FilesBridge.on_titles_visible(scope, first, end)` → `app.on_folder_titles_visible(Scope(scope), first, end, shell, now)`.
  - `create_bridge`'s events closure (`window.rs:334-357`) passes `strings` into `app.on_event(event, shell, now, strings)` (via `run_step` closure parameter).
  - `kind_from_ui`: `TitleKindUi::Films => TitleKind::Film`, etc.; `whole` conversions as bind does; anchor `Place {x,y,width,height}` → `Rect`.
- [x] `upload_pictures` (`window.rs:641-689`) / `install_notifier`:
  - Call `pictures.on_phase(...)` in a scope; capture `arrived: Vec<PictureId>`; drop the mutable borrow.
  - If `arrived` non-empty: under a short immutable borrow of `pictures` and `wants`, for each `(id, request) = wants.borrow().requests_for(&arrived)` clone the image from `pictures.picture(&id)` → owned `Vec<(PictureRequest, slint::Image)>`; drop both borrows; then `with_ui(|ui| ui.bridge.apply_pictures(&pairs))` (no service borrow held; callbacks cannot re-enter service). If the window/UI_STATE is gone, drop pairs.
  - On `RenderingSetup`/`BeforeRendering`, compare `window.scale_factor()` to `last_scale`; if changed (and finite > 0), update and schedule a UI step (`weak.upgrade_in_event_loop` or `run_step` after dropping borrows) that calls `app.on_scale_changed(shell, now)` → actions re-render active picture pages (which clears old-size images with resolver returning None for new PictureIds) and `Want` at new scale; tests for `pictures`/actions; manual V-139. Avoid calling during `RenderingSetup` before UI_STATE exists; guard.
  - Shutdown `clear`/teardown unchanged; `ForgetPictures`/model clear on shutdown handled by window dropping models; no extra.
- [x] `docs/testing/coverage-exclusions.md`: update `window.rs` reason to mention titles bridge callbacks, picture want/arrive/scale hooks and folder title visibility.
- [x] Manual checks (record commands/results in Task 16 docs):
  - Build with `eval "$(cargo xtask ffmpeg env)"` and run `cargo run -p koma-app -- --safe-mode` (or normal) under a temporary data dir with a few sample videos/pictures from the test fixtures; scroll Films/Shows grid/list, sort/filter, switch tabs, open a folder page, watch placeholder→picture fade, switch grid/list, move window/resize; no full-screen GPU run on the owner's desktop without asking (AGENTS §7).
  - **V-124:** run the same scrolling/page-change/tab-switch scenario with Vulkan validation layer enabled (e.g. `VK_INSTANCE_LAYERS=VK_LAYER_KHRONOS_validation` on Linux; `VK_LOADER_LAYERS_ENABLE` if required) and check the log has no validation errors from dropped/reused textures, including pictures evicted after scroll and after switching pages/views. If clean, note to close V-124 in Task 16; if issues, leave open with the finding.
  - Verify no title/genre/key appears in the log (`ADR-0028`).
- [x] **Verify:** `cargo check -p koma-app`; `cargo test -p koma-app`; `cargo xtask lint-tokens`; `cargo xtask check-docs`; manual runs above.
- [x] **Commit:** `feat(app): wire titles pages and pictures` (41 chars)
  - wire titles callbacks, picture wants, arrivals and page cleanup
  - detect scale changes and update the coverage exclusion reason
  - record manual and validation-layer results for V-124
- **Expected mutants:** 0 (`window.rs` excluded; any `pictures.rs`/`actions.rs` changes from Task 13/14 already counted; if a small tested helper is added here, count it in Task 14).

### Task 16: Integration Test, Documents and Gate of 8b
**Files:** `crates/koma-app/tests/library.rs` (extend harness with a titles-and-pictures step; or add `tests/titles.rs` sharing helpers); `docs/superpowers/specs/2026-12-28-step11-app-integration-design.md` (dated note for PR 8), `docs/progress.md`, `docs/roadmap.md`, `docs/architecture/overview.md`, `docs/i18n.md`, `docs/verify-register.md`, `crates/koma-app/README.md`, `crates/koma-db/README.md`, `crates/koma-ui/README.md`, `crates/koma-ui-model/README.md`

- [x] Extend `crates/koma-app/tests/library.rs` (real temp dirs, SQLite, `koma-store`, `Workers`, `Artwork<DecodedImage, DecodedImage>`, `DiskCache`) with `titles_list_cards_and_pictures`:
  - The existing harness creates a source with sample films/shows and a fake provider with PNG posters; after enrichment (or direct fixture setup) call `Workers.store().show(View::TitlesList { kind: Film, query: TitleQuery { order: TitleOrder::Title, ..Default::default() }, request: 1 }, visit)` and take `Updates.titles_list`; assert ids in title order and all films; call `View::TitlesGenres` and assert genre names; build `TitlesPage::new(Film, visit)`, feed list/genres, `visible(0, 4)`, request cards, call `View::TitlesCards` and take `updates.titles_cards`; assert `TitleData.card` content and `placeholder == card.wash.map(mix_room_rgb)`; request pictures via `pictures::Wants::new(1.0).set(page, &page.wanted(), 1.0)` and `Artwork::want`, pump `before_frame` until arrived ids include a poster `PictureId` and `picture(&id)` exists; assert `requests_for` maps it back to the `PictureRequest`; feed a second page/filter and a stale request serial to confirm dropped answers. Also call `Workers::visible(&[item])` with a queued Enrich job and assert its priority becomes `job_priority::VISIBLE` (read through the job store helper the existing `job_thread` tests use).
  - Keep the test bounded (`wait_until` with 20 s limit like `library.rs:206-215`), no sleeps for ordering.
- [x] Documents:
  - Step 11 design dated note (2026-12-31): PR 8 split into 8a/8b; `raise_enrich`; placeholder from wash/BlurHash not decoded; card activation waits PR 13; pull request 9 follows; scale change handled with V-139.
  - `docs/progress.md`: move 8a/8b out of "In flight" after merge; add deferred findings: (a) activating cards/rows does nothing until detail pages (PR 13), `Event::ItemMenu` ignored; (b) thousands separator not added in PR 8; (c) grid uniform pitch (D6) differs from mock-up for rows without progress after a progress row; (d) 50k-film `genres()` over budget still (already listed, repeat if needed); (e) V-139 open if not verified; (f) `TitlesBridge` fixed films/shows transient on rapid tab switch; (g) list separator `", "` literal as documented; plus actual 8a/8b coverage/mutant numbers from CI.
  - `docs/roadmap.md` step 11 status; `docs/architecture/overview.md` (titles view-model, `TitlesBridge`, `pictures`, `raise_enrich`); `docs/i18n.md` note on list separator/lowercase count; crate READMEs (`koma-app` new actions/store views/pictures/job wish; `koma-db` raise_enrich; `koma-ui`/`koma-ui-model` any remaining docs).
  - `docs/verify-register.md`: close V-124 only if Task 15 validation was clean (move to Closed with outcome/date; otherwise update row with finding and keep open); add **V-139** open if multi-monitor scale not checked on real hardware (assumption: moving window across scale factors re-renders and resends wants at the new physical size; where `pictures.rs`/`window.rs`; resolved by a real multi-monitor check on Linux/Windows; Owner Claude; Open); leave V-135 open (V-46 is already closed, run 52988220822); update "Last reviewed" date 2026-12-31.
- [x] Gates:
  - `cargo fmt --check`; `cargo clippy --workspace --all-targets --all-features`; `cargo test -p koma-db`; `cargo test -p koma-ui-model`; `cargo test -p koma-ui`; `cargo test -p koma-app`; `cargo xtask lint-tokens`; `cargo xtask check-docs`; `cargo xtask check-exclusions`; `cargo xtask ci --base origin/main`; `cargo xtask windows --base origin/main`; `cargo xtask macos`; `cargo mutants --list --in-diff`; report actual outputs in the PR.
- [x] **Commit:** `docs(app): document titles wiring and gate` (43 chars)
  - add the titles integration test through store and artwork
  - update progress, roadmap, design note and verify rows
- **Expected mutants:** 3 (test-only plus any tiny adapter; actual count from `cargo mutants`).

---

## Changed while building (8b-2)

A check of Tasks 10 to 16 against the code before building, and the reviews of each task, replaced the task text above in these points. The code and the crate READMEs are the reference.

- **Views (Task 12):** `View::TitlesList`, `TitlesGenres` and `TitlesCards` carry the page model's own requests (`ListRequest`, `GenresRequest`, `CardsRequest`).
- **Page cleanup (Task 13):** no timer. The shell says `Event::PageGone` when the last animation of a page that left has ended; `AppState` forgets the pages that are not among the views.
- **Pages and spans (Task 13):** a new page, and a switch between grid and list, resets the span before the next render. Callbacks are checked against the page's scope, so a covered page still reports. Only the current page asks the store and raises jobs.
- **Order (D13):** each render comes before the pictures it wants; a page that goes lets go of its models before nothing wants its pictures.
- **Sort menu (D15):** it is anchored at the right of its button, and a new list of genres refreshes an open menu, as a genre's token is its place in the list.
- **Pictures (Task 14):** `Wants` keeps the requests of each page and one scale (`rescale`, `id`, `set`, `arrived`), without a reverse map.
- **Visible job wish (D14):** the newest wish replaces the one before, it does not add to it; an empty one withdraws a wish that was not saved. While `koma-jobs` is idle each wish is saved at once.
- **Integration test (Task 16):** it is `crates/koma-app/tests/titles.rs`, drives the page with its own requests and does not check the priority of a queued job.
- **V-124:** not closed; pull request 9 finishes it on the real GPU. V-139 and V-140 are new rows of the [verify register](../../verify-register.md).

---

## Behaviour in Special Cases

| Case | What happens |
|---|---|
| First visit to Films/Shows | Page asks list + genres (once each); note shows `Looking…`; no cards or pictures requested until ids and span exist. |
| First answer is empty, no filters | `No films yet` / `No shows yet`, `files-empty` body, primary `Add files` (opens existing Add Files sheet); no grid/list; focus follows entries (sort, grid, list, add-files). |
| First answer is empty with a filter | `No matches`, kind-specific body, `Clear filters` LinkButton; clicking it clears `Show`/`Genre` (not `Order`), asks for a new list and keeps the old note until the new answer; when the new list arrives the note is gone and `Moved` sends focus to `sort`. |
| List exists, sort/filter changes | Old grid/list and count stay on screen while the new list request runs; sort button and menu ticks update immediately; when the new list is accepted ids/cards/count/notes update, cards outside the new ids are pruned, missing span cards requested. |
| Genre chosen disappears after a library change | `genres` acceptance removes it, clears `Genre` to any, and marks list due; a new list request with the remaining filters. |
| Span scrolls rapidly | `visible` clamps to ids length; a new span supersedes the in-flight cards request serial and asks only for ids missing from cache in the new span; old cards request answers are dropped by serial; cards cache stays ≤ 512 and never drops span ids. |
| Two tabs switched rapidly | `TitlesBridge.films`/`shows` are fixed state; new page has a new scope and visit; old answers are dropped by visit/serial; `PageGone` clears a leaving page’s wants/images only after 300 ms and `clear_titles` only when no view of that kind remains (a new same-kind page keeps its state). Transient old fading page can show the new page’s state; accepted (D12). |
| Folder page titles | Shows a grid of poster cards; `titles_visible` reports span; cards were already read with the folder; pictures wanted only for visible span; node `"titles"` keeps existing focus list naming; other videos remain rows with `lights: false`. |
| Cards without a picture | Placeholder `room_color` from `wash` or `velvet`; image request made when card is in the span (poster key exists); if `missing` the job thread queues Enrich at VISIBLE; after enrichment `library_changed` refreshes list/cards/genres and `retry` loads the new picture. |
| Picture arrives | `Artwork::on_phase` returns ids before draw; window clones matching requests/images under short borrows, drops borrows, then `Bridge::apply_pictures` updates matching model rows; `Artwork` fades with `Motion.artwork`; non-visible rows have no requests in the model. |
| Scale factor changes | Window detects change, calls `on_scale_changed`; active Titles/Folder pages re-render with the new scale (old `Image`s cleared because new `PictureId` sizes are not in cache) and `Want` resends the lists at the new size; old page wants stay until cleanup. V-139 verifies on real hardware. |
| Library changes while on page | `library_changed` throttled to ≤ 1/s by `RefreshGate`; `re_show_active` calls `TitlesPage::refresh()` (same visit, new serials), rebuilds menu labels/ticks if the sort menu is open; old grid stays until list accepted. |
| Card click/Enter | `TitlesBridge.chosen` → `TitlesIntent::Activate(id)` → `AppState` does nothing (D2); focus stays on the card; hover lift and ring still show. |
| Shift+F10 / Menu key / right-click | `Event::ItemMenu` emitted by shell; `AppState` ignores it; no menu opens in PR 8. |
| Sort menu Esc/outside click | `Shell` closes the menu; no `Event::Chosen`; `AppState`'s `sort_menu` is overwritten on the next open (or cleared when a choice arrives). |
| Sort order chosen while list read in flight | Menu stays open and tick moves; `page.apply` marks list due and `needs_list` supersedes the waiting request; old grid remains until the latest list arrives; ticks use the new order. |
| List row with unknown year/length/rating/genres | Empty strings/columns stay blank; sorts from SQL already put missing last; duration/score not fabricated. |
| Show with 0 seasons | Subtitle `N episodes` (D4); `Progress` and bulbs follow D5; show with no episodes is hidden by `koma-db` (`seen!`). |
| Reduced motion | `Motion.hover`/`artwork`/`menu` are 0; lift and fade are instant; scrolling via focus/row buttons uses instant `ScrollBehavior`; no other animation exists on the page. |
| Minimum window width 960 / long titles/filters | 4 grid columns; header count/sort label elide or stretch without pushing view buttons off screen; pseudo-locale tested in gallery/headless; title/line/card text elide. |
| Damaged DB / read error | `Store::view` logs redacted error, sets `read_again`, retries after rest; UI keeps loading/old content; damage path existing in `Store::log`/`Workers::damaged`. |

## Performance
No new query or schema change. The budgets below are existing and measured; PR 8 only consumes them on `koma-store` and the UI thread.

| What | Budget / measured | How |
|---|---|---|
| Films/Shows grid query p95 | ≤ 10 ms at 10k items, ≤ 30 ms at 50k (`docs/testing/performance.md:20`) | `titles()` with `TitleOrder`/filters; existing measurements: films slowest order/filter 14.0/16.0 ms p95 at 50k, shows 14.7/16.6 (`performance.md:899-900`). |
| Cards for visible span | cards of 60 shows 1.3/1.4 ms p95 (`performance.md:909`) | `Databases::cards` called on `koma-store` with the span ids, not UI thread. |
| Genres for menu | 24.1/26.4 ms p95 at 50k items; 52 ms for 50,000 films (finding `docs/progress.md:238`) | `Databases::genres(kind)` runs on `koma-store` once per visit/refresh; menu opens with cached names. |
| UI-thread work | ≤ 2 ms per frame p99 (`performance.md:14`); real card frame cost and V-125 are measured in pull request 9 | Models only hold the visible span (~≤100 rows) and images; text updates are cheap; no blocking work on UI thread. |
| Artwork frame copies | ≤ 4 MiB and ≤ 16 pictures per frame (`koma-artwork/src/queue.rs:23-28`), 256 MiB texture cache (`cache.rs:40`) | `Artwork` as built in 6a/6b; `want` ordered by visible span (grid left-to-right, top-to-bottom). |
| Memory | RSS ≤ 400 MB browsing 10,000 items; `CARD_CACHE = 512` | Cards cache bounded; Slint models span-only; pictures limited by `PictureCache`. |
| Idle | no redraws without animation/play | No timers on the page except existing shell/animation tokens; picture loading stops when all ready. |
| No measurement added by PR 8 | — | `cargo xtask perf` and real-card frame measurements are pull request 9. |

## Documents to Update
- [UI spec](../../design/ui-spec.md) (§1 note, §2.2 Films and Shows, §5 placeholder/card/artwork, list formats) and [mock-up](../../design/mockup/README.md) (`app.js`, `app.css`, states from D3/D4).
- [theme tokens](../../design/theme-tokens.md) (new Space/Size/Radius/Type/Palette/Elevation tokens and icons, D9).
- [step 11 design](../specs/2026-12-28-step11-app-integration-design.md) dated notes: D1 §4.4 placeholder/BlurHash, split row 8 into 8a/8b, 8b completion note.
- [i18n](../../i18n.md) (comma-space list separator; lowercase count filter words), [progress](../../progress.md) (8a/8b status, deferred findings D2, thousands separator, D6 pitch, 50k film genres, V-139), [roadmap](../../roadmap.md) step 11 status, [architecture overview](../../architecture/overview.md).
- [verify register](../../verify-register.md): close V-124 after validation, add V-139 for multi-monitor scale behavior if not verified; V-46 is already closed (run 52988220822) and V-135 stays open.
- Crate READMEs: [`koma-ui-model`](../../../crates/koma-ui-model/README.md), [`koma-ui`](../../../crates/koma-ui/README.md), [`koma-app`](../../../crates/koma-app/README.md), [`koma-db`](../../../crates/koma-db/README.md). [`koma-artwork`](../../../crates/koma-artwork/README.md) unchanged (`mix_room_rgb` already public).
- [coverage exclusions](../../testing/coverage-exclusions.md): update `window.rs` reason; no new exclusion.
- [performance](../../testing/performance.md): no new measurement in PR 8; PR 9 records real-card frames and V-125.
- Plan checkboxes updated as tasks complete; final PRs use the PR template and independent review (ADR-0036).

## Mutant Estimate
Counted by hand from the interfaces and steps above, not with `cargo-mutants`. Earlier hand counts were low by up to 2.5×; the "up to" column uses that factor. Run `cargo mutants --list --in-diff` after each task and cut at the task before a limit. The combined upper estimate is under the design cap of 300.

| Pull request | Task (area) | Hand count | Up to |
|---|---|---:|---:|
| **8a** | Task 2 data types | 5 | 13 |
| | Task 3 formatting, strings, menus | 12 | 30 |
| | Task 4 `TitlesPage` | 18 | 45 |
| | Task 5 tokens/icons | 0 | 0 |
| | Task 6 components | 0 | 0 |
| | Task 7 screen/bridge Slint | 0 | 0 |
| | Task 8 bind adapters | 14 | 35 |
| | Task 9 docs/gate slack | 4 | 10 |
| | **8a total** | **53** | **135** |
| **8b** | Task 10 `raise_enrich` | 6 | 15 |
| | Task 11 folder grid/data/bind | 10 | 25 |
| | Task 12 store/outbox | 8 | 20 |
| | Task 13 actions | 14 | 35 |
| | Task 14 pictures/visible job | 10 | 25 |
| | Task 15 window (excluded) | 0 | 0 |
| | Task 16 integration/docs/tests | 3 | 8 |
| | **8b total** | **51** | **128** |
| **All** | | **104** | **263** |

**Split rules:** if 8a's `cargo mutants --list --in-diff` crosses 250 or the Windows shard risks 900 s, split Task 8's bind/test work from Tasks 1–7 (or Tasks 1–4 model from 5–9 UI) at that boundary. 8b is split as in [Split of 8b](#split-of-8b). Keep each pull request's task list and prefix intact for review.

## Risks

| Risk | Answer |
|---|---|
| Mutants exceed the cap or Windows shard runs long | Split 8a/8b as planned; measure `--list --in-diff` after each task; koma-app mutants stay under ~100; move pure logic to `koma-ui-model` or `pictures.rs`; `window.rs` stays logic-free/excluded. |
| Slint `[TitleCardCell]` indexed by `for index[i] in grid.cells` briefly out of range when span/count changes | Headless tests in Task 8 with mock callbacks and `changed span`; `visible` updates model before next draw via synchronous callback in app/handler; provide default/empty cell fallback; gallery manual check. If Slint index out of range is fatal, pad/guard cells model (e.g. build cells for span with placeholder rows and ensure `visible` always precedes draw on count change) — test first. |
| Fixed `TitlesBridge.films/shows` and rapid tab switching | Old fading page can show the new page's state for ≤240 ms; `PageGone` only clears a title kind when no view of that kind remains; tests for switch A→B→A during fade. Folder models remain per scope. |
| Picture borrow re-entrancy and texture lifetime (V-124) | Window drops service borrow before `apply_pictures`; `apply_pictures` only edits model rows; `PageGone`/`clear_titles` before `want` drop; tests for order; validation-layer run in Task 15; if V-124 fails leave open with finding. |
| Scale factor change on multi-monitor (V-139) | Window compares `scale_factor` each frame in the notifier; schedules render+want at new scale; tests with fake scale in `pictures.rs`; manual check; add V-139 open if not hardware-checked. |
| 50k-film `genres()` over budget (52 ms finding) | Runs on `koma-store` once per visit/refresh, not UI thread; menu opens with cached names; existing finding recorded; a cheaper `genre_names` query can be added later if store thread stalls matter. |
| `Card` has only three progress states; bulb rounding disputes | D5 rule fixed and tested at boundaries; UI spec updated; integer arithmetic avoids float/saturation. |
| Grid uniform pitch differs from mock-up for rows without progress | D6; verify screenshots at rest/in progress; if owner rejects, add per-row grid height or move bulbs into text block in a later UI change (not required for function). |
| Header overflow at 960 px / pseudo-locale / long sort filter labels | Count/sort label elide/stretch test with pseudo strings at minimum width; view buttons never shrink; gallery manual check. |
| Menu `refresh_menu` focus after tick move | `Shell::refresh_menu` matches selected row by position and refocuses; token order unchanged for order items; tests in Task 8/13. |
| Stale data reads/races during scroll, tab switch, library change | Serial + visit (D11); store one waiting per view kind; `RefreshGate` 1 s; actions tests for stale/dropped/duplicate; old grid kept on refresh. |
| New `on_event` strings parameter and API churn in `actions` | Update all callers/tests in Task 13; `window.rs` excluded; compile across workspace in Task 13; document in README. |
| Existing `test-window` fixtures or folder tests break from `Screen`/row changes | Task 8 isolates fixture pages; Task 11 updates folder tests to poster cards; clippy/test gates run after each task. |
| Logs/Debug leak title, genre, picture key | Redacted `Debug` tests for every new type; `Debug` of `Action`/`TitlesPage` omits keys; manual log check Task 15. |
| Strings parity/order test breaks with many new keys | Tasks add FTL and `Strings` in same commit in same order; `cargo test -p koma-ui-model strings` per task; pseudo-locale gallery check. |
| App still shows loading/empty screen between 8a and 8b | Expected: 8a is the UI/model pull request; `koma-app` reads not wired until 8b; `progress.md` records it; 8b is stacked immediately. |
| ARM/Windows CI with arm64 jobs | arm64 gate jobs run `cargo xtask ci --no-mutants`; new code must pass Linux/Windows x64 and arm64 gate/package; no macOS CI (off by owner), local `cargo xtask macos` run before PR as required by AGENTS. |

## Questions for the Owner
None blocks the work. Decisions D1 to D10 were made by Claude under the delegation of 2026-12-28; the owner can change them. The two choices worth confirming when convenient are the placeholder colour rule (D1: wash-based dark placeholder, BlurHash unused in PR 8) and card activation remaining inert until the detail pages (D2).

## Notes for Later Pull Requests

| For | Note |
|---|---|
| 9 | `cargo xtask perf` S2 scenario on real cards; V-125 and V-124 validation; measure UI-thread frames with grid/list scrolling, artwork copies and 960 px/165 Hz; if the 2 ms bar fails, decide the fix with a new ADR before later screens. |
| 10 | Clicking a card still does nothing after playback exists; PR 10 wires playback (opener) but cards open detail pages in PR 13. `Event::ItemMenu` is still ignored. |
| 12 | Reuse `PosterCard`/`TitleListRow`/`TitleData`/placeholder and `TitlesPage` query plumbing for Home rows and "See all"; Home hero needs backdrops (not in `Card` request yet unless PR 3 added it — `Card.backdrop` exists `library.rs:108-109`). "See all" needs a way to seed Films/Shows filters when opening a tab (extend `AppState`/`TitlesPage` then). |
| 13 | Wire `TitlesIntent::Activate(ItemId)` to push `Route::Film`/`Route::Show` from cards, folder title cards and list rows; implement `Event::ItemMenu` with the item menu; Search results use the same cards. Remove D2 deferred finding and update UI spec note. |
| 14 | Fix match uses `TitleKind`/`Card` reads; review list may reuse `TitleListRow`. |
| 15 | Offline mode toasts; card activation still inert until 13. |
| 20 | Thousands separator for counts was deferred again; decide once for all counts (Library, Files, Films/Shows headers) and update Fluent keys/tests. "Clear cache" includes picture store; no picture-key logs. |
| Verify | V-124 closed in 8b if validation clean; V-139 added if scale change not hardware-checked; V-46 closed 2026-12-31 (release dry run 52988220822); V-135 stays open until arm64 signing is exercised. |
