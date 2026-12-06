# Accessibility

## Target
Koma meets the **WCAG 2.2 level AA** success criteria where they apply to a desktop application **[Call]**
(WCAG 2.2 is a W3C Recommendation; current edition dated 12 December 2024, https://www.w3.org/TR/WCAG22/, checked
2026-12-01). Criteria written for web pages are applied by their intent.

## Requirements
- **Keyboard:** every action works without a mouse; arrow keys, Enter, Esc and the shortcuts in
  [UI spec §6](design/ui-spec.md#6-input) ([ADR-0013](adr/0013-input-model-and-focus.md)). Open sheets keep focus
  inside them and Esc always leaves them; there are no other keyboard traps.
- **Visible focus:** the 2 px brass ring, 3 px outside every focusable element; a focused element is scrolled
  into view and never hidden under the top bar or an overlay.
- **Screen readers:** Slint's `accessibility` feature (AccessKit) exposes `accessible-role`, `accessible-label` and
  related properties. Every interactive element has a role and a label, including Koma's window buttons, menus
  and sheets. Slint's `AccessibleRole` has no dialog, menu or menu-item roles (`i-slint-common-1.19.1/enums.rs:467`),
  so those use the closest roles plus descriptive labels until Slint adds them.
- **Contrast:** text colours meet AA or better on their backgrounds ([theme tokens §4](design/theme-tokens.md#4-contrast-wcag-2x-computed-2026-12-01));
  `text-tertiary` is decorative only.
- **Reduced motion:** the OS preference and Settings → Appearance → Motion turn every animation off
  ([ADR-0016](adr/0016-motion-system.md)). Slint reads the OS preference on Windows; `koma-platform` reads it on
  macOS and Linux.
- **Text size:** Koma follows the OS display scale; all sizes are logical pixels.
- **Captions:** subtitle size, colour and background box are user settings.

## Testing
- Headless UI tests find elements by accessible label, so a missing label fails a test.
- Each release: a manual pass with Narrator or NVDA (Windows), VoiceOver (macOS) and Orca (Linux) over the main
  flows (browse, open a title, play, change subtitles, settings) **[Call]**.
- The step 11 rerun of the S2 scenario on `koma-ui` measures the CPU cost of AccessKit while scrolling virtualised lists with a screen reader running (slint-ui/slint
  issue #3867, open as of 2026-12-01).
