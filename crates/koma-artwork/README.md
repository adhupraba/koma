# koma-artwork

Koma's artwork pipeline ([design](../../docs/superpowers/specs/2026-12-25-koma-artwork-design.md),
[design doc §8.4](../../docs/superpowers/specs/2026-12-01-koma-design.md#84-artwork)). Handles recognised local
artwork filenames, header-first bounded decoding and resizing, `BlurHash` placeholders, contrast-clamped room wash
colours, 256 MiB VRAM LRU budget tracking, and the store that fetches, checks and keeps pictures over `koma-net`
([ADR-0071](../../docs/adr/0071-details-and-pictures-kept-for-180-days.md)).

## Public API
- `LocalArtworkRole`, `classify_local_artwork`, `find_local_artwork` (`local`).
- `SizeBucket`, `DecodedImage`, `MAX_IMAGE_DIM`, `MAX_DECODED_BYTES`, `target_pixels`, `decode_and_resize`
  (`decode`).
- `DEFAULT_COMPONENTS_X`, `DEFAULT_COMPONENTS_Y`, `encode_blurhash`, `decode_blurhash` (`blurhash`).
- `HOUSE_RGB`, `MAX_WASH_LUMINANCE`, `extract_wash_rgb`, `mix_room_rgb`, `wcag_contrast` (`colour`).
- `DEFAULT_VRAM_BUDGET_BYTES`, `TextureBudget` (`budget`).
- `Pictures` (implements `koma_core::PictureStore`), `STORE_BYTES`, `ArtworkAsset`, `process_bytes` (`store`).
- `ArtworkError` (root).

## Invariants
- `#![forbid(unsafe_code)]`; blocking by design, no Tokio runtime (ADR-0031).
- Only recognised artwork filenames with `jpg`, `jpeg`, `png`, or `webp` extensions are matched; arbitrary image
  files are never treated as artwork (design doc §8.4).
- Header dimensions, PNG ancillary chunks, and decoded RGBA8 size are checked against `MAX_IMAGE_DIM` (8,192 px)
  and `MAX_DECODED_BYTES` (32 MiB) via `image::Limits` before pixel allocation (ADR-0026). `ImageError::Limits`
  maps to `ArtworkError::Limit`.
- `Pictures::keep_url` asks only `https://image.tmdb.org` and `https://assets.fanart.tv`, without a user name,
  password or port, and sends the address as it was checked. Redirects are followed by the HTTP client.
- Only bytes that decode are stored. A picture that is larger than 1920 px on a side or than 2 MiB is scaled to fit
  and written again, as JPEG with quality 90 or as PNG when a pixel is transparent; if that copy is not shorter, the
  picture is stored as it came. So a stored picture can still be larger than 1920 px.
- A picture from the network is stored under the SHA-256 of its address for 180 days. One that was stored less than a
  day ago is not loaded again; an older one is used when loading fails with `Unavailable`. A stored picture that does
  not decode counts as absent. A picture of the user is stored under the SHA-256 of the stored bytes, without an end;
  its file may have at most 32 MiB.
- After a host could not be reached (also a `429` or `5xx`), it is sent nothing for 5 minutes. Offline mode, a
  refused address, a missing picture and an interrupt silence no host.
- One `Pictures` and one `DiskCache` of the folder `artwork` serve the whole program. Errors and logs hold no address,
  path or image content (ADR-0028).
- `BlurHash` is computed from a copy of at most `32 × 32`.
- Extracted wash colours take the sRGB mean of opaque pixels and scale in linear light to `MAX_WASH_LUMINANCE`
  (`0.10`, `u8` rounding within ~0.002) so `room = artwork.mix(house, 0.4)` keeps dark-background text contrast;
  V-28 stays open for visual confirmation with real posters.

## How to test
`cargo test -p koma-artwork`.
