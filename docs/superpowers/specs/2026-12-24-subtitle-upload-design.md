# Subtitle upload off the UI thread: design

Status: accepted under the owner's delegation, 2026-12-24. Both pull requests of [section 10](#10-pull-requests) are
built, and the budget is met in the viewer with synthetic clips ([results](../../testing/performance.md#staged-subtitle-upload-in-the-viewer-2026-12-24)). **[Call]** marks a judgement call,
**[Verify]** an unchecked assumption with a row in the [register](../../verify-register.md). Problem:
[deferred findings](../../progress.md#deferred-findings), [measurements of step 6d](../../testing/performance.md#step-6d-subtitle-pass-and-upload-2026-12-22).
It changes [step 6 design, section 6.6](2026-12-20-koma-subs-step6-design.md#66-koma-render-the-subtitle-pass).

## 1. Answer
The proposed approach (the subtitle thread fills a staging buffer, the frame's encoder copies it) meets the 2 ms budget in a
copy-only benchmark, except on the RTX 4060 with no other GPU load (2.40 ms p99, [section 2](#2-where-the-time-goes)). The time goes into
the **memory copy** inside `Queue::write_texture`, not into composition or allocation. In that benchmark the UI thread's part of a
3072 × 1728 box fell from 2.5 to 0.7 ms p99 (AMD 780M) and from 7.9 to 0.7 ms p99 (RTX 4060) under GPU load. In the real viewer, where
at most about 1.3 ms p99 was expected, the UI thread took at most 1.15 ms p99 (AMD) and 0.72 ms p99 (RTX) in any run (V-112, closed).

## 2. Where the time goes
**From the code.**
- Composition is already off the UI thread: `SubtitleWorker::render` and `show_cue` (koma-player `subtitles/worker.rs`) fill the canvas;
  the UI thread only takes it (`CanvasQueue::take`) and calls `Renderer::set_subtitles`.
- `SubtitleLayer::set` (koma-render `subtitles.rs`) makes one `queue.write_texture` of the box around old and new content.
- wgpu-core 30.0.2 `device/queue.rs:853-1081`: each call creates and maps a new `StagingBuffer`, copies the bytes on the calling thread
  (row by row when the box is narrower than the canvas) and records the GPU copy. The lock `pending_writes` (line 924) is held throughout.

**Measured** 2026-12-24 with a throwaway program (wgpu 30.0.2, Vulkan, release; copies only, no Koma code; 120 changes per case, 60 for the
split, one run; a change every 41 ms; desktop in use). "Load" adds 4K texture copies every 6 ms; the RTX 4060 was then in P0 at PCIe 4.0 x8.
UI-thread time per change in ms, p50 / p99, box 3072 × 1728 (21.2 MB):

| | AMD 780M, load | AMD, no load | RTX 4060, load | RTX, no load |
|---|---|---|---|---|
| Today: `write_texture` | 1.80 / 2.27 | 2.84 / 3.20 | 2.38 / 7.66 | 14.89 / 15.57 |
| Today: whole UI part (with encode and submit) | 1.97 / 2.46 | 3.07 / 3.46 | 2.52 / 7.88 | 15.01 / 16.95 |
| Split: allocate and map | 0.02 / 0.04 | 0.01 / 0.03 | 0.02 / 3.11 | 0.02 / 0.03 |
| Split: copy into new memory | 1.77 / 2.32 | 1.92 / 3.86 | 2.03 / 4.01 | 14.86 / 15.15 |
| Split: copy again into the same memory | 1.49 / 2.19 | 1.69 / 4.06 | 1.91 / 3.33 | 14.80 / 14.92 |
| **Staged: whole UI part** | **0.43 / 0.73** | **0.53 / 0.76** | **0.40 / 0.68** | 1.07 / 2.40 |
| Staged: fill on the other thread | 9.74 / 14.30 | 3.80 / 6.31 | 2.06 / 2.90 | 14.88 / 15.26 |
| GPU copy (paid today as well) | 0.87 / 0.96 | 1.59 / 1.79 | 0.37 / 0.38 | 6.55 / 6.65 |

- **Copy:** nearly all of it. The second copy into the same memory is almost as slow, so page faults on new memory are a small part.
- **Allocation:** 0.02 ms, except on the RTX under load, where a new memory block sometimes costs about 3 ms (p95 2.7 ms at 33 MB). A ring avoids it.
- The time grows with the box: 4.2 MB (1500 × 700) takes 0.86 / 1.09 ms (AMD) and 1.05 / 4.04 ms (RTX) today under load, staged at most 0.57 ms p99.
  A full 4K box is 0.63 / 0.77 ms p99 staged. A two-line cue (1.2 MB, no load) is no dearer staged on AMD (0.58 against 0.72 ms p99); on the RTX
  it is (1.41 against 0.55 ms p99).
- **RTX with little load is far slower** (15 ms today). Probably the card's low power state and slow link: the state was logged only
  under load. The 6d clips were 4K, which would keep the card awake and hide this. It makes the change more useful, and is the one case where staged
  p99 (2.40 ms, single outliers of 8 to 21 ms) is over 2 ms; the worker's own copy may be competing with the submit. Neither was
  proven: the viewer keeps the card awake during playback and does not meet this case (V-113, closed as not reproduced).

## 3. Approach
The same shape as staged video (`Staging`, `Slot`, `Renderer::upload_staged`, step 5 design 5.5):
1. The worker composes into its `SubtitleCanvas` as now. Then it copies the box into a mapped ring buffer, unmaps it and publishes the resulting
   slot with the canvas.
2. The UI thread takes both with the picture they belong to and gives the slot to the renderer, which only stores it.
3. The next draw records `copy_buffer_to_texture` in its own encoder, just before the subtitle pass, and `map_buffer_on_submit` to return the buffer.

It must compose in normal memory: blending reads the destination, and mapped upload memory is slow to read **[Verify]** (V-114).

**Upload only the new content, plus a border of 2 pixels [Call].** Today's box also covers what the texture held, to erase it. The worker cannot
know that, because changes are dropped on seeks and collapses. It is not needed: `touched` already limits the pass to pixels with a tap on the
content, so the shader reads at most 1 pixel beyond it. The second pixel covers `f32` rounding in the shader's `floor`. The canvas is zero outside
its content, so the border is right by itself. Both paths use this, `held` goes away, and moving text uploads less.

**API:**
```rust
// koma-render
pub struct SubtitleStaging { /* device, ring */ }
impl SubtitleStaging {
    pub fn new(device: wgpu::Device) -> Self;                                                  // allocates no buffer
    pub fn write(&mut self, image: &SubtitleImage<'_>) -> Result<SubtitleSlot, RenderError>;   // subtitle thread
}
impl Renderer { pub fn set_subtitles_staged(&mut self, device: &wgpu::Device, slot: SubtitleSlot); }
// koma-player
pub struct Picture<'a> { /* … */ pub staged_subtitles: Option<SubtitleSlot> }   // on the first call that sees it, like `staged`
```
- `write` refuses an image without content: there is nothing to stage, and the caller gives `None` to `set_subtitles`.
- The copy is recorded in `Renderer::scale_and_output`, which `draw` and `draw_gpu` share, so hardware frames need no new entry point.
- The pooled buffer (pool, return on submit, re-map on drop) moves out of `staging.rs` into `pool.rs` and serves for `Slot` and `SubtitleSlot` **[Call]**. No trait.
- Every box is staged, whatever its size **[Call]**: one path and no threshold.

## 4. Ownership and ring lifetime
- The worker owns `Option<SubtitleStaging>`, made from the existing `VideoConfig::staging_device` (the viewer already sets it).
- A buffer goes: pool → worker (fill, unmap) → `CanvasChange` → `Visible` → `Picture` → renderer → encoder → pool, once the GPU is done and a later
  submit or poll runs the callback. A slot dropped anywhere on the way re-maps its buffer and returns it, as `Slot` does.
- **5 buffers [Call]:** 2 waiting (`READY`), 1 being filled, 1 just taken, 1 in flight.
- **Size:** made at the first box, for that box rounded up to a power of two, at least 1 MiB and at most the whole canvas, or exactly the box when that is above the device's `max_buffer_size`; replaced by a larger ring when
  a box does not fit **[Call]**. Old buffers die with their old pool. Ordinary text then needs 5 to 20 MiB; full-frame typesetting needs
  106 MB at 3072 × 1728 and 166 MB at 3840 × 2160, on top of the canvases (up to 133 MB at 4K). No budget covers this memory today.
- Freed when `CanvasQueue::free` is called now (no track selected, film closed). A new canvas size keeps the ring as long as the boxes fit,
  so after the window shrinks the larger buffers stay until then.
- Slots must be dropped after the `CanvasQueue` lock is released: dropping calls into wgpu, and the UI thread only tries that lock.
- `Player::drop` must also wait for the subtitle thread when it has a device, as it does for the video thread (`GpuExit`, called `VideoExit` before; up to 2 s), so that no
  thread touches the device afterwards. A sidecar read that hangs in the system can then delay closing by 2 s instead of 0.1 s.
- No thread but the UI thread submits, so ADR-0025's queue rule holds.

## 5. Failure and fallback
| Case | Result |
|---|---|
| No staging device, ring full, or a buffer above `max_buffer_size` | no slot; the UI thread uploads the canvas directly, as today |
| New renderer, or the slot was already taken | direct upload from the canvas, which still travels with the change |
| A newer slot, direct image or `None` arrives before a draw | the pending slot is dropped, so an old image does not overwrite a newer one |
| A direct upload between a draw that recorded a copy and the submit of its encoder | not allowed: wgpu runs `write_texture` before the encoders of the next submit, so the old image would overwrite the new one. The caller submits first, as the viewer does |
| No active frame, or a draw refused before its passes | the slot stays pending for the next draw |
| `draw_gpu` fails after recording | the texture's content is unknown: the renderer hides the subtitles, and the viewer gives the canvas again at the next draw (only then: `Renderer::has_subtitles`) |
| The caller drops a `draw` encoder unsubmitted, or `draw_gpu` fails after recording | the buffer is mapped again and returns to the ring, as for `upload_staged`; the image has to be given again |
| The device is lost | its buffers cannot be mapped: `write` drops the buffer and returns `StagingFull`, without a panic, also after the ring is remade and for staged video. The UI thread's direct upload then meets the lost device as it does today |

Out of memory while making the ring is wgpu's uncaptured error, as for video staging. Changing that is not part of this.

## 6. What stays on the UI thread
Taking the change, one `copy_buffer_to_texture` record, the subtitle pass, the submit and wgpu's callbacks. Also, once per canvas size, making the
texture and bind group (not measured).

## 7. wgpu 30.0.2 facts checked in the crate sources
- `CommandEncoder::map_buffer_on_submit` exists (`wgpu/src/api/command_buffer_actions.rs:103`); `upload_staged` already uses it.
- `MAP_WRITE | COPY_SRC` with `mapped_at_creation` maps the buffer itself; `unmap` then copies and submits nothing (`wgpu-core/src/resource.rs:979-1075`).
- Rows must be 256-byte aligned for an encoder copy (`COPY_BYTES_PER_ROW_ALIGNMENT`); offset 0 meets DX12's 512 bytes.
- A first partial copy into a new texture clears it first (`handle_dst_texture_init`, `wgpu-core/src/command/transfer.rs`), as `write_texture` does.
- `max_buffer_size` is 256 MiB in the default limits; the largest canvas (16,384²) needs 1 GiB, hence the check in section 5.

## 8. Tests (first, per ADR-0008 and ADR-0045)
**koma-render,** on the shared adapter, small pictures, never skipped:
- Staged pictures match `testing::reference_with_subtitles` (`f64`): same size, stretched, shrunk, odd sizes, content at each canvas edge.
- A large box, then a small one elsewhere, staged and direct, matches the reference of the small one alone. This replaces
  `an_upload_erases_what_the_texture_held`, whose whole-texture comparison no longer holds.
- Property test without a GPU: with the shader's `f32` arithmetic, every tap of every pixel in `touched` lies in the grown box.
- Ring: growth, cap, full, return after submit, return after drop, refused image, buffer limit.
- Order: staged then direct, staged then `None`, two staged, staged without an active frame.

**koma-player:** a change carries a slot when there is a device and none otherwise; a full ring still publishes the canvas; the slot is given once;
`reset`, `clear` and `collapse` return buffers; closing waits for the thread. Use `test_media::shared_gpu()` (ADR-0057).
The hiding after a failed `draw_gpu` needs its decision in a tested method, because `linux_shim.rs` and the viewer's `window.rs` are excluded from coverage.

## 9. Measuring
1. `measure sub`: add the staged cue box and full 4K box, with the UI part (set, draw, submit) and the worker's fill apart. Keep the direct rows.
2. `koma-viewer --measure 8`, `main` against the branch in alternating order, three runs per GPU, one GPU at a time, normal window: the 6d clips (typeset ASS,
   PGS each second, PGS each frame, subtitles off).
3. One light clip (1080p SDR with full-frame ASS) on the RTX 4060, logging power state and link, for the slow case in section 2.
4. Print the number of staged and direct uploads and the longest UI frame; the p99 hides a one-second change.

**Accept when** UI p99 is at most 2 ms for both clips that missed it, on both GPUs; direct uploads are under 1 % of changes after the first second **[Call]**;
"subtitles off" and the GPU figures are unchanged within noise. The light clip is reported, not a gate **[Call]**.

**Outcome (2026-12-24):** met: UI p99 at most 1.15 ms, no direct upload at all, "subtitles off" unchanged; the GPU figures are not all
within noise: the scale pass, which the copy follows, takes 0.15 ms longer at p50 with the light clip on the AMD 780M and 0.04 ms longer with the typeset clip on
the RTX 4060, and the GPU sum's p99 rose by up to 0.33 ms. "Main" was the branch with the ring switched off, so that both builds have the new counters.

## 10. Pull requests
1. **koma-render** (built, branch `perf/render-subtitle-staging`): pooled buffer, `SubtitleStaging`, `set_subtitles_staged`, the 2-pixel border, `measure`, README. 67 mutants (30 to 40 were estimated).
2. **koma-player and koma-viewer** (built, branch `perf/player-subtitle-staging`): the worker's ring, slots in the queue and in `Picture`, the exit wait, viewer wiring and counters, measurements, and docs:
   performance, both READMEs, and the progress finding closed. About 25 to 35 mutants (estimate).

Two because Windows limits `koma-render` changes: each mutant re-runs its GPU tests on WARP (progress; ADR-0056). Count with `cargo mutants --list --in-diff` before pushing.

**No new ADR [Call].** It applies the accepted video staging pattern, adds no dependency, `unsafe` or thread, and keeps ADR-0025's rules. Step 6 design 6.6
is updated with pull request 1.

## 11. Risks
- **The subtitle thread gets the copy.** The typeset script takes 8.3 ms mean and 10 ms p95 at 1920 × 1080; 3072 × 1728 has 2.56 times the pixels, so perhaps 21 and
  26 ms if it scales with them. Measured with the fill: 25 to 30 ms mean and up to 36 ms p95, with one change of about 1,510 over 41.7 ms (V-115, closed). That is the steady state:
  of the first 5 changes of each run, 24 of 60 took over 41.7 ms (see performance). With a fill of up to 20 ms, as in the benchmark, heavy scenes can pass 41.7 ms. Subtitles are then late, not the video. Measure render
  and fill together. If it matters, upload several smaller boxes instead of one.
- **AMD fill under load** was up to about 5 times slower than today's copy on the UI thread; the synthetic load may exaggerate this.
- **Memory:** see section 4. If it is too much, stop sending canvases that have a slot, at the cost of a redraw for a new renderer.
- Windows and macOS are not measured.
- **Not solved:** composing a full-frame bitmap takes about 98 ms at 4K on the subtitle thread. That needs scaling on the GPU, as its own change.

## 12. Alternatives rejected
- **`write_texture` from the subtitle thread:** holds `pending_writes` during the copy, so the UI's submit waits; and it changes the texture before its picture is due.
- **Reusing one allocation on the UI thread:** saves only the allocation; the copy stays.
- **Only smaller or several boxes:** helps typical scripts, not a full-frame bitmap or one large sign.
- **Composing straight into the mapped buffer:** see section 3.
