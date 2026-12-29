# koma-artwork

Koma's artwork pipeline ([design](../../docs/superpowers/specs/2026-12-25-koma-artwork-design.md),
[design doc §8.4](../../docs/superpowers/specs/2026-12-01-koma-design.md#84-artwork)). Handles recognised local
artwork filenames, header-first bounded decoding, cropping and scaling, `BlurHash` placeholders, contrast-clamped room
wash colours, the queue of the pictures that pages ask for, the cache of those on the GPU, and the store that fetches,
checks and keeps pictures over `koma-net` ([ADR-0071](../../docs/adr/0071-details-and-pictures-kept-for-180-days.md)).

## Public API
- `LocalArtworkRole`, `classify_local_artwork`, `find_local_artwork` (`local`).
- `SizeBucket`, `DecodedImage`, `MAX_IMAGE_DIM`, `MAX_DECODED_BYTES`, `target_pixels`, `decode_to`, `decode_whole`,
  and `decode_full` with `FullPicture::fit_to`, the two steps of `decode_to` for a caller that may give up between them
  (`decode`).
- `DEFAULT_COMPONENTS_X`, `DEFAULT_COMPONENTS_Y`, `encode_blurhash`, `decode_blurhash` (`blurhash`).
- `HOUSE_RGB`, `MAX_WASH_LUMINANCE`, `extract_wash_rgb`, `mix_room_rgb`, `wcag_contrast` (`colour`).
- `PictureId`, `PictureCache`, `Added`, `TEXTURE_BYTES` (`cache`).
- `Wanted`, `PictureQueue`, `READY_BYTES`, `FRAME_BYTES`, `FRAME_PICTURES` (`queue`).
- `Pictures` (implements `koma_core::PictureStore`), `STORE_BYTES`, `ArtworkAsset`, `process_bytes` (`store`).
- `ArtworkError` (root).

## Invariants
- `#![forbid(unsafe_code)]`; blocking by design, no Tokio runtime (ADR-0031).
- A `SizeBucket` is the size of a picture on the screen: `Row` 48 x 72, `Candidate` 72 x 108, `Profile` 72 x 72,
  `UpNext` 150 x 84, `Shelf` 150 x 225, `Grid` 168 x 252, `Still` 320 x 180, `OneSheet` 380 x 570 and `Backdrop`
  1920 x 1080, at scale 1. Skia filters without mipmaps, so a picture much larger than its box aliases. A test compares
  the boxes that have a token with `size.slint`. Episode cards and shelf tiles use `Still`, the poster of narrow windows uses
  `OneSheet`; genre signs (330 x 130) use `Still` and are drawn 3 % larger than their picture.
- `decode_to` crops in the middle to the shape of the box, as the cards' `image-fit: cover` does, and then scales down
  what is still larger than the box. It enlarges nothing. So a picture never has more pixels than its box.
- A JPEG or PNG picture is turned as its EXIF orientation says, also the smaller copy that is stored. A picture that is
  stored as it came keeps its tag and is turned each time it is read.
- A WebP picture is shown as it is stored, and its EXIF chunk is never read: `image-webp` 0.2.5 allocates what the chunk
  declares, up to 4 GiB, unchecked and outside `image::Limits` (checked in its sources, 2026-12-29). A tag of a JPEG is
  at most 64 KiB (`zune-jpeg` 0.5.15 copies a segment that is there), and `png` 0.18.1 buffers a chunk as its bytes
  arrive, within its limit, and leaves compressed text packed.
- A WebP with a `VP8 ` frame that is not of the size of its canvas, or of the animation frame that holds it, is refused
  from its chunk headers, before it is decoded. `image-webp` 0.2.5 compares the sizes afterwards, so a frame that is too
  large costs hundreds of megabytes, and in some animations it panics. After `ALPH` in an animation frame it takes the
  next chunk as the frame whatever its name is. A lossless frame is compared first (checked in its sources, 2026-12-29).
- The placeholder and the colour of a stored picture come from `decode_whole`: the whole picture, scaled to fit into
  200 x 300, not from what a card crops.
- A `PictureId` is the key of the store and the size in physical pixels.
- `PictureQueue` holds one list of wanted pictures, in the order in which they matter; a caller with several pages joins
  their lists. A new list replaces the old one and keeps the state of what is in both. Nothing starts while 16 MiB or
  more are ready to upload. A frame takes at most 4 MiB and 16 pictures, but at least one picture, so
  a 1920 x 1080 backdrop goes alone.
- An entry keeps every item that the list names for its picture (`items`). A picture whose load brought nothing is not
  tried again until it leaves the list, gains an item, or `retry` names one of its items. A load that was interrupted
  must not call `finish`.
- `PictureCache` holds the values on the GPU within a byte limit (`TEXTURE_BYTES`, 256 MiB). It evicts what was used
  longest ago, never an id in `keep`. When the kept pictures leave no room, the new one is refused and nothing is evicted
  for it.
- Measured on the development laptop on 2026-12-29
  ([performance](../../docs/testing/performance.md#artwork-service-of-step-11-pull-request-6a-2026-12-29)):
  `PictureCache::add` of 64 list rows into a full cache has a p99 of 0.03 ms, and one call of 0.8 to 1.9 ms when its map
  grows. Decoding and scaling takes up to 84 ms for a poster and 138 ms for a 1920 x 1080 picture, but up to 695 ms for
  the largest accepted WebP, so a worker can outlast the 500 ms of the shutdown. `koma-app` checks for the interrupt
  between `decode_full` and `fit_to`, and only logs a late worker
  ([ADR-0072](../../docs/adr/0072-a-late-artwork-worker-does-not-keep-the-databases-open.md)). A process that decodes one picture at a
  time peaks at 31 MiB of resident memory for a 1920 x 1080 picture and 175 MiB for a 4096 x 2048 one.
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

`cargo run --release -p koma-artwork --example measure -- make <folder>` writes test pictures of noise and, as PNG,
of gradients with a little noise (the progressive JPEG and WebP files need `python3` with Pillow), `... -- decode
<folder>` times every picture into every box on one and two threads, each in a process of its own with its peak memory,
and `... -- cache` times `PictureCache::add` with a full cache of list rows, five times the same sequence.
