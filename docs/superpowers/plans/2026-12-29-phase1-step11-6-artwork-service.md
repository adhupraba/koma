# Phase 1 Step 11, Pull Request 6: Artwork Service, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task by task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A page says which pictures its visible cards need. Two worker threads read them from the picture store, decode and scale them and put them into upload memory. The UI thread only records copies in the rendering notifier, at most 4 MiB and 16 pictures per frame (8 MiB and 64 until the measurements of Task 5), and keeps the textures within 256 MiB. Pictures of cards that were scrolled away are not loaded.

**Architecture:** The decisions are plain state in `koma-artwork`: sizes, `PictureQueue` (what is asked, loading, ready) and `PictureCache` (what is on the GPU). `koma-render` gets `StagedPicture`, one mapped buffer with its texture. `koma-app` gets the threads and the object the UI thread talks to, generic over the staged and the shown picture so that it is tested without a GPU. `window.rs` and `gpu.rs` only connect them.

**Tech Stack:** Rust 1.95 (edition 2024), std threads, `Mutex` and `Condvar`, `image` 0.25.10, `wgpu` 30.0.2, Slint 1.19.1. No new third-party dependency.

**Spec:** [step 11 design](../specs/2026-12-28-step11-app-integration-design.md) sections 4.1 to 4.4, 4.6, 5 and 6; [ADR-0025](../../adr/0025-video-and-ui-composition.md), [ADR-0026](../../adr/0026-security-model.md), [ADR-0031](../../adr/0031-concurrency-and-lifecycle.md), [ADR-0066](../../adr/0066-named-threads-instead-of-tokio.md), [ADR-0071](../../adr/0071-details-and-pictures-kept-for-180-days.md), [design doc](../specs/2026-12-01-koma-design.md) section 8.4, [performance budgets](../../testing/performance.md).

**Branches:** two pull requests. **6a** (Tasks 1 to 5: `koma-artwork` and `koma-render`), branch `feat/artwork-queue-step11`, from `main` after 5a is merged. **6b** (Tasks 6 to 10: `koma-app`, documents), branch `feat/artwork-service-step11`, from `main` after 6a. Neither needs 5b or 5c.

## Scope

| In | Left out, and where it goes |
|---|---|
| Sizes that match the cards, scaling, queue, texture budget | Cards that show the pictures, the placeholder colour, the fade: pull request 8 |
| Upload memory, copies in the notifier, when a texture may be freed | Frame times with real cards: pull request 9 |
| Threads, stale requests, shutdown | The job that fetches a missing picture: `JobTarget::Enrich` comes with 5c, the job thread with pull request 7. This plan ends at a callback that names the item |
| Opening the picture store in the program | `sweep` and `queue_old_details`: pull request 7, the first time five minutes after the start. "Clear cache": pull request 20 |

After 6b nothing on the screen changes, because no page asks for a picture yet.

## Global Constraints
- `#![forbid(unsafe_code)]` in every new module. No `unwrap`, `expect` or `panic!` outside tests. Coverage 100 %. `koma-render` tests run on a real adapter and are never skipped.
- The UI thread does no file access, no decoding, no waiting for a worker except the join at shutdown. It holds the lock of the service only for list work.
- Only the UI thread submits to the queue ([ADR-0025](../../adr/0025-video-and-ui-composition.md)). Workers create buffers and textures and fill mapped memory.
- Bounds are fixed constants, not settings: 2 threads, 16 MiB ready to upload, 4 MiB and 16 pictures copied per frame (8 MiB and 64 until Task 5 measured them), 256 MiB of textures.
- No log line holds a title, a path, an address or a picture key.
- **Test data must not agree by accident.** Ask in an order that is neither the order of the keys nor of the sizes. Give pictures different byte counts. Let the order of use differ from the order of insertion. Use ids that differ only in the size. Use pictures with a different colour in each corner, so that a swapped axis or channel fails.
- **A test ends by itself when the code is broken.** Threads are never joined without a limit and channels are read with `recv_timeout`: a mutant that makes a worker wait for ever would otherwise time out, and a timeout fails the mutation gate. No test sleeps to order two threads; it uses channels as gates.
- At most 250 mutants per pull request, and at most 35 of them in `koma-render` (its Windows shards are slow, see [progress](../../progress.md)).
- Documents say what was measured, on which machine and with which data, and nothing more. New markers **[Verify]** get the next free number of the [register](../../verify-register.md) when they are written (V-122 was the last one on 2026-12-29; 5b may take some).
- Commits follow `AGENTS.md` section 6.

## Decisions
All are **[Call]**.

| # | Decision | Reason |
|---|---|---|
| D1 | Two pull requests, 6a and 6b. | My count is about 240 mutants, and 5a had more than twice its estimate, so one pull request would pass 250. `koma-app` also links FFmpeg, libass and SQLite for each mutant, so it is better alone. |
| D2 | `PictureQueue` and `PictureCache` live in `koma-artwork`. The design (4.1) puts queues into `koma-app`. | They are state without threads, so their mutants need not link FFmpeg. The design gives the same reason for the view-models. The threads stay in `koma-app`. |
| D3 | The boxes of `SizeBucket` become the sizes on the screen: `Row` 48 × 72, `Candidate` 72 × 108, `Profile` 72 × 72, `UpNext` 150 × 84, `Shelf` 150 × 225, `Grid` 168 × 252, `Still` 320 × 180, `OneSheet` 380 × 570 (was `Hero`), `Backdrop` 1920 × 1080. A test compares them with `size.slint` where a token exists. `Candidate` (Fix match) and `UpNext` come from the mock-up (`app.css:393, 474`). | Skia filters without mipmaps, so the design doc (8.4) and [slint-mapping](../../design/slint-mapping.md) ask for the size on the screen. Today `Grid` is 260 × 390 (`decode.rs:37-47`). At scale 1.33 a grid poster takes 717 KB instead of 300 KB. |
| D4 | Episode cards (240 × 135) and shelf tiles (172 × 91) use `Still`; the one-sheet of narrow windows (300 × 450) uses `OneSheet`. Genre signs (330 × 130) use `Still` too and are drawn 3 % larger than the picture, which is accepted. | Each is drawn at more than half the size of its picture, where linear filtering still reads every pixel. More sizes would load the same picture again. |
| D5 | A picture to show is first cropped in the middle to the shape of its box, always, and then scaled down if it is still larger than the box. `decode_to` enlarges nothing. The placeholder and the page colour are still made from the **whole** picture, scaled to fit into 200 × 300 as in 5a. | The cards use `image-fit: cover`, which crops in the middle too, so nothing visible is lost and a picture never has more bytes than its box. "Fit inside" would make a landscape `folder.jpg` of 800 × 450 336 × 189 for a grid poster at scale 2, enlarged 2.7 times on the screen; cropped first it is 300 × 450, enlarged 1.1 times. Cropping before scaling also keeps the intermediate picture small. A `BlurHash` and a colour of the middle 37.5 % of a backdrop would be wrong, and both go into the database. |
| D6 | `PictureId` is the key of the store and the size in physical pixels. | The same picture at the same size is one texture for all pages. A new scale factor gives new ids by itself; the old textures leave the cache as unused ones. |
| D7 | A page always sends its complete list of wanted pictures, in the order in which they matter. A new list replaces the old one. The queue gets only those that are neither on the GPU nor set aside (D9). | [ADR-0066](../../adr/0066-named-threads-instead-of-tokio.md) asks for a slot with the latest request. No message can be lost or pile up, and scrolled-away pictures drop out without a cancel message. |
| D8 | Several pages can want pictures at once, by page number; the highest number is loaded first. An empty list means the page is gone. | While a page fades out, both are visible. Without the older list its textures could be evicted during the fade. |
| D9 | `PictureCache` replaces `TextureBudget`. It holds the values, evicts what was used longest ago and never what a page wants. If wanted pictures alone fill the budget, a new one is refused. The service sets it aside, and also one whose upload failed, and asks for it again as soon as a picture leaves the wanted set. | `TextureBudget` holds only names and evicts whatever is oldest, also a visible picture (`budget.rs:81`). It would be loaded again and evict the next one, without end. Trying again only when room can have been made ends that, and no visible card keeps its placeholder for good because of the budget. Nothing outside the crate uses `TextureBudget`. |
| D10 | Each picture gets its own upload buffer. No ring. | The rings of `koma-render` have buffers of one size for one stream. Pictures have many sizes, and a buffer of a ring returns only at a later submit or poll, so workers would stop when no frame is drawn. The cost of creating a buffer falls on the worker. |
| D11 | Workers start no new picture while 16 MiB or more are ready. | Four frames of upload. It also stops them while the window is minimised and draws nothing. Up to two pictures in progress come on top. |
| D12 | A frame takes at most 8 MiB **and** at most 64 pictures, but at least one picture, also a larger one. | List rows at scale 1.33 have 24.6 KB: 8 MiB would be 341 of them, each with a texture, a copy and work in the cache. More than 64 pictures on one screen are rare. A backdrop of 1920 × 1080 has 7.9 MiB, but a larger one would otherwise wait for ever. Changed on 2026-12-29 to 4 MiB and 16 after the measurements: the first values took more than 0.5 ms (p99) on both graphics cards. |
| D13 | A texture that leaves the cache is kept until the start of the **next** frame and then given to `Queue::on_submitted_work_done`, whose callback sends it to a worker of the service, which drops it. The upload buffers of a frame are given to it right after their submit; wgpu runs such a callback only in a later submit or poll, so in an idle window the last frame's buffers wait for the next redraw. (Changed on 2026-12-29 after the measurements: freeing was done on the UI thread. Changed again on 2026-12-29 after the review of 6a: the buffers waited for the next frame.) | Skia uses textures behind wgpu's back: its image holds no reference (`vulkan.rs:153-208` of the Skia renderer), and its command buffers go to the raw queue. The extra frame lets Slint replace its cached image of the card first; the callback waits for the GPU. Freeing is what an upload costs the UI thread: on another thread, a frame of posters or list rows took 16 % to 36 % less (p99). |
| D14 | The service uses closures (`load`, `wake`, `missing`, `upload`, `retire`), not traits. | One real implementation each; tests pass their own closures. |
| D15 | A file that is missing or broken is reported to `missing` once for each picture and item. A successful load of the picture forgets that. After an enrichment, `retry(item)` tries again, also a picture that is being loaded at that moment. | An address that is gone for good would otherwise be asked for each time the card is scrolled into view (note of the pull request 5 plan). A picture that came back and is evicted from the disk later must be reported again. An item with two lost pictures is named twice; `enqueue_job` joins equal jobs that wait (`koma-db/src/jobs.rs:328`). |
| D16 | A running picture that nobody wants any more is interrupted and leaves no trace in the queue. | Otherwise its late "stopped" could mark a picture as done that the page wants again meanwhile. |
| D17 | If the store cannot be opened, Koma starts without the service and logs a warning. | Pictures are not worth a failed start. |
| D18 | A late artwork worker does not keep the databases open. The start-up worker and the service share the 500 ms; only the start-up worker decides whether the databases are closed, the session marker removed and the lock released. A late artwork worker is logged by name. This amends [ADR-0066](../../adr/0066-named-threads-instead-of-tokio.md) in a short new ADR. | Artwork workers never touch a database: they read the picture folder and call `missing`, which only sends a message. With the rule of ADR-0066 a slow picture would throw away the opened databases without closing them, and the next start would report a crash (`window.rs:357-384`, `session.rs:16`). |
| D19 | At teardown the cache is emptied and the kept lists go back into the queue. | Cached pictures are not in the queue, so nothing would load them again. After `stop` the queue starts nothing, so this costs nothing at the end. |

## What Was Checked
On 2026-12-29, in the code of the 5a branch and in the sources of the locked crates. Nothing was built or measured for this plan.

| Fact | Source |
|---|---|
| Hooks run on each phase in order, on teardown in reverse; the device is polled after the teardown hooks | `koma-app/src/notifier.rs`, `koma-app/src/window.rs` (`install_notifier`) |
| Stages 1 to 3 run in `make_early_shutdown`; the start-up worker already has the 500 ms | `koma-app/src/window.rs`, `lifecycle.rs:21, 164` |
| Today "not joined" always means that there is no start-up outcome. `finish_shutdown` ignores the outcome in that case | `lifecycle.rs:164-183`, `window.rs:357-375` |
| The placeholder and colour of every stored picture come from `process_bytes(bytes, SizeBucket::Shelf, 1.0)`, so from the same scaling as a shown picture | `koma-artwork/src/store.rs:49-57, 215` |
| `enqueue_job` joins a job with an equal one and keeps the higher priority | `koma-db/src/jobs.rs:328-333` |
| `AppGpu` holds only the device; `SessionContext` has no cache folder | `koma-app/src/gpu.rs`, `run.rs:22, 141` |
| `DiskCache::get_named` refuses names that are not 64 hexadecimal digits, reads the file and removes expired ones | `koma-net/src/cache.rs:85` |
| Slint takes a texture only as `Rgba8Unorm` or `Rgba8UnormSrgb` with `TEXTURE_BINDING` and `RENDER_ATTACHMENT`, and reads its alpha as straight | `i-slint-core-1.19.1/graphics/wgpu_30.rs`; `i-slint-renderer-skia-1.19.1/wgpu_30_surface/vulkan.rs`, `dx12.rs`, `metal.rs` |
| Slint keeps Skia's image for each element until its `source` changes or its component is destroyed | `itemrenderer.rs:420`, `i-slint-core-1.19.1/item_rendering.rs:74-154` |
| `BeforeRendering` comes before the elements are drawn. `AfterRendering` comes **before** the frame is submitted, so a texture must not be released there | `i-slint-renderer-skia-1.19.1/lib.rs:758-811, 952`, `wgpu_30_surface.rs:491` |
| The wgpu surface draws whole frames, not parts, and elements are drawn after `BeforeRendering`, so a picture set there should appear in the same frame | `i-slint-renderer-skia-1.19.1/lib.rs:952, 1194`; only `software_surface.rs:232` overrides it |
| For a new texture Slint makes a Skia image for each element and submits a transition, both on the UI thread | `itemrenderer.rs:419`, `wgpu_30_surface.rs:216-231` |
| After Skia's work of a frame Slint submits an encoder of its own through wgpu, so wgpu's "work done" covers Skia's work before it | `wgpu_30_surface.rs:491-516` |
| Callbacks of `on_submitted_work_done` run on a later submit or poll, with nothing locked | `wgpu-core-30.0.2/src/device/queue.rs:1564`, `life.rs:372-388` |
| Teardown: Slint clears its cached images first, then notifies | `i-slint-renderer-skia-1.19.1/lib.rs:640-655` |
| Scaling makes an intermediate picture of source width × new height with four `f32` per pixel; `resize_to_fill` scales first and crops then | `image-0.25.10/src/imageops/sample.rs:1015`, `images/dynimage.rs:943-965` |

**Not confirmed [Verify]:**
- An element that keeps an old source but is never drawn again does no harm when its texture is gone. Skia's image stays in Slint's cache then. Pull request 8 checks it with Vulkan's validation layer.
- Recording and submitting 4 MiB and 16 pictures takes at most 0.5 ms (p99) on the UI thread, also while the workers create textures. Measured on 2026-12-29 without the work Slint does for new textures: met on an idle Radeon 780M, not with 4K copies in the same frame nor on an RTX 4060 (V-125). Pull request 9 measures real cards.
- One picture never needs more than 500 ms on a worker. Task 5 measures it. If it does, only a log line follows (D18).
- `PictureCache::add` with a full cache of list rows stays under 0.2 ms (p99, measured as Task 5 says), and all of `before_frame` without the GPU work under 0.5 ms (p99). Tasks 5 and 10 measure it.

## Memory
| What | Bound |
|---|---|
| Textures | 256 MiB, plus what left in the last frame and still waits for the GPU |
| Upload buffers the GPU still reads | about 4 MiB for each frame in flight, more only when a single larger picture, such as a backdrop, was copied |
| Waiting to be dropped | what the frames retired and their upload buffers that the GPU has finished with, until a worker is free. Several frames can pass during one load, so this is the sum of their shares, not one frame's (changed on 2026-12-29 after the review of 6a) |
| Ready to upload | under 16 MiB when a worker starts, plus the two pictures in progress. Row padding comes on top: at most a third for a `Row` at scale 1, less for wider pictures |
| Each worker | the file, the decoded picture (at most 32 MiB, [ADR-0026](../../adr/0026-security-model.md); twice that for a moment while a photo is turned by a quarter), then, with that one freed, its cropped copy (none when nothing is cut) and the intermediate of scaling, which by arithmetic can reach four times the cropped picture. For a stored picture of 1920 × 1080 that is 8 MiB decoded and at most 32 MiB in between |

The usual stored picture has at most 1920 pixels a side. The peak is measured in Task 5, not promised here.

## Review Focus
1. Can a visible picture be evicted, be loaded again and again, or keep its placeholder although it could be shown?
2. Can a late result of an interrupted picture change the state of a newer request for the same picture?
3. Is every texture kept until the GPU has finished, also at teardown and when the upload fails?
4. Is the lock ever held while a file is read, a picture decoded, a callback called, or a buffer or texture dropped?
5. Do the measurements use hard pictures (noise, large, progressive JPEG, PNG) and name the worst case?

---

# Pull Request 6a: Sizes, Queue, Budget, Upload Memory

### Task 1: Pictures in the Size of the Screen (`koma-artwork`)
**Files:** `crates/koma-artwork/src/decode.rs`, `store.rs`, `lib.rs`

- [x] Write the tests, see them fail, then change `SizeBucket` (D3) and the scaling (D5).

```rust
pub enum SizeBucket { Row, Candidate, Profile, UpNext, Shelf, Grid, Still, OneSheet, Backdrop }

/// Decodes a picture to show in a box of physical pixels: cropped to the shape of the box, scaled down if it is larger,
/// never enlarged.
pub fn decode_to(bytes: &[u8], size: (u32, u32)) -> Result<DecodedImage, ArtworkError>;
/// Decodes the whole picture, scaled down to fit into 200 x 300: for the placeholder and the colour.
pub fn decode_whole(bytes: &[u8]) -> Result<DecodedImage, ArtworkError>;
/// Was process_bytes(bytes, bucket, scale); every caller passed the same size.
pub fn process_bytes(bytes: &[u8]) -> Result<ArtworkAsset, ArtworkError>;
```

- [x] `decode_to`: for a picture of w × h and a box of tw × th keep the full height and h × tw / th of the width, or the full width and w × th / tw of the height, whichever fits, rounded and at least 1. Crop in the middle, and only then `resize_exact` to the box if one side is larger than it. The arithmetic is in `u64`.
- [x] `decode_whole` is today's `decode_and_resize` with a fixed size, so the values of 5a stay the same. `decode_and_resize` goes. Limits and errors stay.

**Tests:** `boxes_match_the_theme` (reads `koma-ui/ui/theme/size.slint` with `include_str!` and compares `still`, `poster-shelf`, `poster-grid`, `cast-face` and `one-sheet-poster`; the others have no token and are compared with fixed numbers), `a_large_picture_fills_the_box_exactly` (a wide and a tall source, both with other proportions than the box), `the_middle_is_kept` (coloured edges are cut off on both sides, for width and for height), `corners_keep_their_place`, `a_small_picture_is_cropped_and_not_enlarged` (800 × 450 for 336 × 504 gives 300 × 450, and one that is too small on both sides), `the_exact_size_is_unchanged`, `no_picture_is_larger_than_its_box` (a table of odd shapes, among them 8192 × 1 and 1 × 8192; none is empty), `the_placeholder_and_colour_see_the_whole_picture` (a backdrop with coloured outer thirds, through `Pictures`), `the_whole_picture_keeps_its_shape`.

**Changed on 2026-12-29 after the review:** a JPEG or PNG picture is turned as its EXIF orientation says when it is decoded, so what is shown, the placeholder and colour, and the smaller copy that is stored are upright; a picture stored as it came keeps its tag and is turned when it is read. A WebP picture is shown as it is stored: `image-webp` 0.2.5 allocates what its EXIF chunk declares (up to 4 GiB) without a check, and a failed allocation ends the process, which no `catch_unwind` stops ([ADR-0026](../../adr/0026-security-model.md)). The decoded picture is freed before its cropped copy is scaled, and is not copied when nothing is cut. More tests: `a_turned_photo_is_shown_upright`, `a_scaled_picture_is_smoothed`, `a_cut_side_is_rounded`, `an_odd_rest_is_cut_at_the_far_side`, `cutting_nothing_copies_nothing`, `a_webp_picture_is_shown_as_it_is_stored`, `a_tag_that_declares_4_gib_is_no_reason_to_allocate_it`.

**Added on 2026-12-29:** a WebP whose `VP8 ` frame is not of the size of its canvas, or of the animation frame that holds it, is refused from the chunk headers, before it is decoded. `image-webp` 0.2.5 compares the sizes only afterwards: a frame that is too large costs hundreds of megabytes, and some animations panic. After `ALPH` in an animation frame it takes the next chunk as the frame whatever its name is, and the check does so too. Tests: `lossy_alpha_and_animated_webp_are_shown`, `a_frame_that_is_not_of_the_size_of_what_holds_it_is_refused`, `every_frame_is_held_to_its_size`, `a_broken_webp_is_no_panic`.

**Verify:** `cargo test -p koma-artwork` · **Commit:** `fix(artwork): scale pictures to their size on screen`

### Task 2: The Texture Budget (`koma-artwork`)
**Files:** new `crates/koma-artwork/src/cache.rs`; delete `budget.rs`; `lib.rs`

```rust
/// One picture at one size.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PictureId { key: Arc<str>, size: (u32, u32) }
impl PictureId {
    /// Takes a shared key, so that building a list allocates nothing.
    pub fn new(key: Arc<str>, bucket: SizeBucket, scale: f32) -> Self;
    pub fn key(&self) -> &Arc<str>;
    pub fn size(&self) -> (u32, u32);
}

pub const TEXTURE_BYTES: u64 = 256 * 1024 * 1024;

pub struct PictureCache<T> { /* HashMap of entries, BTreeMap from the order of use to the id, limit, used, counter */ }

pub struct Added<T> {
    /// Values without a place: evicted, replaced, or refused.
    pub left: Vec<T>,
    /// New pictures for which the kept ones leave no room. Their values are in "left".
    pub refused: Vec<PictureId>,
}
impl<T> PictureCache<T> {
    pub fn new(limit: u64) -> Self;
    pub fn get(&self, id: &PictureId) -> Option<&T>;
    pub fn used_bytes(&self) -> u64;
    /// Marks a picture as used now. Returns whether it is there.
    pub fn touch(&mut self, id: &PictureId) -> bool;
    /// Stores the pictures of one frame with their bytes, in their order. Evicts what was used longest ago, but nothing in "keep".
    pub fn add(&mut self, pictures: Vec<(PictureId, T, u64)>, keep: &HashSet<PictureId>) -> Added<T>;
    /// Empties the cache.
    pub fn drain(&mut self) -> Vec<T>;
}
```

- [x] One pass per call: count the bytes that are too many, walk the order of use from the oldest, skip what is kept and stop when enough is free. Then store the pictures; one that does not fit is refused, and a smaller one after it may still fit. A full cache of list rows at scale 1.33 has about 10,900 entries, so looking for the oldest again for each new picture would be too slow on the UI thread.

**Tests:** `the_longest_unused_leaves_first` (added A, B, C; touched B, A; C is not the first added), `a_kept_picture_never_leaves` (it is the oldest), `several_small_ones_make_room_for_a_large_one` (unequal sizes, exact list of what left), `nothing_more_leaves_than_needed` (several added at once), `a_full_budget_is_allowed` (exactly at the limit, and one byte more), `no_room_refuses_the_new_picture` (the kept ones stay, its value comes back, a smaller one after it is stored), `the_same_id_replaces_its_value` (the bytes are counted once, the old value comes back), `the_same_key_in_two_sizes_is_two_pictures`, `used_bytes_follow_every_change`, `drain_returns_all_and_counts_zero`, `touch_tells_whether_it_is_there`.

**Verify:** `cargo test -p koma-artwork` · **Commit:** `feat(artwork): keep visible pictures in the budget`

### Task 3: The Queue (`koma-artwork`)
**Files:** new `crates/koma-artwork/src/queue.rs`; `lib.rs`

```rust
/// A picture a page wants, and the item whose enrichment brings it back when its file is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted { pub id: PictureId, pub item: ItemId }

pub const READY_BYTES: u64 = 16 * 1024 * 1024;
pub const FRAME_BYTES: u64 = 4 * 1024 * 1024; // 8 MiB before the measurements
pub const FRAME_PICTURES: usize = 16; // 64 before the measurements

/// What is asked for and how far it is. "S" is a picture in upload memory.
pub struct PictureQueue<S> { /* Vec of (Wanted, Waiting | Loading { again } | Ready { staged, bytes } | Settled) */ }
impl<S> PictureQueue<S> {
    pub fn new() -> Self;
    /// Replaces the list. What is in both lists keeps its state; the rest is dropped. A second entry with the same id is
    /// ignored. Returns the dropped upload memory, so that the caller can free it after unlocking.
    #[must_use]
    pub fn ask(&mut self, wanted: Vec<Wanted>) -> Vec<S>;
    pub fn is_asked(&self, id: &PictureId) -> bool;
    /// The first waiting picture, now loading. None while READY_BYTES or more are ready.
    pub fn next(&mut self) -> Option<Wanted>;
    /// The end of a load: a picture with its bytes, or None when there is none. Without a picture the entry is settled, or
    /// waits again if "retry" came meanwhile. Returns a picture that is not loading any more.
    #[must_use]
    pub fn finish(&mut self, id: &PictureId, picture: Option<(S, u64)>) -> Option<S>;
    /// The ready pictures for one frame, in the order of the list: up to "bytes" and "pictures", but at least one. They leave the queue.
    pub fn take(&mut self, bytes: u64, pictures: usize) -> Vec<(PictureId, S, u64)>;
    pub fn has_ready(&self) -> bool;
    /// Lets the settled pictures of an item be loaded again, and those that are loading if that load brings nothing.
    pub fn retry(&mut self, item: ItemId);
}
```

- [x] `take` stops at the first ready picture that does not fit, so the order holds. Pictures that are not ready are skipped.
- [x] A taken picture leaves the queue. The service keeps it out of the next list, because it is in the cache or set aside (D9). So `Settled` means only "no picture came".

**Tests:** `pictures_come_in_the_order_of_the_list` (neither the order of the keys nor of the sizes), `a_new_list_drops_what_is_gone` (waiting, loading and ready ones; the ready ones come back to the caller, and their bytes are free again), `a_new_list_keeps_the_state` (one entry in each state, the new list in another order), `a_new_order_counts_at_once`, `a_late_result_comes_back` (dropped; and ready already, where the first value stays), `nothing_starts_while_enough_is_ready` (one byte under the limit, at it, and again after `take`), `a_frame_takes_up_to_its_bytes` (exactly full, one byte over; a small one behind one that does not fit waits), `a_frame_takes_up_to_its_number` (exactly, and one more), `a_frame_takes_one_that_is_too_large` (and only that one), `a_picture_without_a_file_is_not_tried_again` (until it leaves the list or `retry`), `retry_is_for_one_item` (and leaves ready ones alone), `retry_during_a_load_counts` (no picture: it waits again, once; a picture: it is ready), `a_double_entry_loads_once`, `two_workers_get_different_pictures`.

**Changed on 2026-12-29 after the review:** several items can show one picture. An entry keeps all items that the list names for its id, `retry` matches any of them, and a picture without a file that gains an item waits again. `items(id)` gives them, and `next` names the first. Without this a shared picture could stay a placeholder after its file came back, and only one item was named. An interrupted load must not call `finish` (D16): the queue cannot tell its end from that of a newer load. More tests: `a_shared_picture_names_every_item`, `a_missing_picture_with_a_new_item_is_tried_again`, `a_kept_entry_has_the_items_of_the_new_list`.

**Verify:** `cargo test -p koma-artwork` · **Commit:** `feat(artwork): queue the pictures of visible cards`

- [x] Count now: `cargo mutants --list --in-diff`. Above 200, Task 4 becomes a pull request of its own.

### Task 4: Upload Memory (`koma-render`)
**Files:** new `crates/koma-render/src/artwork.rs`; `lib.rs`, `frame.rs` (one error), `examples/measure.rs`

```rust
/// A picture in upload memory with the texture it goes to.
pub struct StagedPicture { buffer: wgpu::Buffer, texture: wgpu::Texture, stride: u32 }
impl StagedPicture {
    /// Copies straight-alpha RGBA rows into a new mapped buffer. This is the slow part: call it on a worker.
    pub fn new(device: &wgpu::Device, width: u32, height: u32, rgba: &[u8]) -> Result<Self, RenderError>;
    /// Records the copy. The texture may be drawn by what is submitted after the encoder. The buffer is for the caller
    /// to drop, away from the UI thread (D13).
    pub fn record(self, encoder: &mut wgpu::CommandEncoder) -> (wgpu::Texture, wgpu::Buffer);
}

// RenderError
/// A picture has no pixels, the wrong number of bytes, or is over a limit of the device.
#[error("picture does not fit its size")]
Picture,
```

- [x] The texture is `Rgba8Unorm` with one mip level and `TEXTURE_BINDING | RENDER_ATTACHMENT | COPY_DST`. The buffer has `MAP_WRITE | COPY_SRC` and `mapped_at_creation`. Rows are padded to 256 bytes.
- [x] Check the size against `max_texture_dimension_2d` and `max_buffer_size` before creating anything: wgpu reports such errors to its global handler, not to the caller. A mapping that fails because the device is lost gives `StagingFull`, as in the other rings.
- [x] Case `art` of the measure example, on an idle GPU and with 4K texture copies running, while two threads keep creating staged pictures: UI-thread time of recording and submitting one frame's worth (`FRAME_BYTES`, at most 64 pictures) as posters of 200 × 300, as 64 rows of 64 × 96, and as one picture of 1920 × 1080. Report p50, p99 and maximum, and the worker's time to stage each. The output says that Slint's own work for new textures is not in it: a Skia image for each element and the transition.

**Changed on 2026-12-29 after the measurements:** `record` gives back the upload buffer too, so that it can be freed on another thread (`the_buffer_comes_back_to_be_freed`), and a lost device is tested with a second device of the same adapter (`a_lost_device_is_refused`). The `art` case stages on a thread of its own, lets two more threads stage with a pause of 15 ms, and times each case with the freeing on the frame's thread and on another one.

**Tests:** `pixels_arrive_unchanged` (read back byte by byte; widths 1, 63, 64, 65; a different value in each channel and corner, alpha among them), `one_pixel_works`, `wrong_sizes_are_refused` (zero width, zero height, one byte too few, one too many, one pixel over the device limit), `two_pictures_in_one_encoder` (different sizes), `the_texture_has_the_agreed_format` (format, usage and mip levels; it does not prove that Slint takes it, see the notes for pull request 8).

**Verify:** `cargo test -p koma-render artwork` · **Commit:** `feat(render): stage pictures for upload`

### Task 5: Measurements, Documents and Gate of 6a
**Files:** new `crates/koma-artwork/examples/measure.rs` (with a row in the exclusions list only if the gate asks for one), documents

- [x] Time from bytes to `DecodedImage` for each size at scales 1, 1.33 and 2, median and **maximum**, with generated pictures that are hard to decode: JPEG posters of 780 × 1170 with noise, the same as progressive JPEG, JPEG backdrops of 1920 × 1080, a PNG of 1920 × 1080 with noise, and the largest picture the decoder accepts. One thread, then two at once. Record the peak memory of the process. A smooth gradient may be added for comparison, never alone. (Changed on 2026-12-29 after the review: each file and size runs in a process of its own, so that the peak is its own; noise does not compress, so a photo-like PNG of gradients with a little noise is timed too; and lossy WebP.)
- [x] Compare the longest time with the 500 ms of the shutdown (D18). If it is longer, write a finding for 6b: check the `Interrupt` between decoding and scaling too. (Result of 2026-12-29: 695 ms for the largest accepted WebP; the finding is in Task 6.)
- [x] Time of `PictureCache::add` with 64 new list rows into a full cache of 10,900 rows, when nothing is kept and when the kept ones are the oldest. (Criterion changed on 2026-12-29 after the review, because a plain maximum mostly shows pauses of the system.) The identical sequence of calls runs five times and each step counts with its shortest time: the p99 of these is at most 0.2 ms, and the largest of them is reported separately. Above that, lower `FRAME_PICTURES` or find the reason. One call is slow for a reason of its own, the growth of the `HashMap`; the longest single call shows it. If it is too slow, reserve the places at the start.
- [x] Run `measure art` on both GPUs of the development laptop, three runs each, one at a time, on mains power. It opens no window. (Changed on 2026-12-29 after the review: frames follow each other at 60 a second and are not waited for, textures are retired in `on_submitted_work_done`, and the freeing that `Queue::submit` does is in the time.) If 8 MiB need more than 0.5 ms (p99), lower `FRAME_BYTES` to what fits and say so. (Result: lowered to 4 MiB and 16 pictures; a backdrop and the RTX 4060 still miss 0.5 ms, V-125.)
- [x] Write both into [performance](../../testing/performance.md), with machine, data and date.
- [x] READMEs of `koma-artwork` (sizes, cropping, the whole picture for placeholder and colour, queue, cache; `TextureBudget` and `decode_and_resize` are gone) and `koma-render` (`StagedPicture` and the rule for freeing textures, D13, with the sources above). A dated note in the [artwork design](../specs/2026-12-25-koma-artwork-design.md) and in sections 4.1, 4.4, 5 and 6 of the [step 11 design](../specs/2026-12-28-step11-app-integration-design.md) (two pull requests, D2, D9, D12). [slint-mapping](../../design/slint-mapping.md) line 53 still says `SharedPixelBuffer`: correct it. Register, progress, architecture overview.
- [ ] `cargo mutants --list --in-diff`; `cargo xtask windows --base origin/main` (does not cover `koma-render`), `cargo xtask macos`, `cargo xtask ci --base origin/main`.

---

# Pull Request 6b: The Service

### Task 6: Loading One Picture (`koma-app`)
**Files:** new `crates/koma-app/src/artwork.rs` with `artwork/tests.rs`; `lib.rs`, `Cargo.toml` (`koma-artwork`, `koma-net`)

```rust
/// How the load of a picture ended.
pub enum Loaded<S> {
    Ready { staged: S, bytes: u64 },
    /// No usable file: the item's enrichment has to bring it.
    Missing,
    /// It could not be put into upload memory, the load was interrupted, or it panicked.
    Failed,
}

pub fn load_picture<S>(
    store: &DiskCache, wanted: &Wanted, now: SystemTime, interrupt: &Interrupt,
    stage: impl FnOnce(&DecodedImage) -> Option<S>,
) -> Loaded<S>;
```

- [x] `bytes` is width × height × 4 of the decoded picture. The interrupt is checked before reading, before decoding and before staging.

**Finding of Task 5 (2026-12-29):** the largest accepted WebP takes up to 695 ms to decode and scale, above the 500 ms of the shutdown. Check the `Interrupt` between decoding and scaling too. It would save at most about a third, because decoding alone takes about 470 ms ([performance](../../testing/performance.md#artwork-service-of-step-11-pull-request-6a-2026-12-29)), so this needs `decode_to` in two steps; without it only the log line of D18 follows.

**Done on 2026-12-29:** `koma-artwork` gets `decode_full` and `FullPicture::fit_to` (`decode_to` is the two together), and `load_picture` asks between them too (`decoding_and_scaling_are_two_steps`).

**Tests:** `a_stored_picture_is_ready` (right size and bytes, for a picture that is cropped and one that is smaller than its box), `no_file_is_missing`, `an_expired_file_is_missing`, `a_broken_file_is_missing`, `a_failed_upload_is_not_missing`, `an_interrupt_stops_between_the_steps` (`stage` is not called; before the start, the file is not read: its time of last use stays).

**Verify:** `cargo test -p koma-app artwork` · **Commit:** `feat(app): load a picture from the store`

### Task 7: The Threads (`koma-app`)
**Files:** `crates/koma-app/src/artwork.rs`, `artwork/tests.rs`

```rust
/// The artwork service, used by the UI thread. "S" is a picture in upload memory, "T" one that can be shown.
pub struct Artwork<S, T> { /* shared state, cache, pages, handles */ }

impl<S: Send + 'static, T> Artwork<S, T> {
    /// Starts koma-art-1 and koma-art-2. "wake" asks for a frame, "missing" names an item without its picture.
    pub fn start(
        load: impl Fn(&Wanted, &Interrupt) -> Loaded<S> + Send + Sync + 'static,
        wake: impl Fn() + Send + Sync + 'static,
        missing: impl Fn(ItemId) + Send + Sync + 'static,
    ) -> io::Result<Self>;
    /// All pictures the page wants now, the most important first. An empty list: the page is gone.
    pub fn want(&mut self, page: u64, wanted: Vec<Wanted>);
    pub fn picture(&self, id: &PictureId) -> Option<&T>;
    /// Where what the GPU has finished with is sent to be dropped (D13).
    pub fn bin(&self) -> Bin;
    /// The item's enrichment has ended: its missing pictures are loaded again.
    pub fn retry(&self, item: ItemId);
    /// Shutdown stage 1: starts nothing new and interrupts what runs.
    pub fn stop(&self);
    /// Shutdown stage 3: whether both threads ended within the limit.
    pub fn join_within(&mut self, limit: Duration) -> bool;
}
```

- [x] `want` stores the list of the page and joins all lists (highest page first) into the wanted set, a `HashSet` that is also the `keep` of the cache. If a picture left the set, nothing is set aside any more (D9). It touches what the cache has, gives the queue the rest without what is set aside, triggers the `Interrupt` of each running picture that is not asked any more, and notifies the workers. Upload memory that `ask` returns is dropped after unlocking.
- [x] `retry` passes the item to the queue and notifies the workers.
- [x] (Added on 2026-12-29.) `Bin` can be cloned and sent, and `drop_later(Box<dyn Send>)` puts a value into a list of the shared state and wakes a worker. A worker takes the whole list and drops it without the lock, before it takes a picture, also while 16 MiB are ready. A stopped worker drops what is there before it ends. The last worker to end closes the list under the same lock, and `drop_later` then drops at once on the caller's thread. So nothing stays behind.
- [x] A worker waits on the `Condvar`, takes the next picture with a new `Interrupt`, and releases the lock. It loads inside `crash::catch_non_fatal`; a panic counts as `Failed`, and the worker goes on ([ADR-0031](../../adr/0031-concurrency-and-lifecycle.md)). Then it takes the lock again. If its `Interrupt` was triggered it does **not** call `finish` (D16). A result that nobody takes is dropped after unlocking.
- [x] `wake` is called when a picture gets ready and no wake is open. `before_frame` closes it at its start, whether or not it finds a picture. `missing` is called when the pair of key and item is not in the set of reported ones; a successful load removes the key from it (D15). Both are called without the lock.
- [x] (Added on 2026-12-29 after the review of 6a.) When a load brings no picture, `missing` is called for every item of `items(id)` whose pair of key and item is not reported yet, not only for `Wanted.item`.
- [x] If the second thread cannot be started, stop the first and return the error. Dropping the service stops the threads without waiting.
- [x] The threads hold the sending side of a channel on which nothing is sent. `join_within` waits until it is closed or the limit is over, then joins. A lock that is poisoned is used as it is: no callback runs under it.

**Tests** (each load waits at a gate of the test): `wanted_pictures_get_ready`, `two_pictures_load_at_once_and_not_three`, `a_picture_scrolled_away_is_never_loaded`, `a_running_picture_scrolled_away_is_interrupted` (and the other one is not), `a_picture_wanted_again_after_an_interrupt_is_loaded` (the first load ends after the second request; this is D16), `the_newest_page_comes_first` (page 7 asked before page 3), `a_page_that_left_is_forgotten`, `one_wake_for_many_pictures`, `a_missing_picture_is_reported_once` (in two sizes, and again after scrolling away and back; the same key for another item is reported too), `a_picture_lost_again_is_reported_again` (missing, loaded after `retry`, missing), `a_failed_picture_is_not_reported`, `retry_loads_again` (both workers are asleep when it comes), `retry_during_a_load_is_not_lost`, `a_panic_leaves_the_worker_alive` (more panics than threads), `stop_interrupts_and_starts_nothing`, `join_reports_a_stuck_worker` (a gate that stays closed: `false` after the limit; open: `true`), `join_twice_is_fine`, `the_threads_have_their_names`, `a_worker_drops_what_the_bin_gets`, `the_bin_is_emptied_while_enough_is_ready`, `what_is_in_the_bin_is_dropped_before_the_workers_end`, `the_bin_of_ended_workers_drops_at_once`.

**Verify:** `cargo test -p koma-app artwork` · **Commit:** `feat(app): load artwork on two threads`

### Task 8: The Frame (`koma-app`)
**Files:** `crates/koma-app/src/artwork.rs`, `artwork/tests.rs`

```rust
impl<S: Send + 'static, T> Artwork<S, T> {
    /// Called at the start of each frame, before anything is drawn. Returns the pictures that can be shown from now on.
    /// "upload" gets the pictures of this frame and gives one result for each, None when it failed.
    /// "retire" gets the textures that left in the frame before.
    /// Neither is called with nothing to do.
    pub fn before_frame(
        &mut self,
        upload: impl FnOnce(Vec<S>) -> Vec<Option<T>>,
        retire: impl FnOnce(Vec<T>),
    ) -> Vec<PictureId>;
    /// At teardown: hands over every texture.
    pub fn clear(&mut self, retire: impl FnOnce(Vec<T>));
}
```

- [x] Order: close the open wake (Task 7); retire what left in the last frame; take up to `FRAME_BYTES` and `FRAME_PICTURES`; upload; add all to the cache in one call, with the wanted set as `keep`; remember what left. If more is ready, call `wake` again. Notify the workers, because room is free again.
- [x] A picture the cache refuses is not in the returned list, is retired like the others and is set aside. One whose upload failed is set aside too.
- [x] `clear` empties the cache and what is set aside, and gives the queue all wanted pictures again (D19).

**Tests:** `a_frame_without_pictures_does_nothing` (no upload, no retire, no wake), `arrived_pictures_can_be_shown`, `the_rest_comes_with_the_next_frame` (and asks for it once), `a_picture_leaves_one_frame_later` (not in the same frame), `visible_pictures_stay` (a small budget; pages 3 and 7 both keep theirs), `the_page_left_last_leaves_last` (order of use differs from order of arrival), `a_failed_upload_keeps_the_placeholder` (one of three fails, the others arrive under their own ids), `a_picture_dropped_before_its_frame_does_not_block_the_next_wake` (ready, scrolled away, an empty frame, another one ready: a second wake), `a_refused_picture_waits_until_one_leaves` (retired; the same lists again load nothing; a list without another picture loads it, and it is shown), `a_failed_upload_is_tried_again_after_scrolling`, `workers_go_on_after_a_frame` (they had stopped at 16 MiB), `clear_hands_over_everything` (the cache and what waited from the last frame), `after_clear_the_wanted_pictures_load_again`, `after_stop_and_clear_nothing_loads`.
The budget is a parameter of a private constructor, so that tests need no 256 MiB.

**Verify:** `cargo test -p koma-app artwork` · **Commit:** `feat(app): hand pictures to the frame`

### Task 9: Wiring (`koma-app`)
**Files:** `crates/koma-app/src/run.rs`, `run/tests.rs`, `lifecycle.rs`, `gpu.rs`, `window.rs`; new `crates/koma-app/tests/artwork.rs`; new ADR (the next free number, 0072 on 2026-12-29), `docs/adr/README.md`, and a link in the head of ADR-0066

- [x] `SessionContext` gets `pictures: Option<DiskCache>`. `run_in_session` gets the cache folder of `AppDirs` as well (it has only the data folder today) and opens `artwork` in it with `STORE_BYTES`. On an error it logs the kind of the error, without the path, and passes `None`.
- [x] `AppGpu` gets `queue`.
- [x] `window.rs`: start the service if there is a store. `load` is `load_picture` with `StagedPicture::new`, which panics when the device is out of memory (wgpu's default error handler): the worker must catch that with `crash::catch_non_fatal` around the whole load, as Task 7 says, so that it counts as `Failed` (added on 2026-12-29). `wake` is `upgrade_in_event_loop` with `request_redraw`. `missing` writes a debug line without the item until pull request 7.
- [x] One hook in the `Notifier`. `BeforeRendering` calls `before_frame`: `upload` records all copies into one encoder, submits it, keeps the upload buffers for the next frame and wraps each texture with `slint::Image::try_from`; `retire` drops the pictures and keeps their textures. At the end of the hook the textures that were retired and the buffers of the frame before go into `queue.on_submitted_work_done`, whose callback sends them to the `Bin` (D13); the buffers of this frame wait for the next one. `Teardown` calls `clear` and gives over all that is left; the poll that is already there waits for the GPU and runs the callback. `slint::Image` is not `Send`, so only textures and buffers go into it.
- [x] The ADR, "A late artwork worker does not keep the databases open", supersedes ADR-0066 in part. It says: artwork workers hold no database; what they call only sends a message; they may still read the picture folder, or remove an expired file there, while a new Koma runs, which `DiskCache` allows because a missing file is a normal case; the databases close, the session marker goes, the lock is released and the exit code is a success; the log names the artwork worker. The rule of ADR-0066 stays for every worker that can write to a database.
- [x] Shutdown: `stop` in stage 1, before the start-up question is cancelled. Stage 3 calls a new function in `lifecycle.rs`, and `finish_shutdown` stays as it is:

```rust
/// Joins the start-up worker and then the artwork workers, both within one limit. A late artwork worker is only logged:
/// the result is that of the start-up worker.
pub fn join_workers(
    limit: Duration,
    startup: impl FnOnce(Duration) -> (bool, Option<StartupOutcome>),
    artwork: impl FnOnce(Duration) -> bool,
) -> (bool, Option<StartupOutcome>);
```

- [x] `window.rs` stays free of decisions. What needs one goes into `artwork.rs` with a test. Update its row in the [exclusions list](../../testing/coverage-exclusions.md).

**Tests:** in `run/tests.rs` `the_session_gets_the_picture_store` (in the cache folder, not the data folder) and `koma_starts_without_a_picture_store` (a file is in the way of the folder). In `lifecycle.rs` `late_artwork_keeps_the_outcome` (the start-up worker joined with an outcome, artwork late: joined and the same outcome), `a_late_start_up_worker_stays_late` (artwork ended in time: not joined), `the_limit_is_shared` (the artwork workers get only what is left, and nothing when the start-up worker used all). `tests/artwork.rs`, with a real `DiskCache`, real files and threads and `DecodedImage` in place of the GPU: 60 pictures of three sizes are wanted, scrolled twice before they are ready, one file is missing and one is broken. At the end exactly the last list is there, with the right pixels in the corners, two items are reported, and both threads end.

**Changed on 2026-12-29 (review of 6a):** the upload buffers of a frame are given to `on_submitted_work_done` right after their own submit, so that none waits for a next frame of the service, which can be several loads away. (Corrected on 2026-12-29 after the review of 6b: wgpu runs the callback only in a later submit or poll, so in an idle window the last frame's buffers still wait for the next redraw; the amount is bounded by one frame's.) The textures that are retired are given to it in `retire`: they left the cache a frame before. `Artwork::on_phase` routes the phases of the renderer, so that this has a test (`each_phase_of_the_renderer_does_its_part`); a texture that Slint refuses is dropped at once, because wgpu keeps it for the copy.

**Verify:** `cargo test -p koma-app` · **Commit:** `feat(app): connect the artwork service`

### Task 10: Documents and Gate of 6b
- [x] By hand: start Koma in a normal window, close it at once and after a few seconds, and read the log: both threads ended, and no late worker is named. No fullscreen, no change of display mode.
- [x] New `crates/koma-app/examples/artwork.rs`, without a GPU: time of `want` and `before_frame` with a cache full of list rows (24.6 KB each, about 10,900), 64 new pictures in each frame, and the kept ones oldest. Median, p99 and maximum, written into [performance](../../testing/performance.md) with machine and date, and with the note that uploading is not in it.
- [x] `crates/koma-app/README.md` (threads, the rules for callers: change the models before a picture is no longer wanted; send complete lists; `missing` only sends a message), step 11 design (gap of section 5 closed, row 6, the shutdown in 4.6), architecture overview, roadmap, register, progress with the notes below.
- [x] By hand, break each once and see a test fail: the check in D16, the `keep` of the cache, the delay of one frame, the order of pages, closing the wake in an empty frame, and trying again what was set aside.
- [ ] `cargo mutants --list --in-diff`; `cargo xtask windows --base origin/main`, `cargo xtask macos`, `cargo xtask ci --base origin/main`.

**State on 2026-12-29:** the example differs from the line above: a frame takes at most 16 pictures (`FRAME_PICTURES`, lowered after Task 5), so it scrolls by a screen (64 new rows, four frames) and by a quarter (16 new rows, one frame); and the pictures that are kept cannot be the oldest, because `want` marks all that it names as used. It was run five times ([performance](../../testing/performance.md#artwork-service-of-step-11-pull-request-6b-2026-12-29)); it uses no GPU.

**By hand, 2026-12-29:** release build on GNOME, Radeon 780M, throwaway folders. On Wayland Koma started; `SIGTERM` ends it without a shutdown (exit 143, the session marker stays), because Koma handles no signals. Under Xwayland the window was closed as a window manager does, at once and after 5 s: exit 0 within 60 ms, both artwork threads ended, no late worker, marker removed, cache folder 0700, no error and no path or name in the log. Closing the window on Wayland itself was not tried.

**After the review of 6b (2026-12-29):** the cache folder is made for the user only; a worker drops what a new list makes needless (D13); a panic in `wake` or `missing` ends no worker, and a worker that dies no longer counts; `on_phase` returns the arrived pictures; a failed upload is logged once; the service is dropped with the window, before the session marker goes; and the rule "the bin before the next picture" has a test. The full gates are open.

## Error, Offline and Shutdown Behaviour
| Case | What happens |
|---|---|
| Offline | Nothing special: the service never uses the network. Stored pictures appear; missing ones are reported (D15) and wait for the job |
| File missing, expired or broken | Placeholder stays; `missing(item)` once for this picture; `retry(item)` after the enrichment, also when a load is running |
| Upload memory cannot be created, or a worker panicked | Placeholder stays; tried again when the picture leaves the list and comes back |
| The copy fails, or wanted pictures fill the budget | Placeholder stays; tried again when any picture leaves the wanted set |
| Window minimised | No frames; workers stop at 16 MiB ready |
| Quit while loading | Stage 1 interrupts, stage 3 waits within the shared 500 ms. A late artwork worker is logged; the databases close and the session ends as usual (D18) |
| Teardown without the end of the program | Textures are freed and the wanted pictures queued again (D19). `Notifier` runs its teardown hooks only once, so a second teardown would not free them; Koma has only one |

## Mutant Estimate
Counted by hand from the signatures and the steps above, not with cargo-mutants. Unviable mutants are included.

| Part | Count | Likely range |
|---|---|---|
| Task 1, sizes and scaling | 40 | 35 to 55 |
| Task 2, cache | 42 | 40 to 65 |
| Task 3, queue | 52 | 45 to 85 |
| Task 4, `koma-render` | 25 | 20 to 35 |
| **6a** | **159** | **140 to 240** |
| Task 6, load | 10 | 10 to 20 |
| Task 7, threads | 44 | 44 to 85 |
| Task 8, frame | 20 | 20 to 40 |
| Task 9, `run.rs` and `join_workers` | 8 | 8 to 18 |
| **6b** | **82** | **82 to 163** |

The upper ends allow for a miss, though not for one as large as that of 5a. 6a can come close to the limit, so the count after Task 3 decides whether Task 4 goes alone; it needs nothing from Tasks 1 to 3. In 6b no split should be needed; if it is, Tasks 6 to 8 are one pull request and Tasks 9 and 10 the next.

## Risks
| Risk | Answer |
|---|---|
| A texture is freed while Skia still draws it: wrong pixels or a lost device | D13; the rule for callers; validation layer in pull request 8, the first with pictures on the screen |
| 4 MiB and 16 pictures per frame are too much beside an interface that already misses its 2 ms (2.2 to 5.0 ms p99, [performance](../../testing/performance.md)) | Task 5 measured them: an idle Radeon 780M meets 0.5 ms, an RTX 4060 does not (V-125); pull request 9 measures real frames, with Slint's part |
| Creating textures on workers holds locks of wgpu that the UI thread needs | the `art` case runs with both workers busy |
| Two decode threads take time from playback | none runs while no page asks; pull request 10 leaves its list empty during playback |
| The boxes drift from the theme | the test of Task 1; `Row`, `Candidate` and `UpNext` have no token yet and are checked when their screens are built |
| The clock is far ahead at the start: a picture that is read counts as expired and is removed at once, although the first sweep waits five minutes | only pictures that are looked at; they come back through the job |

## Questions for the Owner
None blocks the work. Three values are judgement calls that the measurements confirm or change: 4 MiB and 16 pictures per frame, and 16 MiB ready.

## Notes for Later Pull Requests
| For | Note |
|---|---|
| 7 | `missing` sends the item to a thread that may write, which calls `enqueue_job(JobTarget::Enrich(item), VISIBLE)`. It must not hold `Databases` itself, or the reason of the new ADR is gone. Call `retry(item)` when an enrichment ends. Both are a merge condition: until then a lost picture does not come back. Share clones of the one `DiskCache` of `SessionContext`, also with the sweep five minutes after the start. |
| 8 | Take a picture out of the models **before** it is no longer wanted. Send the list again when the scale factor changes. Check scrolling and page changes once with Vulkan's validation layer. Keep keys as `Arc<str>` in the view-models, because `Card` has a `String`. |
| 8 | A picture set in `BeforeRendering` should appear in the same frame (see What Was Checked). Check that no extra frames follow when nothing moves **[Verify]**, and that `slint::Image::try_from` takes the texture of `StagedPicture`: this is the first place where both meet a real window. |
| 8 | `Card` passes only `source` to `Artwork`, not `placeholder`. The mean colour is in the characters 3 to 6 of a `BlurHash`; decoding it to one pixel is not the mean. |
| 8 | If the Films grid stretches its cards, they are larger than the `Grid` box and the picture is enlarged: raise the box. |
| 9 | Measure scrolling with new pictures in each row, not with a warm cache. Include what the `art` case leaves out: Slint makes a Skia image for each element and submits a transition for new textures, on the UI thread. |
| 12, 13 | Clear logos need "fit inside" and a size of their own; D5 would crop them. They have straight alpha: look for dark edges after scaling. |
| 12, 13 | A backdrop that is not 16:9 loses its edges in `Backdrop`, also where the window is wider than 16:9 and would show them. Decide on a box for the hero when its shape is known. |
| 12, 13 | The `backdrop` of an episode without a still is its show's (`library.rs`, `Card`). `Wanted.item` should then be the show, or the wrong item is enriched; the card does not say which it is. |
| 14 | `Candidate` is ready for the posters of Fix match (72 × 108), but the service shows only pictures that are in the store under a key; posters of search results have to get there first. |
| 18 | `UpNext` is ready for the still of Up next (150 × 84). |
| 20 | After "Clear cache" the textures stay until they are evicted, and what is loaded again is reported as missing: a picture that was loaded before is reported again (D15). |
