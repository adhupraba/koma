# ADR-0016: Motion system

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)
- **Related:** [ADR-0003](0003-slint-ui-with-skia-wgpu.md), [ADR-0007](0007-centralised-theme-tokens.md), [accessibility](../accessibility.md)

## Context
Animations and transitions are a top priority. Timings were first measured from a private reference recording (20 fps sampling, ±50 ms) and then set for the [Marquee design](0024-marquee-visual-design.md) in its interactive mock-up. Slint 1.19.1 facts (checked 2026-12-01): every `animate` is skipped when the platform reports reduced motion (`i-slint-compiler-1.19.1/llr/lower_expression.rs:775-790`); the winit backend reads that preference on Windows only ("Animation effects" off, `i-slint-backend-winit-1.19.1/windows_settings.rs:13-34`); the `slint` crate has no public setter for it (only the internal `SlintContext::set_motion_preference`, `i-slint-core-1.19.1/context.rs:449`, and the testing backend); `spring(bounce)` easing exists; `Flickable` has built-in fling and honours reduced motion (`i-slint-core-1.19.1/items/flickable.rs:63-89, 295-297`).

## Decision
- All durations/easings are `Motion` tokens (ADR-0007), listed in [theme tokens §8](../design/theme-tokens.md#8-motion): push/pop 240 ms `ease-out-quart` (outgoing page moves left and dims), tab crossfade 240 ms, sheets 260 ms fade + scale from 0.92, menus 100 ms, artwork crossfade 100 ms, player open 450 ms, player controls 300 ms, featured-hero crossfade 700 ms, page colour change 900 ms. Easings are Slint's named curves, so the mock-up and the app use identical curves.
- Slint animations and states implement declarative motion (including `spring()` where a token asks for it); scrolling and fling use `Flickable`'s built-in behaviour. Custom velocity-driven motion is driven from Rust only if S2 shows a need.
- **Reduced motion follows Slint's semantics [Call]:** when the OS or Settings → Appearance → Motion asks for reduced motion, **every** animation is off and changes are instant; looping animations are static and the featured hero does not rotate. On Windows, Slint already does this from the OS setting. On macOS and Linux `koma-platform` reads the OS preference itself (macOS accessibility "Reduce motion"; GNOME's `enable-animations` setting, also through the desktop settings portal **[Verify]**). Because the `slint` crate cannot set its motion preference, Koma applies the in-app setting and the macOS/Linux preference by setting every `Motion` duration token to 0 (the tokens are `in-out` for this, ADR-0007) **[Call]**; a zero duration completes immediately **[Verify]** in a headless test.

## Consequences
- Motion is tunable in one place; UI tests advance mocked time to assert end states, and use the testing backend's motion preference to test reduced motion.
- With reduced motion there are no short fades either; the spec accepts instant changes.

## Alternatives considered
- Per-component hard-coded durations: rejected (ADR-0007).
- Keeping short fades under reduced motion: impossible on Windows without bypassing Slint's `animate`, which would split the motion system in two. Rejected.
