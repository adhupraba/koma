# Mockups

Static HTML mockups that exercise the [theme tokens](../theme-tokens.md) (CSS custom properties mirror the
Slint token names). They show **layout and palette**, not final components; artwork is placeholder gradients
(no third-party art). Rating badges are neutral placeholders, not third-party logos.

| File | What |
|---|---|
| `koma-mockups.html` | All screens; query params `?screen=home\|detail\|player\|sheet\|menu\|palette` and `&theme=aqua\|iris\|ember` |
| `home-aqua.png` | Home, default palette |
| `detail-aqua.png` | Movie detail (Resume state), default palette |
| `player-aqua.png` | Player with control bar and scrub preview |
| `sheet-aqua.png` | Player Settings sheet (two-pane) over dimmed video |
| `menu-aqua.png` | Player gear menu with Playback Speed submenu |
| `palette-aqua.png` | Token swatches and the three accent options |
| `home-iris.png`, `home-ember.png` | Same Home with alternative accents (swap demo) |

Regenerate PNGs (Linux, Chrome installed):
```sh
cd docs/design/mockups
for s in home detail player sheet menu palette; do
  google-chrome --headless=new --hide-scrollbars --virtual-time-budget=8000 --window-size=1470,956 \
    --screenshot="$s-aqua.png" "file://$PWD/koma-mockups.html?screen=$s&theme=aqua"
done
for t in iris ember; do
  google-chrome --headless=new --hide-scrollbars --virtual-time-budget=8000 --window-size=1470,956 \
    --screenshot="home-$t.png" "file://$PWD/koma-mockups.html?screen=home&theme=$t"
done
```
Fonts (Inter) and icons (Phosphor regular/bold/fill, SRI-pinned) load from CDNs; offline renders fall back
to system fonts.

Menu highlight uses the accent colour (rather than the OS system highlight).
