# `koma-artwork` design

> **Note, 2026-12-29:** `ArtworkPipeline`, `fetch_remote` and the 7-day disk cache (module `fetch` below) are gone.
> `Pictures` (module `store`) fetches, checks and keeps pictures in a store of 2 GiB, a picture from the network for
> at most 180 days ([ADR-0071](../../adr/0071-details-and-pictures-kept-for-180-days.md),
> [crate README](../../../crates/koma-artwork/README.md)).
>
> **Note, 2026-12-29:** the module `budget` (`TextureBudget`) is gone: `PictureCache` (module `cache`) holds the
> textures and never evicts a picture that a page wants, and `PictureQueue` (module `queue`) holds what pages ask for.
> The boxes of `SizeBucket` are now the sizes on the screen, `decode_to` crops to the shape of the box before it scales,
> and placeholder and colour come from the whole picture (`decode_whole`)
> ([plan](../plans/2026-12-29-phase1-step11-6-artwork-service.md), D3, D5, D9).

Date: 2026-12-25
Status: Accepted (implemented in phase 1 step 9-3)
Related: [design doc §8.4](2026-12-01-koma-design.md#84-artwork), [theme tokens §2 & §4](../../design/theme-tokens.md),
[performance budgets](../../testing/performance.md), [ADR-0026](../../adr/0026-security-model.md),
[ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0029](../../adr/0029-network-tls-and-credentials.md)

## 1. Purpose

`koma-artwork` handles local artwork filename matching, safe bounded image decoding and resizing, BlurHash
placeholders, contrast-clamped room wash colours, VRAM LRU accounting, and cached HTTPS artwork retrieval.

## 2. Crate boundaries

`koma-artwork` uses `#![forbid(unsafe_code)]` and `#![deny(missing_docs)]`. It depends on `koma-core`, `koma-net`,
`image 0.25.10` (`default-features = false`, features `jpeg`, `png`, `webp`), `blurhash 0.2.3` (`MIT OR Apache-2.0`),
`thiserror`, `tracing`, and `url`. All operations are blocking and run off the UI thread (ADR-0031).

## 3. Modules

- `local`: matches only recognised artwork filenames (`poster.*`, `folder.*`, `fanart.*`, `backdrop.*`, `logo.*`,
  `clearlogo.*`, `clearart.*`, `seasonXX-poster.*`, `season-specials-poster.*`, `<video>-poster.*`,
  `<video>-fanart.*`, `<video>-thumb.*`) with `jpg`, `jpeg`, `png`, or `webp` extensions (case-insensitive).
  Arbitrary images are never treated as artwork (design doc §8.4).
- `decode`: header-first decoding enforcing `MAX_IMAGE_DIM = 8192` and `MAX_DECODED_BYTES = 32 MiB` (ADR-0026),
  rejecting unsupported formats before pixel allocation, and aspect-preserving downscaling for logical `SizeBucket`
  targets scaled by display scale factor (`[1.0, 4.0]`).
- `blurhash`: encodes `DecodedImage` into compact `4x3` BlurHash strings and decodes them with the same dimension
  and byte-size limits.
- `colour`: extracts the sRGB mean of opaque pixels, scales it in linear light to `MAX_WASH_LUMINANCE = 0.10`
  (`u8` rounding within ~0.002) so `room = artwork.mix(house, 0.4)` preserves dark-background text contrast (V-28
  remains open for visual verification with real posters), and provides exact WCAG 2.x contrast computation.
- `budget`: `TextureBudget` tracks uploaded artwork textures against the `256 MiB` VRAM LRU budget
  (`docs/testing/performance.md`) and reports evicted keys.
- `fetch`: `ArtworkPipeline` combines HTTPS validation (ADR-0029), `koma-net::HttpClient` (`MAX_IMAGE_BYTES`),
  decoding, `32 × 32` BlurHash thumbnail encoding, wash colour extraction, and `koma-net::DiskCache` (7-day TTL,
  SHA-256 filenames; populated only after successful decode).

## 4. Security and redaction

- `ArtworkError` messages never include URLs, local paths, or artwork contents (ADR-0028).
- Image headers are checked before allocating full pixel buffers, and `image::Limits` is enforced during decode.
- `ArtworkPipeline::fetch_remote` accepts only `https://` URLs with a host and no userinfo.
