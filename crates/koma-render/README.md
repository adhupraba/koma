# koma-render

Koma's video renderer: it turns decoded frames into the picture on screen with correct colour, scaling, HDR tone
mapping to SDR and dithering ([step 5 design](../../docs/superpowers/specs/2026-12-13-koma-render-step5-design.md)).
Phase 1 draws video in the one layer that Slint shows ([ADR-0025](../../docs/adr/0025-video-and-ui-composition.md)).

## Purpose
Every decision the renderer takes is a pure Rust function in `f64`; the GPU passes only apply the values these functions
give, and the GPU output is tested against them ([ADR-0045](../../docs/adr/0045-gpu-code-tested-against-a-reference.md)).
Step 5a implements both the pure decision modules (`colour`, `transfer`, `tonemap`, `layout`, `frame`, `uniforms`) and
the three-pass GPU pipeline (`renderer`, `textures`, `staging`, and WGSL shaders). Step 5b adds semi-planar `NV12` /
`P010` conversion with visible-crop chroma clamping (`convert_semi.wgsl`), shared GPU device setup (`open_device`,
`device_select`), and Linux zero-copy Vulkan Video and VA-API DMA-BUF import (`interop`,
[ADR-0049](../../docs/adr/0049-unforgeable-hardware-tokens-in-core.md)).

## Public API
- `colour::resolve(colour, format, width, height) -> Resolved` — decides every part of a `ColourDescription`: what the stream leaves
  unstated is guessed as section 5.2 of the step 5 design says.
- `Resolved { matrix, full_range, primaries, transfer, chroma }` with `Matrix` (`Bt601`, `Bt709`, `Bt2020`), `Primaries`
  (`Bt601Pal`, `Bt601Ntsc`, `Bt709`, `Bt2020`, `DciP3`, `DisplayP3`), `Transfer` (`Bt1886`, `Srgb`, `Linear`, `Pq`, `Hlg`) and
  `Siting { x, y }` — the chroma samples' offset, in luma samples, from the centre of the luma samples each one covers.
- `colour::yuv_to_rgb(matrix)` — the 3 × 3 matrix from Y' and centred Cb, Cr to R'G'B', from the standard's `Kr` and `Kb`.
- `colour::normalise(full_range, bits)` — per-channel scale and offset from code values to Y' in 0 to 1 and centred chroma.
- `colour::gamut_to_bt709(primaries)` — linear RGB in the given primaries to linear BT.709; DCI-P3's white is adapted to
  D65 with the Bradford transform.
- `colour::soft_clip(rgb)` — soft-clips out-of-gamut linear BT.709 channels into `[0, 1]` toward BT.709 luminance, keeping
  luminance unchanged.
- `transfer::to_linear(transfer, v)` — a signal value to linear light: BT.1886 and sRGB with 1.0 for white, PQ in cd/m², HLG as
  scene light in 0 to 1 (negative inputs are clamped to 0, and PQ inputs above 1 are clamped to 1); `transfer::hlg_to_display(rgb)`
  adds the HLG system gamma 1.2 on the BT.2020 luminance for a 1000 cd/m² display; `transfer::srgb_encode(light)` (clamped to
  0 to 1) and `transfer::pq_inverse(nits)` (negative inputs clamped to 0) encode.
- `tonemap::source_peak(hdr)` — `MaxCLL`, else the mastering display's maximum, else 1000 cd/m²; values outside 50 to 10 000 cd/m²
  (inclusive) or non-finite values are ignored and fall through.
- `tonemap::Curve::new(source_peak_nits)` and `Curve::apply(rgb_nits)` — light in cd/m² to linear light where 1.0 is the SDR peak
  (`SDR_PEAK_NITS` = 203 / `REFERENCE_WHITE`); `REFERENCE_WHITE` 0.9 and `KNEE` 0.75 are the owner's starting values.
- `layout::letterbox(frame, sample_aspect, target) -> Option<Rect>` — the largest centred rectangle in whole physical pixels
  that keeps the display aspect ratio; returns `None` for an empty target or frame, treats a zero sample-aspect part as 1:1,
  and clamps each dimension to `1..=target`.
- `frame::{Plane, SourceFrame, SemiPlanarFrame, GpuFrame, RenderError}` — borrowed planar software picture
  (`SourceFrame::check`), borrowed semi-planar 4:2:0 (`NV12`/`P010`) picture with explicit coded size and visible crop
  (`SemiPlanarFrame::check`), and zero-copy hardware picture (`GpuFrame::from_surface` wraps an optional surface with its
  metadata), with `RenderError` variants
  `UnsupportedFormat`, `PlaneMismatch { plane }`, `EmptyTarget`, `StagingFull`, `NoAdapter`, `DeviceOpen`,
  `HardwareImport`, `GlassTarget`, `SubtitleImage` and `Picture`.
- `interop::{HwDecodeCap, SharedGpu, open_device}` (re-exported at the crate root alongside `pub use wgpu;`) — opens
  Koma's shared OS-native `wgpu` instance, adapter, device and queue (honouring `WGPU_ADAPTER_NAME` and `DRI_PRIME`,
  falling back to `DeviceType::Cpu` software adapters such as `lavapipe` or `WARP` when no hardware GPU exists) and
  probes Linux Vulkan Video (`HwDecodeCap::Vulkan`) or VA-API DRM render-node (`HwDecodeCap::Vaapi`, matching
  `VkPhysicalDeviceDrmPropertiesEXT`'s `(render_major, render_minor)`, overridable with `KOMA_HW_DECODE=vulkan|vaapi|off`).
- `renderer::{Renderer, Output, FrameTiming, Glass, Scaler, Encoding, TIMESTAMP_COUNT}` (re-exported at the crate root):
  - `Output<'a> { scaler, encoding, ambient: f32, glass: Option<Glass<'a>>, dynamic_peak: bool, frame: FrameTiming }`
    (`Clone, Copy, Debug, PartialEq`); `Output::new(scaler, encoding)` gives ambient `0.0`, no glass, dynamic peak on and
    `FrameTiming::REPEAT`. `FrameTiming { new, discontinuity, elapsed }` says what a draw shows, filled from
    `koma_player::Picture`: `new` is whether the draw shows another frame, `discontinuity` whether the player's epoch
    moved (a new film, a seek or a restart) and `elapsed` the media time since the previous shown picture. `ambient` is
    the glow level in the letterbox bars, clamped to 0 to 1 with NaN as 0 (off);
    `koma-render` holds no level values (the levels are theme tokens). `Glass { target, sigma_px }` asks for the glass
    backdrop: `target` is the caller's `Rgba8Unorm` texture of `glass_size` of the draw's target with
    `RENDER_ATTACHMENT | TEXTURE_BINDING` usage, and `sigma_px` the blur's standard deviation in physical pixels of the
    target (the 24-pixel token times the window's scale factor; `koma-render` divides it by 4 and clamps it to 24
    quarter-size pixels). A glass texture of another size, format or usage returns `RenderError::GlassTarget` before
    anything is recorded: nothing is drawn or submitted and the renderer is left as it was. With `dynamic_peak`, PQ frames use the renderer's
    `PeakTracker` peak, fed by the histogram the convert pass counts (until the first read-back histogram after a reset
    arrives it stays at the stream's static peak); HLG and SDR count nothing and keep their static curves.
  - `Renderer::new(device)` builds the planar and semi-planar convert compute pipelines, the ambient sum, scale, output,
    glass and subtitle pipelines, the 48 × 24 `Rgba16Float` ambient copy, the 4 KiB histogram and its ring of three
    mappable readback buffers once per device.
  - `Renderer::forget_film()` lets go of the film shown: the uploaded picture, every imported hardware surface and the
    subtitles, shown or waiting; the next `draw` clears to black. Call it before the decoder of the film frees its frame
    pool. Pipelines, buffers, plane textures and the peak tracker stay; a film's first picture resets the tracker
    through `FrameTiming::discontinuity`.
  - `Renderer::upload(device, queue, frame)` validates and uploads planar YUV directly; on failure it forgets the last frame so
    `draw` clears to opaque black.
  - `Renderer::upload_semi_planar(device, queue, frame)` validates and uploads a semi-planar `NV12`/`P010` frame with
    explicit coded size and visible `CropRect` (`P010` requires `wgpu::Features::TEXTURE_FORMAT_16BIT_NORM`).
  - `Renderer::upload_staged(device, queue, encoder, slot)` records buffer-to-texture copies from a pre-staged [`Slot`] and
    re-maps it back to its [`Staging`] ring once the caller submits `encoder` and the GPU finishes.
  - `Renderer::set_subtitles(device, queue, image)` takes the subtitles to show over the picture until the next call.
    `SubtitleImage { pixels, width, height, content }` (re-exported at the crate root) is a premultiplied, sRGB-encoded
    RGBA8 canvas over the whole target; `content` is the box holding every non-zero pixel. `None`, or an image without
    content, shows none. Only the content box and a border of two pixels are uploaded, on the calling thread, so call it
    when the subtitles change, not on every draw, and only after an earlier draw's encoder is submitted. A zero side or
    one above `max_texture_dimension_2d`, a wrong byte length, or a content box that is empty or leaves the image returns
    `RenderError::SubtitleImage` and changes nothing.
  - `Renderer::set_subtitles_staged(device, slot)` takes a `SubtitleSlot` instead: the next draw that shows a picture
    copies it into the subtitle texture before the subtitle pass, and its buffer returns to the ring after that
    submission. Whichever of the two calls came last decides what is shown. When `draw_gpu` fails after it recorded the
    copy, the subtitles are hidden until they are given again; `Renderer::has_subtitles` tells.
  - `Renderer::draw(device, encoder, target, output)` records convert, scale (`Scaler::Bilinear` or two-pass separable
    Catmull-Rom `Scaler::Bicubic`), the subtitle pass when subtitles are shown, and sRGB + IGN dither output into an `Rgba8Unorm` target texture. The convert pass is a
    compute shader (16 × 16 invocations convert a 64 × 64 tile) that writes the `Rgba16Float` intermediate as a storage
    texture and, for PQ with dynamic peak on, counts `clamp(max(R', G', B'), 0, 1)` into a 1024-bin histogram. It counts on
    a new frame (`output.frame.new`) and on the first draw after a tracker reset. With the glow on, a draw that remakes the
    ambient copy (a new frame, an upload since the copy was made, or the first draw after the glow is switched on) also
    sums the tone-mapped linear picture into the 48 × 24 cells (see Invariants) and runs the ambient sum pass; the scale
    pass then fills the bars with the copy enlarged by a cubic B-spline, as `ambient::glow` blends it. The uniforms that
    change per draw (the convert pass tone vector, `flags.w` and `stats`, the scale uniforms with their `glow` vector, and
    the output uniforms, and the glass kernel) are written through a `wgpu::util::StagingBelt` (4 KiB chunks) on the draw's encoder, so a paused
    picture redraws with new settings. The convert uniform block is `CONVERT_SIZE` = 224 bytes; its last vector `stats`
    (bytes 208..224) is `[count_histogram, sum_ambient, tiles_x, 0]`. The scale block is `SCALE_SIZE` = 48 bytes; its
    last vector (bytes 32..48) is `[ambient_level (f32 bits), glow_on, target width, target height]`. With
    `output.glass`, three more passes follow the output pass (see Invariants): a 4 × 4 reduction in linear light,
    sRGB-encoded into a quarter-size `Rgba16Float` texture, a horizontal Gaussian into a second one, and a vertical
    Gaussian with the output pass's IGN dither into the glass texture. The glass uniform block is `GLASS_SIZE` = 608
    bytes: `[tap count, dither scale (f32 bits), 0, 0]`, then one `(offset, weight, 0, 0)` vector per stored tap. With
    no frame to draw, the glass texture is cleared to opaque black, as the picture is.
  - `Renderer::wants_redraw() -> bool` is `true` while a histogram counted by an earlier draw has not been applied or
    dropped; the caller draws once more when it is set, so a paused picture shows the tracked curve. A counting draw that
    finds every slot busy (a reset while the GPU is behind) still leaves it `true`: a slot is awaited exactly while it is
    not free, and the next draw frees the slots whose readbacks landed and claims one for the counting the reset owes.
  - `Renderer::draw_timed(..., query_set) -> Result<bool, RenderError>` records the same passes with [`TIMESTAMP_COUNT`] = 12
    pass timestamps (indices `0..2` convert, `2..4` scale, `4..6` output, `6..8` ambient sum, `8..10` glass, begun
    by the reduction and ended by the vertical blur, `10..12` subtitles; a pass that does not run, such as the ambient
    sum when the copy is not remade, the glass when none is asked for or the subtitle pass when nothing is shown, still
    writes its pair with an empty compute pass) (`Ok(true)` when timestamps were written; `Ok(false)` when no frame was active and `target` was cleared
    to black).
  - `Renderer::draw_gpu(device, queue, frame, target, output) -> Result<wgpu::SubmissionIndex, RenderError>` and
    `Renderer::draw_gpu_timed(..., query_set)` import (cached by `(pool_id, handle)` with stale-pool eviction),
    synchronise (timeline semaphores + layout barriers for Vulkan Video; `VK_QUEUE_FAMILY_FOREIGN_EXT` acquire/release
    barriers for VA-API DMA-BUF), convert, scale, dither and submit a zero-copy hardware `GpuFrame`.
- `staging::{Staging, Slot}` (re-exported at the crate root) — a pre-allocated ring of mapped GPU buffers so 4K frame copies run
  on the video thread without stalling the UI thread; a full ring returns `RenderError::StagingFull` instead of allocating.
- `SubtitleStaging` and `SubtitleSlot` (re-exported at the crate root) — a ring of five mapped upload buffers for the
  subtitle thread ([design](../../docs/superpowers/specs/2026-12-24-subtitle-upload-design.md)).
  `SubtitleStaging::new(device)` allocates no buffer; `write(&image)` copies the content box and its border into a free one. It
  returns `RenderError::StagingFull` when every buffer is in use, the device is lost or it allows none that large (use
  `set_subtitles` then), and `RenderError::SubtitleImage` for an image that `set_subtitles` would refuse or one without
  content. The subtitle thread of `koma-player` uses it.

- `StagedPicture` (re-exported at the crate root) — one picture in upload memory with the texture it goes to (step 11).
  `StagedPicture::new(device, width, height, rgba)` copies straight-alpha RGBA rows into a new mapped buffer and creates
  an `Rgba8Unorm` texture with one mip level and `TEXTURE_BINDING | RENDER_ATTACHMENT | COPY_DST | COPY_SRC`; it is the
  slow part, for a worker thread. `record(encoder)` records the copy and gives the texture, which may be drawn by what is
  submitted after the encoder, and the buffer that it copies from, for the caller to drop (see the invariants). A zero
  side, a side above `max_texture_dimension_2d`, a wrong byte length or padded rows above `max_buffer_size` give
  `RenderError::Picture` before anything is created (wgpu reports such errors to its global handler, not to the caller);
  a buffer that cannot be mapped, so when the device is lost, gives `RenderError::StagingFull`. Each picture has its own
  buffer: pictures have many sizes, and a buffer of a ring returns only at a later submit or poll.

- `glass::glass_size(target) -> (u32, u32)` (re-exported at the crate root) — the size of the glass texture for a
  `target`-sized picture: a quarter of each side, rounded up, at least 1. The caller recreates the picture and glass
  textures together on a resize.

- `ambient::{AMBIENT_SIZE, glow}` — the ambient light of step 5c: `AMBIENT_SIZE` = (48, 24) cells of the copy, and
  `glow(level, rgb)`, the glow's linear light for the enlarged copy `rgb`, `decode(level · encode(c))` per channel with the
  sRGB curves (the mock-up draws the copy at the level's opacity over black in encoded values); the level is clamped as
  `Output::ambient` is.

- `peak::{HISTOGRAM_BINS, FrameStats, PeakTracker}` — the dynamic tone-map peak for PQ content (step 5c).
  `FrameStats::from_histogram(&counts)` turns a 1024-bin histogram of PQ signal into the frame's peak (the light below
  which 99.99 % of the counted pixels lie, at the upper edge of its bin) and its mean signal, or `None` when empty.
  `PeakTracker` starts from the static peak, jumps at a downward cut, takes an upward cut only when the next frame
  confirms it (a single flash moves nothing), eases within a scene by media time (rise 0.2 s, fall 1.0 s) and raises
  `generation()` on every `reset`. The constants are named [Call]s, tuned at the owner's visual check.

## Invariants
- A caller that shows the texture of a `StagedPicture` in Slint must not free it at once: Skia uses textures behind wgpu's
  back, its image holds no reference and its command buffers go to the raw queue. Keep a texture that is no longer shown
  until the start of the next frame, and then give it to `Queue::on_submitted_work_done`, which may drop it or send it
  to be dropped (next but one); Slint submits an encoder of its
  own through wgpu after Skia's work of a frame, so that callback also covers Skia's work before it. Not in
  `AfterRendering`, which comes before the frame is submitted. Read on 2026-12-29 in `i-slint-renderer-skia` 1.19.1
  (`wgpu_30_surface.rs`, `wgpu_30_surface/vulkan.rs`, `lib.rs`) for the
  [plan](../../docs/superpowers/plans/2026-12-29-phase1-step11-6-artwork-service.md), D13. `koma-app` does this in the
  hook of its artwork service.
- An element that keeps an old source and is never drawn again does no harm when its texture is gone, although Skia's
  image stays in Slint's cache (V-124, confirmed 2027-01-02 on a Radeon 780M and on lavapipe with Vulkan's validation
  layer: `perf --check` of `koma-app` retired every texture of a covered page, went back to it and drew it again, and
  the layer reported nothing about destroyed or freed images; not run on an NVIDIA card).
- Freeing is what costs the UI thread in an upload: each picture has a texture, a view and a buffer of its own, and
  `Queue::submit` frees what nothing else holds. So a caller keeps the upload buffers that `record` gives back and the
  textures that are retired, and lets `Queue::on_submitted_work_done` send both to another thread, which drops them.
  Dropping a buffer at once is correct, only slower: wgpu keeps it alive until the copy is done. Measured on 2026-12-29:
  posters and list rows 16 % to 36 % less at p99 on both graphics cards. A single backdrop gains nothing, and on an
  idle RTX 4060 its median frame doubled (1.07 to 2.26 ms)
  ([performance](../../docs/testing/performance.md#freeing-on-another-thread)).
- `StagedPicture::new` panics when the device is out of memory, through wgpu's default error handler; it is called on
  a worker, which catches it.
- **[Verify]** A frame of the artwork service (at most 4 MiB and 16 pictures) takes at most 0.5 ms (p99) on the UI
  thread. Measured on 2026-12-29, with the freeing on another thread
  ([performance](../../docs/testing/performance.md#freeing-on-another-thread)):
  met on an idle Radeon 780M (posters, list rows and a 1920 x 1080 backdrop, 0.37 to 0.42 ms), not with 4K copies in the
  same frame and not on an RTX 4060. Real frames of the program took 0.17 to 0.37 ms at p99 on the 780M (2027-01-01,
  [performance](../../docs/testing/performance.md#step-11-pull-request-9-frame-times-with-real-cards-2027-01-01)), with
  far fewer pictures than a full frame. On 2027-01-02 they took 0.14 to 0.51 ms by run on the 780M, and on an RTX 4060
  0.13 to 3.31 ms, over 0.5 ms in 6 of 45 scene runs through one or two frames each
  ([performance](../../docs/testing/performance.md#step-11-after-pull-request-9b-the-built-in-panel-windowed-and-full-screen-2027-01-02)).
  Open until full frames and backdrops are measured in the program (V-125).
- The guesses (step 5 design, section 5.2), where high definition means at least 1280 samples wide or more than 576 rows
  high: matrix BT.2020 with BT.2020 primaries, else BT.709 in high definition and BT.601 below it; primaries BT.709 in high
  definition, else BT.601 PAL at 576 rows, BT.601 NTSC at 480 or 486 rows, and BT.709 otherwise; transfer BT.1886; range
  limited; chroma left in 4:2:0 and 4:2:2. Matrices Koma does not apply (`Identity`, `ICtCp`, `Other`) get the guess for the size,
  BT.2020 constant luminance gets the non-constant matrix, and `Other` primaries and transfers get the unstated guess.
- The tone curve passes values up to the knee unchanged, then compresses with a rational shoulder on the largest channel in
  PQ space: monotonic, slope 1 at the knee, the source peak exactly at 1.0, the same factor on every channel so hue is kept.
  BT.2390's Hermite spline overshoots with a knee this close to the SDR peak (2026-12-13). A source peak at or below
  `SDR_PEAK_NITS` is only scaled. HLG always uses a 1000 cd/m² curve matching `hlg_to_display`'s 1000 cd/m² OOTF.
- The crate does not log. A caller that reports a guess compares `Resolved` with the stream's description.
- Siting is 0 in every direction the format does not subsample: 4:4:4 is always centred, 4:2:2 always vertically.
- Every row of every gamut matrix sums to 1, so white stays white. The matrices are constants; the tests derive them again from
  the chromaticities of ITU-T H.273 and compare to 1e-12.
- `layout::letterbox` uses `u128` arithmetic so no `u32` input overflows, and every returned `Rect` satisfies
  `width >= 1`, `height >= 1`, `x + width <= target.0` and `y + height <= target.1`.
- `SourceFrame::check` rejects unsupported formats first, then zero width or height (as `PlaneMismatch { plane: 0 }`),
  then any plane whose stride is below one row of samples or whose slice ends before `(rows - 1) * stride + row_bytes`
  using checked arithmetic. `RenderError` messages carry no user data ([ADR-0028](../../docs/adr/0028-diagnostics-without-telemetry.md)).
- GPU planes (`R8Uint`/`R16Uint`, `R8Unorm`/`Rg8Unorm`, `R16Unorm`/`Rg16Unorm`), linear `Rgba16Float` intermediates
  (sized to the visible crop `(crop.width, crop.height)`), bind groups, and the hardware surface `ImportCache` (evicting
  all entries from prior `pool_id`s on pool change) are pooled with zero per-frame heap allocation in steady state.
- Visible cropping clamps chroma interpolation strictly to `[crop.left >> sx ..= (crop.left + crop.width - 1) >> sx]`
  and `[crop.top >> sy ..= (crop.top + crop.height - 1) >> sy]` so coded alignment padding (for example rows `1080..1088`
  on 1080p surfaces) and cropped margins never bleed into visible edges. `P010` `R16Unorm`/`Rg16Unorm` texels scale by
  `65535.0 / 64.0` to recover exact 10-bit code values `[0, 1023]`.
- Each draw writes its changing uniforms with `StagingBelt::write_buffer` and ends with
  `finish_and_recall_on_submit(encoder)` (`wgpu-30.0.2/src/util/belt.rs:136,295`, checked 2026-12-19); the chunks return
  only when the encoder is submitted, so a caller that drops an encoder after a successful draw costs one chunk allocation.
  A caller that drops the encoder after a draw that remade the ambient copy leaves the copy marked current, so it is not
  remade until the next upload or new frame.
  `draw_gpu` writes the whole convert block through the belt on its own render encoder instead of `queue.write_buffer`.
- `Staging` allocates its ring buffers once when the stream shape is known (`MAP_WRITE | COPY_SRC`, 256-byte row alignment,
  512-byte inter-plane offset alignment for DX12); `Staging::write` refuses writes with `RenderError::StagingFull` when all
  slots are checked out, and dropping an unsubmitted `Slot` re-maps and returns it to the ring.
- `Staging` and `SubtitleStaging` share the buffers' life cycle (`pool.rs`): filled while mapped, unmapped, then returned by
  `map_buffer_on_submit` or on drop. An encoder that is dropped with a copy recorded, as a failed
  `draw_gpu` does, returns the buffer too. A buffer that cannot be mapped, because the device is lost, is dropped and
  `write` returns `StagingFull`; it does not panic.
- `SubtitleStaging` makes its buffers for the first image, a power of two of at least 1 MiB but at most the whole canvas
  (or exactly the box, when the device allows no more), and makes a larger ring for a box that does not fit. Otherwise
  `write` allocates no buffer.
- `#![deny(unsafe_code)]` at crate root with `#[allow(unsafe_code)]` solely on `interop` for `wgpu-hal`/Vulkan setup
  and zero-copy import ([ADR-0019](../../docs/adr/0019-workspace-and-crate-boundaries.md),
  [ADR-0049](../../docs/adr/0049-unforgeable-hardware-tokens-in-core.md)); all policy decisions live in pure
  `device_select.rs`. Depends on `koma-core`, `wgpu = "=30.0.2"` (primary desktop backends + WGSL only), `thiserror`,
  and `ash` + `libc` on Linux only.
- In `wgpu 30.0.2`, `CommandEncoder::as_hal_mut` marks an encoder `EncodingApi::Raw` and cannot share an encoder with
  `begin_render_pass` (`wgpu-core-30.0.2/src/command/mod.rs:1141`, checked 2026-12-16). `draw_gpu` therefore records raw
  Vulkan acquire/release barriers in dedicated encoders and submits `[acquire_cb, render_cb(, release_cb)]` in one atomic
  `queue.submit` (inside `VulkanSurface::with_locked` for Vulkan Video so `AVVkFrame`'s timeline semaphore signal is
  never committed without being submitted).
- In `wgpu-hal 30.0.2`, `vulkan::Device::texture_from_raw` only skips `vkDestroyImage` when `drop_callback` is `Some(...)`;
  `TextureMemory::External` alone only skips `vkFreeMemory` (`wgpu-hal-30.0.2/src/vulkan/device.rs:290-295, 1232-1235`,
  checked 2026-12-16). Vulkan Video import therefore passes both `Some(Box::new(|| {}))` and `TextureMemory::External` so
  FFmpeg's frame pool retains ownership of every `VkImage`.
- **[Verify]** naga 30.0.2 decorates every array type with `ArrayStride`, also a `var<workgroup>` array
  (`naga-30.0.2/src/back/spv/writer.rs:2224-2226`, checked 2026-12-19), so `VK_LAYER_KHRONOS_validation` reports
  `VUID-StandaloneSpirv-None-10684` for both convert shaders (their workgroup histogram). No WGSL form avoids it: nested
  arrays and structs get explicit layout decorations too. Both drivers (RADV, NVIDIA) run the shaders and the counts match
  the reference exactly. The message should go when naga stops decorating workgroup arrays
  ([gfx-rs/wgpu#7696](https://github.com/gfx-rs/wgpu/issues/7696), open on 2026-12-19); re-check on every wgpu or naga
  upgrade (V-90 in the [verify register](../../docs/verify-register.md)).
- FFmpeg 9.1's Vulkan hwcontext picks its compute/transfer queue from the **first** entry of
  `AVVulkanDeviceContext.qf` with the matching flag and its decode queue from the first matching video-decode entry
  (`libavutil/vulkan.c:320-330`, `libavutil/hwcontext_vulkan.c:2150-2151`, checked 2026-12-16), while
  `wgpu-hal 30.0.2` always creates its queue from family 0 (`wgpu-hal-30.0.2/src/vulkan/adapter.rs:3006-3011`). Sharing
  that `VkQueue` between wgpu and FFmpeg without a common lock hung or crashed the NVIDIA driver, so
  `select_vulkan_queues` orders a separate non-wgpu compute family first (with the optional transfer bit
  synthesized when Vulkan omits it so FFmpeg's transfer lookup cannot fall back to family 0), a non-wgpu
  video-decode family next, and `graphics_family` last as a sharing-only entry with `flags` and `video_ops` cleared
  (the entry keeps FFmpeg's frames context sharing images concurrently with wgpu but can never match a submission
  lookup). Vulkan Video is selected only when a separate compute family and a non-wgpu decode family are available.
- `PeakTracker::peak()` lies, for finite stats, in `SDR_PEAK_NITS ..= 10_000.0` cd/m², and its easing depends only on the media time
  passed to `update`, never on the number of calls.
- The crate-private `readback::Ring` (the slot states of the histogram readback ring: free, in flight, ready, taken)
  allocates nothing, hands ready slots back oldest first, frees failed and abandoned slots, and ignores a late or
  duplicate outcome.
- The histogram readback (crate-private `stats`) never waits and allocates nothing in Koma's code: a counted draw clears
  the histogram, dispatches the convert pass, copies the 4 KiB into a free ring slot and requests the mapping with
  `CommandEncoder::map_buffer_on_submit` (`wgpu-30.0.2/src/api/command_buffer_actions.rs:103`, checked 2026-12-19; wgpu
  boxes the callback). The callback stores the slot's outcome in an `AtomicU8` (`Pending` 0, `Mapped` 1, `Failed` 2,
  `Abandoned` 3) through a guard that stores `Abandoned` when the callback is dropped unrun, so an encoder dropped without
  submitting frees its slot. Each draw starts with `Device::poll(PollType::Poll)`, moves the outcomes into the ring, and
  applies every mapped histogram oldest first. When all three slots are busy the frame is not counted, and its media time
  is added to the next counted frame's `elapsed`.
- The tracker resets to the stream's static peak, raising its generation so histograms still in flight are dropped, when
  the transfer, static peak or frame size differs from the last uploaded frame's, on `output.frame.discontinuity`, and
  when `dynamic_peak` is switched on.
- The Linux import's acquire barriers and the DMA-BUF release barrier use `vk::PipelineStageFlags::COMPUTE_SHADER`, and
  every convert bind group entry is visible to `ShaderStages::COMPUTE`, because the convert pass reads the decoded
  images from a compute shader.
- Ambient copy (step 5 design, section 7.5): every pixel of the visible crop belongs to exactly one cell,
  `(x · 48 / width, y · 24 / height)` in integers, so a crop that is not a multiple of 48 × 24 needs no area weights; each
  texel of the copy is the exact average of its cells' tone-mapped linear light within 2^-16 (fixed-point sums at
  2^16 units per unit of light) plus one `Rgba16Float` step. For crops of at least 768 × 384 (every cell at least 16
  pixels each way, `ambient::sums_in_convert`) each convert invocation sums its pixels privately per cell and flushes
  them into `u32` workgroup atomics for R, G, B and a count only when its cell changes (and once after its loop), over
  the at most 5 × 5 cells its 64 × 64 tile overlaps; each workgroup writes one `vec4<u32>` per tile and overlapped cell
  (a 64 × 64 tile of light up to 1 sums to at most 2^28). This per-lane sum replaced a contended workgroup atomic add
  per pixel on 2026-12-20: on the AMD 780M at 4K the glow cost fell from about 1.1-1.4 ms to about 0.23-0.25 ms at
  p99 (synthetic frame). Cells are found once per column and once per row, never per pixel. The ambient sum pass (one invocation per cell)
  adds the partial sums of the tiles overlapping its cell as whole units and 2^-16 steps in separate `u32`s, so no sum
  overflows at any texture size; smaller crops are read from the converted picture by the same pass, and a cell with no
  pixel of its own (crops below 48 × 24) takes the pixel at its centre. Workgroup memory of the convert shaders is
  4 KiB of histogram plus 400 bytes of cell sums (4496 bytes, within wgpu's default 16 KiB). Every shader loop has a
  constant bound and every workgroup and storage index is clamped into its array.
- The glow is drawn only in the bars, by bilinear's single pass and bicubic's vertical pass; with the level at 0 (or
  NaN) the bars are black, the picture is the same as with the glow on, the convert pass sums nothing and the ambient sum
  pass does not run.

- Subtitles (step 6 design, section 6.6): the pass runs after the scale pass and before the output and glass passes, so
  both see the text. It draws into the `Rgba16Float` scaled picture with fixed-function premultiplied blending in linear
  light, 1.0 being SDR white: the four canvas texels around `(t + 0.5) · canvas / target - 0.5`, clamped to the edge, are
  mixed as stored (premultiplied and encoded), the colour is un-premultiplied, sRGB-decoded and multiplied by the alpha
  again, and alpha 0 gives nothing. At the canvas's own size each pixel reads exactly its texel; a canvas of another size
  is stretched over the whole target. The pass is scissored to the pixels that can read the content box. Before the first
  frame nothing is drawn. The texture and its bind group are made together and replaced only when the canvas size
  changes, and a draw with unchanged subtitles uploads nothing. Only the content box and two pixels around it are written: the
  pass reads at most one pixel beyond the content, the second covers the rounding of the shader's `f32` arithmetic, and
  the rest of the texture may hold what earlier subtitles left.
- Glass backdrop (step 5 design, section 7.6): each quarter-size texel is the average of the 4 × 4 target pixels under
  it in linear light, where pixels past the last row or column are read as that row or column (`textureLoad` with
  clamped coordinates), then sRGB-encoded; the blur works on these encoded values, as Slint's Skia `backdrop-blur` does
  on an 8-bit `UNORM` surface (V-88). The crate-private `blur::kernel(sigma)` normalises the Gaussian out to
  `ceil(3 σ)` texels with σ clamped to 0 to 24 (NaN as 0) and folds each one-side pair `(a, a + 1)` into one bilinear
  fetch at `a + w[a + 1] / (w[a] + w[a + 1])` with the pair's summed weight, so the sampler's linear interpolation gives
  back both weights (exact to 1e-12 in `f64`); the centre is read with `textureLoad`. At most `MAX_STORED_TAPS` = 37
  entries (the centre and 36 pairs for σ = 24, 73 fetches per pass), so the uniform buffer is made once and the shader
  loop has the constant bound 37 with the tap count clamped to it. The sampler is bilinear with `ClampToEdge`, which
  equals clamping each tap's index to the edge texel. The two quarter-size intermediates and their bind groups belong
  to the target-size textures: made by the first glass draw at a target key and dropped with them, so steady state
  allocates nothing. Glass leaves the picture byte for byte unchanged.

## Upload measurement (2026-12-14)
Measured with `cargo run --release -p koma-render --example measure` (600 frames after 30 warm-up frames, synthetic 3840 × 2160
10-bit 4:2:0 HDR10 PQ into 2560 × 1600 `Rgba8Unorm`, mains power; full table in [performance.md](../../docs/testing/performance.md#gpu-render-passes-and-4k-upload-2026-12-14)):

- Direct `Renderer::upload` on AMD Radeon 780M (`DRI_PRIME=0`) took **1.95 ms p50 / 4.26 ms p99** (UI total 4.48 ms p99), above
  the 1 ms upload threshold (step 5 design §5.5), and **2.27 ms p50 / 3.90 ms p99** on NVIDIA RTX 4060 (`DRI_PRIME=1`).
- **Outcome:** uploads move to the video thread via `Staging` + `Renderer::upload_staged`. With a 6-slot ring, UI-thread wall
  time (`upload_staged + draw + submit`) drops to **0.28 ms p50 / 0.66 ms p99** on AMD 780M and **0.13 ms p50 / 0.49 ms p99**
  on NVIDIA RTX 4060 (well within the 2 ms UI-thread budget).

## How to test
- `cargo test -p koma-render`: runs all pure unit tests (`ambient`, `colour`, `transfer`, `tonemap`, `peak`, `readback`, `layout`, `frame`, `uniforms`,
  `device_select`) and the GPU reference tests (`artwork`, `renderer`, `staging`, `stats`, `subtitles`, `interop`) on the one
  device `open_device()` opens (a hardware adapter first, else lavapipe or WARP; fails if none exists, per [ADR-0045](../../docs/adr/0045-gpu-code-tested-against-a-reference.md)).
- GPU tests share one device, `testing::shared_gpu()`, and must not open a second one. Opening another Vulkan instance
  while other threads use the first races in the Vulkan loader and can end the test process with `SIGSEGV`: one thread was
  in `vkEnumeratePhysicalDevices` unloading a driver (`dlclose`) while another crashed inside `libvulkan` in
  `create_pipeline_layout` (2026-12-23; source: `gdb` backtraces with loader 1.4.341.0 and Mesa 26.2.4 in a CI-like
  setup without `/dev/dri`; 9 of 51 runs crashed with two instances, none of 150 with one). The
  `koma-player` tests share one device too, `test_media::shared_gpu()`.
- GPU tests compare read-back output against the `f64` CPU reference in `testing.rs`: 75 % EBU colour bars across every matrix,
  range, bit depth and subsampling; semi-planar `NV12` and `P010` bars, HDR10 PQ / HLG ramps, siting impulses,
  `192 × 120`-in-`192 × 128` toxic magenta padding, and offset crops; chroma siting impulses; odd 199 × 135 and 1 × 1
  frames; mid-stream resizes and pool reuse; `PixelFormat::Other` and `PlaneMismatch` black clears; 64-step transfer ramps
  (`Bt1886`, `Srgb`, `Linear`, `Pq` at 100/1000/4000 cd/m², `Hlg`); BT.2020 soft-clipped primaries and DCI-P3 white; zone-plate
  scaling (1.5× up, 0.6× down, bilinear and Catmull-Rom); 480 × 270 into 640 × 400 letterboxing and anamorphic SAR; 10-bit
  anti-banding ramps; the ambient copy against the `f64` box average (776 × 392 and 1000 × 420 summed in the convert
  pass, 700 × 300 and 40 × 20 read directly, and a `P010` crop), the glow in the bars against `ambient::glow` of the
  B-spline-enlarged reference for both scalers, black bars and a picture unchanged by the glow when it is off, and the glow switched
  on while paused; the convert pass histogram (exactly the reference counts for planar and offset-crop `P010` frames,
  with every test signal at least a quarter bin from a bin edge), the tracker fed through the readback ring (cuts,
  flashes, discontinuities, stream changes, a paused frame, a full ring and dropped encoders); pass timestamps;
  `open_device()` rendering and `draw_gpu` validation errors; and `Staging` ring capacity,
  drop reclaim, and byte-for-byte parity with direct uploads; the glass kernel (weights sum to 1, folding reproduces the
  unfolded convolution of an impulse and of a varied signal near both edges to 1e-12, the clamp at σ = 24), `glass_size`
  and the glass texture checks, and on the GPU the glass against `testing::reference_glass` computed from the GPU's own
  scaled picture (odd target sizes with bars, σ from 0.75 to above the clamp, every channel within one code plus the
  slack of the sampler's 8-bit sub-texel precision, and the dither spreading a flat picture over two codes), opaque
  black glass with no frame, refused glass textures of the wrong size, format or usage that leave the picture, the
  glass texture and the readback ring untouched (and `draw_gpu` keeping the uploaded frame), and the picture unchanged
  by glass; the subtitle upload box, the pass's scissor box against a brute-force search, the shader's `f32` taps staying
  inside the uploaded box, the subtitle ring (growth, a full ring, buffers coming back, also from a dropped encoder,
  unmapped buffers, refused images), and on the GPU the picture with subtitles, uploaded directly and staged, against `testing::reference_with_subtitles` (same size, stretched,
  shrunk, small boxes after large ones, corners), the last subtitles given being the ones drawn, the picture
  unchanged once they are cleared, and the glass made from the subtitled picture.
- Tests on the shared device take their renderer from `testing::renderer()`, which compiles the pipelines once per test
  process and gives every renderer buffers, textures and state of its own (`Renderer::with_pipelines`); the
  `open_device` test keeps `Renderer::new`, so the public constructor stays tested. On lavapipe with four cores this
  took the suite from 12.5 s to 2.4 s without Mesa's shader cache and from 1.6 s to 0.8 s with a warm one; on an AMD
  780M from 0.59 s to 0.52 s (2026-12-23, medians of six runs of the test binary).
- GPU test pictures are kept small (2026-12-20): CI runs these tests on CPU rasterisers (WARP on Windows, lavapipe on
  Linux) and every mutant re-runs them, so each case uses the fewest pixels that still reach its code path (partial
  convert tiles, both ambient sum paths, bars on both axes, odd sizes); no code path depends on 4K sizes.
- `DRI_PRIME=0 cargo run --release -p koma-render --example measure` (AMD) and `DRI_PRIME=1 ...` (NVIDIA) measure 4K upload and
  per-pass GPU timings (all twelve timestamps, plus convert + scale) for planar PQ and SDR frames, semi-planar NV12 SDR and
  P010 SDR/PQ frames with and without ambient glow, and a PQ frame with glow and glass. `... --example measure <case> [bicubic|bilinear]`,
  with `<case>` one of `pq-counting`, `pq`, `sdr`, `pq-glow-glass`, `sdr-glow`, `semi-sdr`, `semi-sdr-glow`, `semi-pq`,
  `semi-pq-glow`, `semi10-sdr`, `semi10-sdr-glow` or `sub`, runs one case alone, so that every case starts from the same
  GPU clock state; compare cases this way ([performance](../../docs/testing/performance.md)). `sub` is the `pq` case with
  a full-width box as high as two lines of text on a 2560 × 1600 subtitle canvas; it also prints the UI-thread time of
  `set_subtitles` for that box and for a full 3840 × 2160 canvas, and for both boxes the UI-thread time to set, draw and
  submit, directly and staged, with the time to fill the staging buffer. `... --example measure art` times what the UI
  thread does in one frame for its pictures (posters, list rows, one backdrop): recording the copies, retiring the
  textures of earlier frames and submitting, which also frees what the GPU is done with. It runs 60 frames a second, alone
  and with 4K texture copies (whose submit is timed apart too), waits for the GPU only when three frames are open, and
  times each case twice: with what the GPU is done with freed on the frame's thread and on another one. A thread stages
  the pictures of the frames and two more stage with a pause of 15 ms, as long as decoding; it times staging each. Slint's own work for new
  textures is not in it.
