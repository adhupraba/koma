# koma-player

Koma's playback engine ([ADR-0012](../../docs/adr/0012-segment-based-playable-model.md), [ADR-0031](../../docs/adr/0031-concurrency-and-lifecycle.md),
[step 4 design](../../docs/superpowers/specs/2026-12-12-koma-player-step4-design.md)): it opens, plays, pauses and seeks, and names the picture to
show. It is being built in phase 1 step 4b; the engine itself follows.

## Public API
- `Player::new(opener, backend, on_event)` and `Player::with_video(opener, backend, video, on_event)` — start the engine,
  optionally with a [`HardwareDevice`](../koma-ffmpeg/README.md) and a shared `wgpu::Device` (`VideoConfig`) for staging
  software pictures and subtitles off the UI thread. `Player::command(Command)` asks for something and returns at once; the answers are `PlayerEvent`s,
  given to `on_event` on the engine's thread, which must not wait. `Command`, `PlayerState` and `PlayerEvent` are `koma-core`'s.
  Draw again also after `PlayerEvent::Subtitles`.
- `Player::frame_at(Instant) -> Picture` — the picture for the moment at which the display shows it. It never waits. `fresh` says whether it is another one,
  `staged` carries a pre-filled [`Slot`](../koma-render/README.md) on the first call for a staged software picture, `busy` that the caller should ask again soon,
  and `skipped` how many of this film came too late. `discontinuity` marks the first picture of another epoch than the picture before (a new film, a seek or a restart),
  and `elapsed` is the media time since the picture before within one epoch (zero at a discontinuity, for the first picture and when the picture is not another one). After `Stop`, and when another film opens, there is none until the next one arrives; after a seek the old one stays.
  `media` is the picture's `Playable` time. `subtitles` is the `SubtitleCanvas` to draw over it, `None` when nothing
  shows, and `fresh_subtitles` says that it is another thing than the last time, also when it is gone. `staged_subtitles` carries them in a pre-filled
  [`SubtitleSlot`](../koma-render/README.md) on the first call that sees them; without one (no staging device, no free buffer, or a new
  renderer) the caller uploads `subtitles` itself. Subtitles of
  another epoch than the picture are never given; `busy` is also set while their queue is in use.
- `Player::set_subtitle_output((width, height))` — the size in physical pixels of the surface the picture is shown in,
  which subtitles are drawn for; the video's display size until called. Giving the same size again changes nothing. `SubtitleCanvas` and `Rect` are `koma-subs`'s,
  exported here.
- `Player::defer_release() -> Option<ReleaseTicket>` — keeps the currently shown `VideoFrame` alive in `FrameQueue`'s pre-allocated
  in-flight ring until `ReleaseTicket::complete()` runs (for example from `wgpu::Queue::on_submitted_work_done`), so hardware surfaces
  never return to the decoder pool while the GPU is still reading them. Dropping an uncompleted ticket on shutdown releases cleanly too.
- `Opener` — turns a `VPath` and an `Interrupt` into a `RandomAccess`. It runs on the demux thread and may wait, but its reads should end when the interrupt
  is triggered.
- `playable(&[(VPath, MediaInfo)], &[Sidecar]) -> Result<Playable, PlayableError>` — one film from its files, played one after another. Each file plays whole: from its
  start time (a negative one counts as 0) for the length it claims, else for its longest stream, else for a day. Video, sound and subtitles
  give tracks, numbered from 0 in the order of the first file's streams; attached pictures and other streams give none. The n-th track of a kind in a later
  file continues the n-th of the first, or that part lacks the track.
  A `Sidecar` is a subtitle file the caller found next to the film (`path`, `language`, `title`, `forced`, `hearing_impaired`). Sidecars follow the
  embedded tracks with the next ids, are never the default, and are refused for a film of several files. The subtitle thread reads a selected sidecar.
  Languages from both become BCP 47 tags: `und`, also with subtags, and an empty tag give none; the whole string, or else the part before the first
  `-`, can be an ISO 639 code or an English name (`ger-CH` becomes `de-CH`), and a tag that is not known is kept in lower case. A trailing `-` is
  dropped. Matching a language must ignore case.
- `display_time(now, refresh_millihertz) -> Instant` — when a picture drawn at `now` is expected on the screen: one
  refresh period later, and that of 60 Hz when the monitor does not tell its rate. It is the moment to give `frame_at`.
- `source_frame(frame, sample_aspect) -> SourceFrame<'_>` — borrows a decoded [`VideoFrame`](../koma-ffmpeg/README.md)'s planes, colour description and
  HDR metadata for [`koma-render`](../koma-render/README.md) without copying; missing planes become empty slices with stride 0 so `SourceFrame::check`
  reports them. The video stream's `VideoInfo::sample_aspect_ratio` gives the sample aspect ratio (`(0, 1)` when unknown).
- `gpu_frame(frame, sample_aspect) -> Option<GpuFrame<'_>>` — borrows a hardware-decoded [`VideoFrame`](../koma-ffmpeg/README.md)'s zero-copy
  surface together with its colour and HDR metadata as a [`GpuFrame`](../koma-render/README.md), returning `None` for software or empty frames.
- `subtitle_image(canvas) -> SubtitleImage<'_>` — borrows a `SubtitleCanvas`'s pixels and size for
  [`Renderer::set_subtitles`](../koma-render/README.md) and `SubtitleStaging::write` without copying; the content box is the canvas's dirty box.
- `VideoView` — draws the pictures of a `Player` into a texture that a screen shows
  ([ADR-0025](../../docs/adr/0025-video-and-ui-composition.md)), one film after another, on the thread that submits to the `wgpu::Queue`.
  `new(device, queue, ambient)` takes the level of the glow. `set_renderer` takes a renderer made on another thread; without one, the first draw makes
  it. `film(sample_aspect)` begins a film, before the player gets the command that opens it. `draw(player, size, at) -> Drawn` draws when there is
  something new: call it after `PlayerEvent::Picture`, `State` and `Subtitles`, after a change of size and while `Drawn::again`, also without a film.
  `Drawn` also has a texture to show from now on (a new one for each film and size, once something is drawn into it) and the first error of each
  kind in a film. `set_playing` tells what the player
  does not: whether the film plays. `forget_film` lets go of the film and `end` of the renderer too.

## Internals
- `Player` is a handle: the engine thread runs `engine::Engine`, which gives the `Core` every message and the time, and performs its actions on the demux,
  video, sound and subtitle threads. It decides nothing. Every open, seek and track change gets new packet queues, so nothing of the old place is left in them.
- `view::VideoView` gives the renderer the subtitles only when they change, or when a failed draw has lost them. A hardware picture goes through
  `Player::draw_surface`, which draws it and keeps its surface until `on_submitted_work_done`; a software picture is uploaded, from its staging slot
  when it has one, and drawn. Dynamic peak is on, and no glass is drawn.
- `core::Core` takes every decision: an input and the time go in, actions come out. It knows no thread, device or clock, so its tests move the time themselves.
  The public state is never set. It follows from a few facts after each input (an error, what has arrived, whether the user paused, whether both lanes are
  ready), so no two of these can contradict the state. `film::Film` holds what is open, `lanes::Lanes` whether sound and picture are ready, and
  `output::Output` the sound device. A film starts with the first forced subtitle track in the language of its sound
  track, else the first default one, else none. Choosing subtitles starts no new epoch, and their delay and style hold
  from film to film.
- `PacketQueue` carries packets, the decoder of each part and the end of the data from the demux thread to one decoder thread. `FrameQueue` carries at most
  6 pictures of one epoch to the thread that shows them. Both swap packets and frames with spare ones, so nothing is allocated once enough are in use.
- `frames::choose` picks the picture: the last one that is due, and the first one of an epoch at once, also while paused. Damaged recordings hold pictures
  stamped far ahead; they are skipped, and hold up none of those behind them.
- `SharedClock` holds the clock that counts: the sound's (`koma-audio`'s `ClockReader`), or a `SystemClock` without sound. Each thread reads its own copy, a
  `LocalClock`, which looks for a newer one by trying the lock.
- `worker::spawn` runs a `Worker` on a thread of its own: it takes its commands, does a step, and parks when there is nothing to do. `Wake` lets one thread
  wake another that has parked. `Threads` starts them, so the player's tests can let all workers take turns on one thread.
- `DemuxWorker` fills the packet queues. It opens the file of the place asked for, finds the keyframe, hands each lane its decoder as a `Part`, and reads until
  a queue is full. The next file follows in the same queues.
- `subtitles::SubtitleStore` holds what the demux thread reads for subtitles: the packets of every subtitle track of the film, the font attachments, how each
  track is decoded in each part, and the video's geometry. Every demux thread gets a new one, so a replaced thread writes only into its old store. Packets,
  sources, fonts and geometry are locked apart, and nothing calls FFmpeg under a lock. Two limits are Koma's calls: **[Call]** 32 MiB of packets over all
  tracks (each counts its data, side data and 512 bytes; over it the packet farthest from the playhead goes, from unselected tracks first), and **[Call]**
  64 MiB of copied font attachments, taken in file order up to the first that does not fit. A packet read again after a seek is stored once: the same track,
  segment, time in its file, duration and bytes. Where a jump of the times now gives it another start, the new one replaces the old. Each `Go` sets the
  playhead before its packets arrive, so that a far seek does not lose them to a full store; after it the subtitle
  thread moves it, but never by a picture from before that `Go`.
- `subtitles::queue::CanvasQueue` carries at most two subtitle changes, each with its epoch and first picture time, to the thread that shows the
  pictures, and canvases back to be drawn in again: at most four canvases exist, 33 MB at 1920 × 1080 and
  133 MB at 3840 × 2160 ([render times](../../docs/testing/performance.md#step-6c-subtitle-render-time-2026-12-22)). That thread only tries the lock. Each change can also hold
  its canvas in an upload buffer (`SubtitleSlot`). Dropping one calls into `wgpu`, so the queue drops them after it has released its lock. `FrameQueue::upcoming` names the pictures to draw ahead for, and
  `set_follower` wakes the drawing thread when one comes or is taken. Switching off, closing a film, a track
  that fails and a crash of the thread clear the queue instead (`CanvasQueue::clear`): the next take removes what
  shows whatever the epoch of the picture, because the queue of pictures can be in another one by then. `subtitles::layout` gives the canvas size (the output, else the display size
  within `MAX_CANVAS_SIDE`) and the rectangle of the picture in it.
- `subtitles::worker::SubtitleWorker` draws the selected ASS, text, bitmap or sidecar track ahead of the pictures that wait, at the cue
  time (picture time minus the delay), and publishes a canvas only when it differs or has to be seen. It draws all of
  them again after a new epoch, track, delay, style, output size or video size, and after a line arrives that starts at
  or before the last picture drawn. ASS packets of the first part go to `libass` as they are, and those of later parts get
  a new `ReadOrder` (`part_order`); decoded text gets a `ReadOrder` of its own, and a line read again is fed once. With a staging device it copies each
  canvas into a buffer of a `koma_render::SubtitleStaging` ring before it publishes it; with every buffer in use the canvas goes without. The ring
  goes when no track is selected; it stays when the canvas size changes, and is remade only for a box that does not fit. A canvas or renderer that cannot be made is told once, and a new output size tries
  again; a track that cannot be decoded is told once. A decoded line without a
  duration shows for 5 s.
  PGS, VobSub and DVB tracks are drawn without `libass` (`subtitles::bitmap`): each picture is scaled from the size the
  decoder gives, else the video's coded size, into the rectangle of the picture on the canvas. A cue shows from the
  decoder's presentation time until its end, its packet's end or the next cue. The packets from 60 s before the first
  picture that can still be drawn to 1 s after the latest upcoming one, which counts no further than 10 s past that first
  one (**[Call]**), are decoded once each. A seek, a longer delay, a jump of more than 60 s forward, a packet that
  arrives among those decoded and one that now has another start flush the decoder and decode the window again (V-109);
  other redraws only compose again. Decoded pictures are kept up to **[Call]** 64 MiB; a cue over that shows nothing,
  and ends the one before.
  A film can have bitmaps in one part and text in another: the part of the picture on the screen decides.
  A sidecar is read whole through the `Opener`, at most 16 MiB (`koma_subs::text::MAX_TEXT_BYTES`), and decoded from
  its encoding. ASS and SSA files are loaded as they are; SRT, WebVTT, TTML and MicroDVD (at the video's frame rate,
  unless the file names one) are written as ASS in the viewer's style, and again after a style change. Its times are
  `Playable` times. A read that a command interrupts starts over at the next step. A file that cannot be used is told
  once and draws nothing. So is a file whose script is larger than `libass` takes (16 MiB): a non-ASS file as it is
  written, or an ASS or SSA file in a legacy encoding after its conversion to UTF-8.
- The engine starts the subtitle thread with the others and, with each new demux thread, hands it the film, its number
  and the new store before the delay, style and track. It keeps the output size for a thread that starts later and closes
  the film when everything halts. A change that has to be seen becomes `PlayerEvent::Subtitles`, not `Picture`, which
  would end a drag. A failure counts only with the current number, and the core tells it only for the selected track.
  A crash of the thread is an error like that of any other.
- `decode::Decoding` is the way from a packet queue through the decoder of each part, the same for sound and picture. A decoder gives its last frames before
  the next part begins. Damaged packets are skipped. 50 failures without a frame between them, over at least 30 s of the file, make the track count as
  broken, and its queue closes.
- `VideoWorker` sorts the pictures: those outside their part go, and after an exact seek the first one shown is the last one that begins at or before the
  place. During an exact seek the decoding skips non-reference frames (`VideoDecoder::set_skip_non_ref`) while every packet sent so far, the
  current one included, lies more than 1 s before the target; the reference that follows a B-picture is decoded first and ends skipping, so the seek
  lands on the exact target frame. When configured with a `wgpu::Device`, it stages software frames into an 8-slot
  `koma_render::Staging` ring off the UI thread (rebuilding only on format or size changes and falling back cleanly when full). A full queue makes it wait
  until the next picture is due.
- `AudioWorker` owns the sound device: it opens it paused, and cuts the sound to its part and to the place of a seek, inside a block too. Silence that the file
  says is there goes out 1 s at a time, so the sound clock runs on. Without a device it closes the packet queue, so the demux thread never waits for it.

## Invariants
- `VideoView` draws nothing without a film, and after `film` nothing until the first picture of another epoch: until the engine has handled `Stop`,
  the player still gives the picture of the film before. A seek of that film which was not drawn yet counts as another epoch until then.
- A draw without a film still asks the player for its picture. The player lets go of the picture it showed, and of its decoder surface, only when it
  is asked for one: after `Stop`, one more `draw` is needed, and again while `Drawn::again`, which it is when the queue of pictures was in use.
- The screen keeps its picture when the player's is gone, and when a draw into a new texture fails.
- `VideoView::forget_film` comes before the player stops or goes, so that the renderer holds no imported surface when FFmpeg frees its frame pool
  ([ADR-0066](../../docs/adr/0066-named-threads-instead-of-tokio.md)). It does not touch the texture, so a screen that still shows it keeps the last
  picture.
- Playback goes on without a sound device, by the system clock. Every play, seek and track change asks for the device again without waiting for it, and the
  sound joins at the same position when it answers. A device that fails three times in a row within a second of opening is left alone until then; the
  other threads then begin again at the position without sound, so the demux thread never waits for a sound queue that nobody takes. The sound thread
  closes the queue of every epoch it drops, and drops a device that does not wake.
- Each request for the device has a number, and answers to an older one count for nothing. Otherwise a late answer could pass a closed device off as open, and
  nothing would ever open it again.
- The position can lie beyond the duration, because the length a file claims can be wrong. Only what the viewer asks for and is told is limited to it.
- A demux thread that does not notice a new `Go` within 100 ms is replaced, as a blocked read cannot be ended. One that has never answered is not: it opens the
  file, which can take seconds, and another would wait just as long.
- A thread that panics, or cannot start, is an `Error`. The next play, seek or open starts it again; the others go on living. What a replaced demux thread
  still says or how it ends counts for nothing. A panic is caught at the thread's entry, and its end is told after the unwinding.
- A panic of the engine thread gives `on_event` an `Error(Failed)`; the player then takes no more commands, and a new one has to be made.
- Dropping the `Player` closes every mailbox and waits at most 100 ms for the threads, then up to 2 s for the video thread, and with a staging device
  the subtitle thread, to release GPU resources (`Staging` and `SubtitleStaging` buffers and hardware decoders). A sidecar read that hangs in the system
  therefore delays closing by 2 s when subtitles are staged. A thread that hangs in a call of the system is left to the end of the process.
- The sound device is suspended after 5 s in `Paused`, `Ended` or `Error`, but never while playback waits for data: nothing would wake it then.
- A command and the interrupt that ends a read change under one lock, and the thread clears the interrupt when it takes the commands. So no interrupt is
  lost, and none hits the work that follows.
- MPEG-TS has no index, and FFmpeg counts each of its packets as a keyframe: a seek lands on the last packet before the place. `File::keyframe_before` then
  looks for a real keyframe from 2, 5 and 10 s before it. Its times can also jump in the middle; `Times::close` takes a step of more than 10 s out. The
  length FFmpeg gives includes the jump, so a place asked for can lie inside it; what follows the jump then plays from that place.
- FFmpeg refuses every seek in some damaged files that it can still read, an MP4 without the index of its pictures for one. `File::read_to` then opens the
  file anew and reads up to the place, and keeps only the last keyframe and 10 s of sound.
- One wrong time changes neither where the data ends nor whether a part is over: the end goes back when the times do, and two packets in a row have to be far
  past the end of a part.
- Subtitle packets met while a seek searches for its place are set aside, not held back, and never end the search. They do not count when reading waits,
  and their times are closed with a copy of the jump correction, so they never move it. What waits there is bounded like the store, the oldest going first,
  and a new search drops what an interrupted one left.
- A subtitle packet whose buffer is more than 512 bytes larger than its data gets a buffer of its own, so that what it counts covers what it keeps.
- A queue that is full waits only while the other one has something. Otherwise it grows to 128 MiB, and then playback goes on without the empty lane: silence
  for the sound, and `Level::Absent` for the picture, after which running dry does not stop playback until there are pictures again.
- The thread that shows pictures never waits for a picture: `FrameQueue::take` and `LocalClock::position` only try the lock, and the picture or the clock
  stays when another thread holds it. `Shown::busy` then says to ask again, because a paused player draws a new picture only once. Only
  `Player::defer_release` and the completion of a `ReleaseTicket` wait for the lock, briefly. Locks guard moves of a few pointers, and one that a panic
  poisoned still opens.
- With a hidden window nobody takes pictures. The video thread then drops those that are over with `FrameQueue::trim`, so the sound goes on.
- A spare packet holds no data, and `Load` counts side data too, so a queue's memory is what its `Load` says. Frames may hold their last picture: up to 6 waiting,
  1 shown, 2 on the video thread, and hardware frames held in the in-flight ring until their GPU submission completes; a seek lets go of them. A spare frame
  keeps its last hardware surface until it is used again, so the decoder's pool counts every frame ever in use at once: `EXTRA_HW_FRAMES` is 14 (6 waiting,
  1 shown, 3 in flight, 2 on the video thread and a margin of 2).
- The length a file claims can be wrong, so it only fills the timeline: the last file plays to the end of its data.
- Chapters are sorted and moved into Playable time. One that starts before the file's first picture starts with it, because many files begin a little after
  zero while their first chapter starts at zero; of several, the last one counts, which is playing there. One at or after the end is left out, and of two at
  the same time the first listed counts.
- No time a file claims can overflow: sums stop at the last `MediaTime`, and `Playable::new` refuses what is then too long or empty.

## Trying it by hand
`cargo run --release -p koma-player --example play -- <file> [--hw] [--speed THOUSANDTHS] [--seek SECONDS]... [--scrub SECONDS]...` plays a file without a window on
the system's sound device and prints the states, how long opening, seeking and dragging took, and how often playback waited. Pass `--hw` to open the
shared GPU hardware decoder (Vulkan Video or VA-API on Linux). Results:
[performance](../../docs/testing/performance.md#results).

## Testing
`cargo test -p koma-player`, with the library path from `cargo xtask ffmpeg env`. The clips are those of `koma-ffmpeg`
([sample media](../../docs/testing/sample-media.md)). The tests of `player` run all workers on one thread with a time of their own, so they say the same on a
slow machine; only hanging, closing and waking each other is tried with real threads. Tests ask a `Wake` whether it was
used (`worker::tests::was_woken`) and do not decide a wake-up by timing a park: `thread::park_timeout` may return early with no wake-up, as the standard library
documents, and a test that timed it failed on Windows in CI (2026-12-23). Nor do they limit how often that happens: a worker that should have rested for an hour made
183 steps within about 30 ms there (2026-12-23), so that a thread rests between its turns is tried with `worker::take_turns` and a rest that only takes notes. A property test sends the core random events: 64 sequences by
default, because mutation testing repeats them, so run it with `PROPTEST_CASES=300000` and `--release` (12 s) after a change to `core`.

The tests that need a GPU take it from `test_media::shared_gpu()`, which opens one device for the whole test binary and lends it to one test at a time.
They wait with `poll(wait_indefinitely)` and set no deadline of their own, because a software GPU can take seconds for one wait.
They must not call `open_device()` themselves: a second Vulkan instance can crash the loader
([ADR-0057](../../docs/adr/0057-one-test-device-from-open-device.md)).
A test that holds a queue while it draws first asserts that the draw cannot wait for it: a test that hangs with the shared GPU holds up every other
GPU test, and a mutant then shows as a timeout in one run and as caught in another, by which test got the GPU first (2027-01-02).
The tests of `view` share one renderer too, and draw a fake hardware surface through a fake in place of `Renderer::draw_gpu`, because such a surface
must never reach a driver.
