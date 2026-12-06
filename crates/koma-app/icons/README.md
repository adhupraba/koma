# App icons (placeholder)

Placeholder icons for packaging ([ADR-0034](../../../docs/adr/0034-packaging-and-installers.md)). The design source
defines no app icon yet; Koma's final mark is open as V-71 in the [verify register](../../../docs/verify-register.md).

The shape: a rounded square in the `house` colour (`#1A0F14` in [theme tokens](../../../docs/design/theme-tokens.md)),
corner radius 22 % of the side, with a centred lit bulb, a disc in the `accent` colour (`#E8B04B`) 36 % of the side
across. Made once with Pillow 12.1.1 (2026-12-06), run inside this folder:

```python
from PIL import Image, ImageDraw

SIDE = 1024
image = Image.new("RGBA", (SIDE, SIDE), (0, 0, 0, 0))
draw = ImageDraw.Draw(image)
draw.rounded_rectangle((0, 0, SIDE - 1, SIDE - 1), radius=round(SIDE * 0.22), fill="#1A0F14")
r = SIDE * 0.18
draw.ellipse((SIDE / 2 - r, SIDE / 2 - r, SIDE / 2 + r, SIDE / 2 + r), fill="#E8B04B")
for n in (32, 128, 256, 512):
    image.resize((n, n), Image.LANCZOS).save(f"{n}x{n}.png", optimize=True)
image.save("icon.icns")
image.resize((256, 256), Image.LANCZOS).save(
    "icon.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)]
)
```

`cargo-packager` takes the PNGs, `icon.icns` (macOS) and `icon.ico` (Windows installer); `build.rs` embeds
`icon.ico` in `koma.exe`; Flatpak installs `512x512.png`.
