# Design to Slint mapping

The [interactive mock-up](mockup/README.md) is written in HTML/CSS so it can be opened in a browser. Every
technique it uses, and everything in the [UI spec](ui-spec.md) and [theme tokens](theme-tokens.md), can be built
with Slint 1.19.1, but not always with a one-to-one Slint element. A few things need Koma's own code or a close
equivalent: menu, sheet and toast fade-outs and tooltips placed under their button (Koma's in-window overlays),
baseline alignment (offsets from font metrics), mixed-weight tracked text (one `Text` per word group), the
upper-case search field (upper-casing in Rust), video and glass over video ([ADR-0025](../adr/0025-video-and-ui-composition.md)),
and window chrome ([ADR-0020](../adr/0020-window-chrome-and-resizing.md)). This file lists the mapping, the
evidence and those exceptions.

**Evidence.** Checked on 2026-12-01 against the source of the published Slint **1.19.1** crates
(`i-slint-compiler`, `i-slint-core`, `i-slint-common`, `i-slint-renderer-skia`, `i-slint-renderer-femtovg`,
`i-slint-backend-winit`, `i-slint-backend-testing`), which contain the reference documentation as doc comments,
and against slint-ui/slint GitHub issues read on that date. Paths below are inside those crates (`compiler/` =
`i-slint-compiler`, `core/` = `i-slint-core`, `skia/` = `i-slint-renderer-skia`, `winit/` =
`i-slint-backend-winit`, `common/` = `i-slint-common`). Anything not confirmed this way is marked **[Verify]**.

## Element and property mapping

| Mock-up (CSS) | Slint 1.19.1 | Evidence |
|---|---|---|
| Absolute positioning, flex rows/columns, stacking | `x`/`y`, `HorizontalLayout`, `VerticalLayout`; one window tree ordered with `z` | `compiler/typeregister.rs:37` |
| `align-items: baseline` (row heads, scores) | no baseline alignment in layouts; offset items by the difference of their `font-metrics.ascent` | `common/enums.rs:413-426`; `compiler/builtin_elements.rs:1217` |
| Wrapping poster grids (`flex-wrap`) in the library | `Grid`: Rust gives the numbers of the items near the visible part, the screen creates an element for each at the place that the grid computes from its columns, and the grid scrolls with its page ([ADR-0060](../adr/0060-grids-create-their-own-cells.md)) | `koma-ui/ui/shell/list.slint`; `koma-ui-model/src/focus/list.rs` |
| Small wraps (chips, option pills, recent searches) | `FlexboxLayout` (instantiates every child: fine for tens of items, not for grids) | `compiler/builtin_elements.rs:2983-3176` |
| Vertical page scrolling, wheel smoothing, trackpad momentum | `Flickable` (built-in fling, per-OS velocity tracking); set `mouse-drag-pan-enabled: false` so mouse presses are not held back 100 ms | `core/items/flickable.rs:66-81`; `compiler/builtin_elements.rs:1657-1677` |
| Horizontal rows inside the vertical page | `Flickable` per row. `ListView` virtualises vertical lists only, so long rows (Unwatched, More like this) are windowed by hand from `content-x` (slint-ui/slint issue #3614, open). A trackpad gesture with horizontal drift is captured by the row and its vertical part is lost (no axis lock), so `Shelf` has nothing to scroll while a turn of the wheel goes more up or down than sideways, and leaves it to the page (headless test of 2026-12-23; the owner ran the steps of V-73 on 2026-12-24 and reported them working). With Shift, `Flickable` swaps the two directions itself except on macOS, where the system does; `TouchArea.scroll-event` gets them unswapped. The row buttons lie beside the `Flickable`, over it, so the wheel over them passes to the row; they scroll it with `scroll-to` and have a plain fill, no `BackdropBlur` | `compiler/widgets/common/listview.slint:13`; `core/items/flickable.rs:591-604, 694-706` |
| Scrollbars | `Flickable` draws none; a thin bar drawn from `content-y` in a wider `TouchArea`, which scrolls with `scroll-to` | `compiler/builtin_elements.rs:1651-1652`; `koma-ui/ui/components/scroll-area.slint` |
| `border-radius` (per corner), solid borders, inset hairlines | `Rectangle` `border-*-radius`, `border-width`, `border-color` (borders are drawn inside the geometry) | `compiler/builtin_elements.rs:553-643` |
| `overflow: hidden` with rounded corners | `clip: true` on a rounded `Rectangle`; `Image` has no radius, so artwork sits in a clipped `Rectangle` | `compiler/builtin_elements.rs:579-625, 820-967` |
| Focus ring 3 px outside a clipped card | a sibling bordered `Rectangle` (a child of the clipped artwork would be clipped) | `compiler/builtin_elements.rs:1493-1587` |
| `box-shadow` (offset, blur, spread) | `drop-shadow-offset-x/y`, `-blur`, `-spread`, `-color`; rendered once into a cached texture and faded and scaled with its element. Animate a lit bulb's `opacity`, not its shadow colour | `compiler/builtin_elements.rs:644-677`; `core/graphics/boxshadowcache.rs:17, 62-99` |
| Linear and radial gradients with transparent stops | `@linear-gradient`, `@radial-gradient` (Skia interpolates premultiplied, like CSS) | `skia/itemrenderer.rs:309-339` |
| `backdrop-filter: blur(n)` over the interface (scrolled top bar, menus and sheets on library pages) | `Rectangle { backdrop-blur: n; }`, same standard deviation as CSS; implemented by the Skia and FemtoVG renderers, not the software renderer. **Rule:** put `opacity` and transforms on the same element as `backdrop-blur`; an ancestor with opacity below 1 or `cache-rendering-hint` hides the backdrop, so the glass would "pop" when a fade ends. On wgpu every frame is a full repaint, so every visible glass element is re-filtered every frame | `compiler/builtin_elements.rs:710-761`; `skia/itemrenderer.rs:943-968`; `i-slint-renderer-femtovg/itemrenderer.rs:669` |
| `backdrop-filter` over the video (player chips, menus, sheets, panels, toasts) | the glass component shows the video frame blurred once per video frame by `koma-render`: an `Image` under the panel's rounded `clip`, placed where the video lies relative to the panel, with the player shades drawn over it where they lie and the same tint, hairline and radius ([ADR-0025](../adr/0025-video-and-ui-composition.md)). Live `backdrop-blur` would re-filter on every UI frame: in S2 a sheet with live blur over playing video missed about 140 of ≈ 740 vsyncs in 4.5 s on the AMD panel | S2, 2026-12-06 ([ADR-0003](../adr/0003-slint-ui-with-skia-wgpu.md#spike-results)) |
| `opacity` | `opacity` on a leaf element (no children) needs no layer; on an element with children Skia draws an offscreen layer. **Rule (S2, 2026-12-06):** fade groups by multiplying a fade factor into their colours' alpha (`with-alpha`, `transparentize`) instead of `opacity`, and check overlapping children, which then show through each other. A tab crossfade fades only the incoming page over the opaque outgoing one; a push dims the page below with an overlay `Rectangle`; a sheet scrim fades its colour. `cache-rendering-hint` on fading pages made the AMD panel worse (tab misses 5 → 12). It pays only for a page that a sheet or menu covers, where Koma sets it (`PageBridge.covered`; [measured on 2026-12-23](../testing/performance.md#step-7-the-interfaces-frames-2026-12-23)). With glass over video from the blurred frame, these rules cut missed frames per 60 s pass from 65–98 to 25 (NVIDIA, 240 Hz) and from 291–311 to 83–90 (AMD, 165 Hz) | `core/items.rs:953-978`; `skia/itemrenderer.rs:1090-1145`; S2 ([ADR-0003](../adr/0003-slint-ui-with-skia-wgpu.md#spike-results)) |
| `transform: translate/scale` | `x`/`y`, `transform-scale-x/y`, `transform-origin` | `compiler/typeregister.rs:337-345` |
| `transition` with `cubic-bezier` | `animate prop { duration; delay; easing; }`; the mock's curves are Slint's named ones (`ease-out`, `ease-out-quart`, …); `spring(bounce)` also exists. A new target restarts from the current value, like CSS transitions | `compiler/lookup.rs:955-995`; `core/properties/properties_animations.rs:399-430` |
| Reduced motion (`.reduced` in the mock) | Slint skips every `animate` when the platform reports reduced motion; it reads the OS only on Windows. Koma sets every `Motion` duration to 0 for the in-app setting and the macOS/Linux preference ([ADR-0016](../adr/0016-motion-system.md)) | `compiler/llr/lower_expression.rs:775-790`; `winit/windows_settings.rs:13-34` |
| Looping animation (bulb spinner) | a 150 ms `Timer` stepping a counter; `animation-tick()` would keep the window redrawing every vsync | `core/animations.rs:341-347` |
| Page colour fading between films (`@property --room` transition) | `animate` on a colour property of the page component; globals cannot hold animations, so `Palette.room` is only the target value | `compiler/object_tree.rs:987-1008`; `core/graphics/color.rs:384-435` |
| `color-mix(in srgb, …)` (computed in JS as an sRGB lerp) | `Color.mix(other, factor)` (sRGB, weights the receiver) | `compiler/lookup.rs:1417`; `core/graphics/color.rs:384` |
| Fonts: Big Shoulders Display, Instrument Sans | `import "fonts/….ttf";` + `font-family`, `font-weight`, `font-italic`; variable-font weights work (fontique supplies `wght`, Skia applies it) | `skia/font_cache.rs:29-70`; both fonts are OFL (Google Fonts metadata, checked 2026-12-01) |
| `letter-spacing` in em | `letter-spacing` is a length: tokens compute `font-size * em` | `compiler/builtin_elements.rs:1164-1173` |
| `line-height` | `line-height-factor`, relative to the font's natural line height, not the font size. The mock-up's CSS writes `calc(var(--nlh-d) * F)` with the natural heights rounded to 1.19 and 1.22, or `line-height: 1`, which is factor 0.835 of the display face; the factors are in [theme tokens](theme-tokens.md#5-typography) | `compiler/builtin_elements.rs:1174-1190` |
| `-webkit-line-clamp`, `text-overflow: ellipsis` | `max-lines` + `overflow: elide` + `wrap: word-wrap` (the ellipsis goes on the last visible line) | `compiler/builtin_elements.rs:1109-1113, 1153-1163` |
| `text-transform: uppercase` | `.to-uppercase()` on `Text`; `TextInput` has no text transform, so the upper-case search field upper-cases the edited string in Rust | `compiler/lookup.rs:1361`; `compiler/builtin_elements.rs:2419-2500` |
| Mixed weights in one wrapped block (billing block 300/700 with tracking) | `StyledText` has no letter-spacing, default weight, line-height factor or elide (issue #14586, open), so the billing block is one `Text` per name or phrase in a wrapping `FlexboxLayout` (wraps between word groups) | `compiler/builtin_elements.rs:1263-1365` |
| Subtitle outline (`-webkit-text-stroke`, `paint-order`) in the Settings preview | `Text` `stroke`, `stroke-width`, `stroke-style: outside`. Player subtitles are drawn by `koma-render` with the video picture | `compiler/builtin_elements.rs:1191-1215`; `common/enums.rs:75-82` |
| Icons (Phosphor font in the mock) | Phosphor SVGs via `@image-url` with `colorize` | `compiler/builtin_elements.rs:823-830` |
| Artwork `object-fit: cover/contain` | `Image` `image-fit: cover/contain/fill`. Skia filters linearly without mipmaps, so a 3× downscale aliases: `koma-artwork` delivers images at the physical display size for the current scale factor | `compiler/builtin_elements.rs:848-880`; `skia/itemrenderer.rs:508-513, 564-569` |
| Artwork loaded off the UI thread | a worker decodes and copies the pixels into mapped upload memory (`koma_render::StagedPicture`); the UI thread records the copy into a texture in the rendering notifier and wraps it with `slint::Image::try_from` (`Image` is not `Send`) | `core/graphics/image.rs:981-999`; `core/graphics/wgpu_30.rs` |
| Bulb frames on genre tiles and the empty-state board (SVG dashed rectangle with round caps) | `Path` with `stroke-dash-array` and `stroke-line-cap: round`, the halo is a second, wider translucent stroke. Zero-length dashes draw dots (V-19, 2026-12-23). Slint fits the viewbox into the element less the stroke width, so each `Path` has to be larger than its viewbox by its own stroke width and start half of it earlier; else it is scaled, and halo and dots lie apart | `compiler/builtin_elements.rs:3273-3298`; `skia/itemrenderer.rs:864-891` |
| Hover states, pointer drag on sliders and the scrub bar | `TouchArea` (`has-hover`, `pressed`, `moved`, `mouse-x`) | built-in |
| Keyboard focus ring, arrow-key focus moves | `FocusScope` + Koma's Rust focus engine; components register id and rectangle with it ([ADR-0013](../adr/0013-input-model-and-focus.md)); the ring is a bordered `Rectangle` | `compiler/typeregister.rs:431` |
| Menus with drill-down submenus, season picker, selects | Koma's in-window overlay (fade in, drop 4 px, fade out, outside-click close, edge clamping, keyboard). Not `PopupWindow`: it closes instantly with no exit animation and closes sibling popups of the same parent | `compiler/builtin_elements.rs:3493-3561`; `core/window.rs:2280-2291, 2429-2452` |
| Right-click card menu, Menu key, Shift+F10 | `TouchArea` `pointer-event` (right button) and key handling in a `FocusScope`, opening Koma's menu. Not `ContextMenuArea`: it shows native OS menus on Windows and macOS and the style's menus elsewhere | `compiler/builtin_elements.rs:2153-2241`; `winit/winitwindowadapter.rs:2467-2499` |
| Tooltips on icon buttons | Koma's tooltip overlay: a 600 ms `Timer`, centred under the button. Slint's built-in `Tooltip` element (`TooltipArea` is internal) has a fixed 500 ms delay and is anchored at the pointer | `compiler/builtin_elements.rs:3564-3686`; `compiler/passes/lower_tooltips.rs:4-14` |
| Toasts | Koma's in-window overlay | — |
| Edit Home reordering | `TouchArea` drag plus model moves, with a keyboard path. Not `DragArea`/`DropArea`, which are for data transfer between apps | `compiler/builtin_elements.rs:1367-1434, 1883-1969` |
| Modal sheets with a dimmed backdrop | a full-window `Rectangle` scrim plus the sheet, both animated, in an overlay layer; Koma traps focus inside the sheet itself (Slint's Tab order walks the whole tree) | `core/window.rs:2429-2452` |
| Window (Windows, Linux): frameless, window buttons, drag region | `Window { no-frame: true; }`, `WindowMoveArea`, `minimized`, `maximized`, `full-screen`, `close()`; snap layouts and the Linux button order need `koma-platform` code ([ADR-0020](../adr/0020-window-chrome-and-resizing.md)) | `compiler/builtin_elements.rs:2258-2383` |
| Window (macOS) | not frameless: transparent title bar and full-size content through the winit window-attributes hook; the system buttons are positioned by `koma-platform` (winit has no API for it) | `winit/lib.rs:346-350`; `winit-0.30.13/src/platform/macos.rs:275-341` |
| Hiding the cursor after 3 s in the player | `mouse-cursor: none` takes effect only on the next pointer event (issue #15233, open), so Koma hides the cursor through winit's `set_cursor_visible` via `slint::winit_030::WinitWindowAccessor` (`unstable-winit-030`) | `common/enums.rs:218-222`; `winit/lib.rs:1169-1236` |
| Text inputs (search, share form) | `TextInput` (`input-type: password` for secrets) | built-in |
| User-visible strings | Fluent strings supplied from Rust, not `@tr` (which uses gettext or bundled `.po` files); see [i18n](../i18n.md) | `core/translations.rs:190-260` |
| Accessibility | `accessible-role`, `accessible-label` and related properties (AccessKit). `AccessibleRole` has no dialog, menu or menu-item roles, so Koma's sheets and menus use the closest roles plus labels ([accessibility](../accessibility.md)) | `compiler/typeregister.rs:363-391`; `common/enums.rs:467` |

## What Slint does not provide, and how the mock-up stays buildable

| Need | Not in Slint 1.19.1 | Koma's approach (mirrored in the mock-up) |
|---|---|---|
| Video picture | no video element, no underlay under Skia on wgpu, no HDR surface | `koma-render` renders the frame, with subtitles and ambient light, into an `Rgba8Unorm` texture shown with `slint::Image::try_from(wgpu::Texture)`, which accepts `Rgba8Unorm`/`Rgba8UnormSrgb` only (`core/graphics/wgpu_30.rs:120-139`): SDR output. HDR output (phase 2) needs a surface of Koma's own ([ADR-0025](../adr/0025-video-and-ui-composition.md)). The mock uses an HTML `<video>`. |
| Glass over HDR video (phase 2) | Slint cannot blur pixels of a surface it does not draw | decided with the phase-2 composition, for example from the blurred 48 × 24 frame copy ([ADR-0025](../adr/0025-video-and-ui-composition.md)). In phase 1 real blur sees the video, as in the mock, which blurs the real `<video>` with `backdrop-filter`. |
| Scrub preview and chapter thumbnails | no frame grabbing | a second decode session produces small frames off the UI thread and hands them over as `SharedPixelBuffer` images. The mock uses a second `<video>` element. |
| Ambient light around letterboxed video | no image blur; bilinear upscaling of a 48 × 24 image by about 40× shows banding (`skia/itemrenderer.rs:508-513`) | `koma-render` draws the glow into the video picture with a shader from the 48 × 24 copy of the current frame (design doc §7.4). The mock draws the same 48 × 24 canvas, which the browser upscales smoothly. |
| Page colour from artwork | no colour extraction | Rust picks the artwork's mid colour once, at import, and stores it; Slint mixes it with the house colour (`Color.mix`). The mock-up uses each title's stored palette. |
| Keyframe animations | no `@keyframes` | a `Timer` steps the bulb spinner; each splash bulb and the fade of the splash have a one-shot `Timer` of their own from the window's first frame (a rendering notifier in Rust tells it), because timers that follow one another each add up to a frame of delay. |
| Exit animations of popups | `PopupWindow` closes at once | menus, sheets, tooltips and toasts are Koma's in-window overlays, removed after their fade-out. |
| Text shadow | none | not used; subtitles use an outline stroke. |
| Tabular (fixed-width) digits | no OpenType feature control found | time labels sit in fixed-width boxes so they do not jitter. |
| CSS filters, masks, blend modes, clip paths | none | not used anywhere in the mock-up (see the header of `mockup/app.css`). |

## Open points for `koma-ui` and the spike results

- **Blur over the video:** settled on Linux in S2 (2026-12-06): glass over playing video uses the frame blurred once
  per video frame (mapping table above). Glass over HDR video is a phase-2 question
  ([ADR-0025](../adr/0025-video-and-ui-composition.md)).
- **[Verify]** Cost of real backdrop blur: Slint warns that it "re-reads and filters every pixel beneath the
  rectangle each time the area is redrawn", and users report it as slow (issue #15248). The step 11 rerun of the S2
  scenario on `koma-ui` measures GPU time per
  glass element at 1080p and 4K, at blur 24 and 12, with lower blur or opaque `glass-strong` as fallbacks. Linux (S2,
  2026-12-06; the player with five glass elements open over playing video; UI-thread render CPU p50): no blur 0.80 ms
  (NVIDIA, 1080p) and 0.75 ms (AMD, 2560 × 1600), blur 12 1.34 and 1.43 ms, blur 24 1.46 and 1.55 ms. GPU time per
  element, 4K output, Windows and macOS are still open.
- **[Verify]** Look of the system font fallback for non-Latin text on Windows and macOS ([i18n](../i18n.md)); Linux is
  checked.
- Closed 2026-12-23: blur under `transform-scale` and during fades (V-18). In 60 pictures a second of a glass sheet that
  opens, recorded with a software GPU only (Xvfb, lavapipe), the blurred part scales and fades with the panel and nothing
  jumps at the end.
- Closed 2026-12-23: natural line heights (V-16). Slint takes them from the fonts as Chrome does; Chrome rounds ascent and
  descent to whole pixels, so a line may differ by up to 1 px.
- Closed 2026-12-01: variable-font weight selection works (see the Fonts row).

## Parts of the mock-up that are not part of the design

- Procedural poster art (`mockup/data.js`) stands in for real artwork images.
- The "Mock-up" button (top right) is a navigation aid for reviewing screens.
- Window caption buttons do nothing, and the title bar (the top bar, and the top of the player) moves no window.
- Picture in picture is simulated inside the page; in the app it is a separate OS window.
