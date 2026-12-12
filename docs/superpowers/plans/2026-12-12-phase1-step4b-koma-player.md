# Phase 1 step 4b — `koma-player` — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `koma-player` opens a local file, plays its sound, names the picture to show at any instant, and answers play, pause, seek,
scrub, speed, volume, delay, track change and stop at once, also when the source hangs.

**Architecture:** One pure `Core` decides everything: inputs go in with the time, actions come out. The engine thread performs the
actions. Three worker threads demux, decode video and decode sound, and hand packets and pictures on through small shared queues.

**Tech Stack:** Rust 1.95.0; `koma-core`, `koma-ffmpeg`, `koma-audio`; `thiserror` 2; `proptest` (dev). No new dependency.

**Spec:** [step 4 design](../specs/2026-12-12-koma-player-step4-design.md), sections "koma-player", "Output", "Fixes in earlier crates"
and "Changes made with plan 4b"; ADR-0012, 0031, 0040.

## Global Constraints
- `#![forbid(unsafe_code)]` in `koma-player`; no panics in non-test code; error messages carry no user data (ADR-0028).
- `Core`, the picture choice and the clocks take the time as a parameter and never read a clock, sleep or touch a thread.
- `Player::frame_at` never waits: it uses `try_lock` and keeps the current picture when that fails.
- Stop, seek and close complete within 100 ms on a source that blocks (ADR-0031).
- Nothing allocates per packet, picture or sound block once playback runs, apart from what FFmpeg allocates itself.
- Locks guard only moves of a few pointers. No lock is held while decoding, reading, or calling out.
- 100 % lines and regions, no missed and no timed-out mutants; no sleeps and no sound device in tests. Tests bound every loop and every
  wait (`recv_timeout`, 5 s).
- Commits per AGENTS.md §6. Five pull requests because of the mutation budget of 600 s, which macOS and Windows reach at about 2.5 times the local time: 4b-1 is Tasks 1 to 5, 4b-2
  is Tasks 6 and 7, 4b-3 is the worker and Task 9, 4b-4 is the rest of Task 8 with what the review of #31 added for damaged files, and 4b-5 is Tasks 10 to 12 (split
  into seven on 2026-12-13, when Tasks 8 and 9 together took 915 s on Windows; regrouped into five the same day, when CI split the mutants in two shards,
  [ADR-0041](../../adr/0041-mutation-gate-shards.md)). Each ends with `cargo xtask ci --base origin/main`, a whole-branch review and its record on the pull request.

## Review Focus
1. **The length in the file is wrong.** A cut-off download ends where its data ends, not after hours of silence; a file that runs longer than
   it says plays to its real end. (Tasks 3, 7 and 8)
2. **Nobody asks for pictures,** because the window is minimised. The sound goes on, and the first picture after restoring is the current one. (Tasks 4 and 9)
3. **The sound device goes away while playing.** The picture goes on, on the next device or without sound. (Tasks 7 and 11)
4. **Many seeks in a row,** by dragging or by holding a key. The picture keeps following, and the last place asked for wins. (Task 7)
5. **One track cannot be played,** for example an unknown video codec. The rest plays, and an event names the track. (Tasks 7 and 8)

**Task procedure:** write the tests named in the task, see them fail, implement, run `cargo xtask ci`, tick the boxes, commit.

## Files of `crates/koma-player/src`

| File | Holds |
|---|---|
| `resolve.rs` | media information to a `Playable` |
| `packets.rs` | the packet queue between the demux thread and a decoder |
| `frames.rs` | the picture queue and the choice of the picture (frame scheduler) |
| `clock.rs` | the system clock, and the clock all threads share |
| `core.rs`, `core/film.rs`, `core/lanes.rs`, `core/output.rs` | the state machine; what is open; readiness of sound and picture; the sound device |
| `worker.rs` | mailbox, wake-up, thread loop, panic catch |
| `demux.rs`, `video.rs`, `audio.rs` | the three workers |
| `engine.rs`, `player.rs` | the engine thread; the public handle |
| `test_media.rs` | clips of `koma-ffmpeg/tests/media`, sources that block or hang, the fake sound backend |

## Pull request 4b-1: groundwork

### Task 1: the player's vocabulary
**Files:** Create `crates/koma-core/src/playback.rs`. Move `Speed` there from `crates/koma-audio/src/tempo.rs`; `koma-audio` re-exports it.

**Produces (in `koma-core`):**
```rust
pub enum Command {
    Open { playable: Playable, at: MediaTime, paused: bool },
    Play, Pause, Stop,
    Seek(MediaTime),            // accurate
    Scrub(MediaTime),           // keyframe, silent, until the next Seek
    SetSpeed(Speed),
    SetVolume(u8),              // percent, more than 100 counts as 100
    SetBoost(u16),              // extra percent, more than 300 counts as 300
    SetAudioDelay(MediaTime),
    SelectTrack { kind: TrackKind, id: Option<TrackId> },
}
pub enum PlayerState { Idle, Opening, Buffering, Playing, Paused, Seeking, Ended, Error(PlaybackError) }
pub enum PlayerEvent {
    State(PlayerState),
    Position(MediaTime),
    Tracks { video: Option<TrackId>, audio: Option<TrackId> },
    Picture,                    // the first picture after an open or a seek is ready: draw once
    TrackFailed { id: TrackId, error: PlaybackError },
    SoundOutput { available: bool },
}
#[non_exhaustive]
pub enum PlaybackError { Source(SourceError), InvalidData, UnsupportedCodec, LimitExceeded, NothingToPlay, Failed }
pub fn gain(volume: u8, boost: u16) -> f32;   // volume / 100 × (1 + boost / 100)
```
- [x] **Tests:** `gain(100, 0) == 1.0`, `gain(50, 0) == 0.5`, `gain(100, 300) == 4.0`, `gain(0, 300) == 0.0`, `gain(255, 999) == 4.0`; every
  `PlaybackError` has a message; the existing `Speed` tests move along.
- [x] **Implement. Commit** `feat(core): add player commands and events`.

### Task 2: repairs the player needs
**Files:** Modify `crates/koma-core/src/{media.rs,source.rs}`, `crates/koma-ffmpeg/src/{io.rs,ffi/frame.rs}`, `crates/koma-audio/src/{writer.rs,device.rs,cpal_output.rs}`.

**Produces:**
- `PixelFormat::plane_row_bytes(self, plane: usize, width: u32) -> Option<usize>` (4:2:0 and 4:2:2 chroma rounds up).
- `VideoFrame::plane`: `data` is stride × (rows − 1) + the visible bytes of a row.
- `SourceError::Panicked` ("the source crashed", in `koma-core`): `Reader::read` stores it before it calls the source and puts the former error back after.
- `Writer::buffered(&self) -> Duration`: how long the sound that is made and not yet taken plays.
- In `koma-audio`, implemented by `CpalBackend`, which connects anew in each `device` call, because an old connection can be dead:
```rust
pub trait Backend: Send {
    fn device(&mut self) -> Result<DeviceInfo, OutputError>;
    fn open(&mut self, plan: &StreamPlan, renderer: Renderer, origin: Instant,
            ended: Box<dyn FnOnce(OutputError) + Send>) -> Result<Box<dyn Stream>, OutputError>;
}
pub trait Stream: Send { fn play(&self) -> Result<(), OutputError>; fn suspend(&self) -> Result<(), OutputError>; }
```
  (`cpal` 0.18.2 asserts that its streams are `Send` on every host; read 2026-12-12.)
- [x] **Tests:** `Yuv420p.plane_row_bytes(1, 321) == Some(161)`, `Yuv422p10.plane_row_bytes(1, 320) == Some(320)`, `Other` and plane 3 give `None`; a
  frame whose buffer ends right after the last visible byte gives a plane, and one byte less gives `None`; a source that panics while
  probing makes `open` fail and one that panics in `read_packet` gives `Source(Panicked)`, not the end of the file; an error stored earlier survives a good read;
  `buffered` is 0 after `pipe`, 100 ms after 100 ms written at 1×, 50 ms after those at 2×, and shrinks as `Renderer::render` takes frames.
- [x] Remove the two repaired findings from `docs/progress.md`. **Commit** `fix(ffmpeg): show cropped frames and source panics`, then `feat(audio): add the backend trait`.

### Task 3: the crate and the Playable of a file
**Files:** Create `crates/koma-player/{Cargo.toml,README.md,src/lib.rs,src/resolve.rs,src/test_media.rs}`. Modify the workspace manifest.

**Produces:** `pub fn playable(parts: &[(VPath, MediaInfo)]) -> Result<Playable, PlayableError>`; `pub(crate) fn runs_to_end(info: &MediaInfo, end: MediaTime) -> bool`,
true when `end` is at or after the end the file claims, or the file claims none.

- [x] **Tests:** a segment runs from the container's start time (negative counts as 0) for its duration; without one, for the longest stream's duration; without any, for 24 h
  **[Call]** (the demux thread ends at the real end); attached pictures and `Other` streams give no track; ids count from 0 in stream order; in later parts the
  n-th track of a kind matches the n-th of the first part, else `None`; chapters move into Playable time, sorted; one before the start moves to it, and those past the end or at the same time as another are left
  out; no parts is `NoSegments`; the MP4, TS and MKV clips give the expected tracks; `runs_to_end` at, before and after the claimed end.
- [x] **Implement. Commit** `feat(player): build a playable from files`.

### Task 4: the queues
**Files:** Create `src/packets.rs`, `src/frames.rs`, `src/worker.rs` (only `Wake`).

**Produces:**
```rust
#[derive(Clone, Default)] pub(crate) struct Wake(Arc<OnceLock<Thread>>);   // register() at the thread's entry, notify() unparks

/// What a decoder needs to know about a segment. Times are Playable time.
pub(crate) struct Part<D> { pub decoder: D, pub shift: i64, pub start: MediaTime, pub end: Option<MediaTime> }
pub(crate) enum Item<D> { Part(Box<Part<D>>), Packet, Quiet { until: MediaTime }, End { until: MediaTime } }   // Quiet: no sound up to there
pub(crate) struct Load { pub packets: usize, pub bytes: usize, pub length: Duration }
impl<D> PacketQueue<D> {            // shared in an Arc; a Mutex<VecDeque> with spare packets
    pub fn new(producer: Wake, consumer: Wake) -> Self;
    pub fn push(&self, packet: &mut Packet, time: MediaTime) -> Result<(), FfmpegError>;  // swaps it for a spare one
    pub fn push_item(&self, item: Item<D>);
    pub fn pop(&self, packet: &mut Packet) -> Option<Item<D>>;   // Item::Packet: its data is now in `packet`
    pub fn load(&self) -> Load;
}
pub(crate) const ROOM: usize = 6;
impl FrameQueue {                   // shared in an Arc; a Mutex with the queue and spare frames
    pub fn new() -> Self;
    pub fn set_producer(&self, producer: Wake);                  // the video thread, also a new one after a crash
    pub fn restart(&self, epoch: u32);                           // drops what waits
    pub fn push(&self, frame: &mut VideoFrame, media: MediaTime) -> Result<bool, FfmpegError>;    // false: full
    pub fn trim(&self, heard: Position) -> Option<MediaTime>;    // drops pictures whose successor is due; when the next one will be
    pub fn len(&self) -> usize;
    pub fn take(&self, shown: &mut Shown, clock: Option<Position>) -> u64;   // consumer; the number skipped
}
pub(crate) struct Shown { pub frame: Option<VideoFrame>, pub epoch: u32, pub media: MediaTime, pub fresh: bool }
fn choose(epoch: u32, waiting: impl ExactSizeIterator<Item = MediaTime>, shown: Option<u32>, clock: Option<Position>) -> usize;  // how many to take; the last is shown
```
A packet counts its data plus 512 bytes **[Call]**, so a file of tiny packets is bounded too. `length` is the last pushed time minus the first waiting one.

- [x] **Tests, packets:** order is kept across parts, packets and the end; data survives the swap; after 10 rounds of push and pop no new packet is made (count the
  spares); bytes and length after each step; times that step back give length 0; the consumer is woken by a push and the producer by a pop.
- [x] **Tests, `choose`** (epoch, time in ms): the last due picture is taken and the ones before skipped; none due keeps the current one; a picture due exactly now is
  taken; the first picture of a new epoch is taken at once with the clock at `None`, in the old epoch, or before it; the second one waits until the clock reports the new epoch.
- [x] **Tests, frames:** a seventh push returns `false` and leaves the frame with the caller; `take` with the lock held elsewhere changes nothing and returns at once;
  after `restart` the picture shown stays until the next push; the replaced picture is used again; with nobody taking, `trim` makes room as the clock moves and never drops the picture that is due (Review Focus 2).
- [x] **Implement. Commit** `feat(player): add the packet and frame queues`.

### Task 5: the clocks
**Files:** Create `src/clock.rs`.

**Produces:**
```rust
#[derive(Clone, Copy, PartialEq, Debug)] pub(crate) struct SystemClock { /* epoch, media, since: Option<i64>, speed */ }
impl SystemClock {
    pub fn new(epoch: u32, media: MediaTime, speed: Speed) -> Self;     // stands still
    pub fn run(&mut self, at: i64, running: bool);
    pub fn set_speed(&mut self, at: i64, speed: Speed);
    pub fn position(&self, at: i64) -> Position;
}
#[derive(Clone)] pub(crate) enum Clock { System(SystemClock), Sound(ClockReader) }
pub(crate) struct SharedClock;      // Mutex<(version, Clock)>: set(&self, Clock)
pub(crate) struct LocalClock;       // new(Arc<SharedClock>), position(&mut self, at: i64) -> Option<Position>
```
`LocalClock` looks for a new version with `try_lock` and otherwise uses its own copy, so the UI thread never waits.

- [x] **Tests:** stands still until `run`; 1 s later at 1.5× it is 1.5 s further; a change of speed and a pause keep the position; a second `run(true)` changes nothing; an instant before
  the start gives the start; `i64::MAX` does not overflow; a `LocalClock` follows `set`, and gives the old clock while the lock is held.
- [x] **Implement.** README, progress, glossary (part; lane comes with Task 6). Gate; review; **pull request 4b-1**.

## Pull request 4b-2: the core

### Task 6: states, readiness, play and pause
**Files:** Create `src/core.rs`, `src/core/lanes.rs`.

**Produces:**
```rust
pub(crate) struct Now { pub at: i64, pub heard: Option<Position>, pub finished: bool }   // the sound clock, read by the engine
pub(crate) enum Lane { Video, Audio }
pub(crate) enum Level { Arrived, Ready, Starved, Ended, Broken(PlaybackError) }
pub(crate) enum Then { Finish, Continue(MediaTime), Fail(PlaybackError) }
pub(crate) enum Input {
    Command(Command),
    Taken { epoch: u32 },                                 // the demux thread has the last Go
    Level { epoch: u32, lane: Lane, level: Level },
    Read { epoch: u32, until: MediaTime, then: Then },    // the demux thread read all there is
    Output { device: u32, result: Result<(), OutputError> },   // Ok: it has opened or is awake again; `device` is the request's number
    OutputLost { device: u32 },
    Crashed, Tick,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Go { pub epoch: u32, pub to: MediaTime, pub exact: bool, pub video: Option<TrackId>, pub audio: Option<TrackId> }
pub(crate) enum Action {
    Replace(Arc<Playable>),        // a new demux thread; the old one ends by itself
    Go(Go), Halt, OpenOutput(u32), Suspend, Resume, Run(bool),
    Speed(Speed), Gain(f32), Delay(MediaTime),
    Clock(Option<SystemClock>),    // None: the sound is the clock
    Tell(PlayerEvent),
}
impl Core {
    pub fn new() -> Core;
    pub fn handle(&mut self, now: &Now, input: Input, out: &mut Vec<Action>);
    pub fn deadline(&self) -> Option<i64>;                // when to send the next Tick
}
```
**Rules.** The public state follows from a few facts, in this order, and `Tell(State)` goes out only when it changes:

| Condition | State |
|---|---|
| an error | `Error` |
| nothing open | `Idle` |
| everything heard and `Then::Finish` | `Ended` |
| scrubbing, or nothing has arrived in this epoch | `Opening` for the first epoch of a Playable, else `Seeking` |
| the user paused | `Paused` |
| a lane is not ready | `Buffering` |
| otherwise | `Playing` |

- Arrived: the video lane's first picture; without a video lane, the sound is ready. A lane that ended or broke counts as ready.
- `Run(true)` goes out on entering `Playing` and `Run(false)` on leaving it. Sound counts as ready only while the device is awake.
- An input with an older epoch does nothing. `Open` sends `Replace`, `OpenOutput` (with a sound track, unless the device is open), `Go`.
- The sound is the clock while its lane is on and the device has answered `Output(Ok)`. Before that and without it the system clock is, and it stands still at the target until `Playing`. `Clock` goes out with each `Go` and on each change.
- Tracks at open: the first one marked default of each kind, else the first. Subtitles are ignored until step 6.
- The position is `heard` when its epoch is the current one, else the target, limited to 0 and the duration. It is told with each `Go`, four times a second while `Playing`, and at the end.
- After 5 s in `Paused`, `Ended` or `Error`, `Suspend`; not while `Buffering`, since nothing would wake the device then. `Play` and every `Go` with sound then send `Resume` first and wait for `Output(Ok)`.

- [x] **Tests:** one per row of the table and per rule above; `Starved` while playing gives `Run(false)` and `Buffering`, and `Ready` gives `Playing` again; pause during `Opening` ends in
  `Paused` with the picture there; two lanes become ready in either order; a file with sound only and one with video only reach `Playing`; no track at all is `Error(NothingToPlay)`; speed, volume
  and delay set before `Open` hold after it; `Stop` gives `Halt` and `Idle` from every state; commands other than `Open` and the settings do nothing in `Idle`.
- [x] **Implement. Commit** `feat(player): add the engine core`.

### Task 7: seeks, ends and faults
**Files:** Modify `src/core.rs`, `src/core/lanes.rs`. Create `src/core/film.rs`, `src/core/output.rs`.

**Rules:**
- `Seek` sends `Go` with a new epoch at once. `Scrub` sends one without sound and with `exact: false`; while its picture has not arrived, only the newest later `Scrub` is
  kept and sent on arrival, so fast dragging still shows pictures. `Seek` ends the scrub and drops a kept one. Without a video lane a `Scrub` only moves the position.
- `SelectTrack` is an exact `Go` to the current position; the same track again does nothing.
- No `Taken` within 100 ms of a `Go`: `Replace` and the same `Go` with a new epoch. Not while the thread has never answered, since it then opens the file and another would wait just as long. A `Taken` of an older `Go` starts the 100 ms again.
- The end is reached when every lane has ended and the sound clock is `finished`, or without sound the system clock has reached `until`. Then `Finish` gives `Ended`, `Continue(t)` an exact
  `Go` to `t`, `Fail(e)` gives `Error(e)`; a `Fail` before anything arrived gives the error at once. `Play` after the end starts at 0. `Play` or `Seek` after an error tries again at the position.
- `Broken` switches the lane off for this epoch and tells `TrackFailed`; when no lane is left, `Error`.
- `Output(Err)`: the sound lane is off, the system clock goes on from the position, and `SoundOutput { available: false }` is told once. `OutputLost`: `OpenOutput` and an exact `Go` to the position. With the output
  failed, every `Play`, `Seek` and `SelectTrack` tries `OpenOutput` again; success tells `available: true`. No answer from the device within 2 s **[Call]** counts as `Output(Err)`; a late `Ok`
  gives an exact `Go` to the position, so the sound joins at once. A device lost three times in a row within a second of its `Ok` counts as `Output(Err)`, because trying on would never end.
- `Crashed`: `Halt` and `Error(Failed)`.
- Found by the review of 4b-2: an answer of an older device request does nothing, and a device lost before its answer counts as lost. The core's own `Go`s and the clock are not limited to the duration, so a film
  that is longer than it claims goes on there. With a broken picture and no device the sound is still read, to find the end. Holding a seek key sends `Scrub`s and then a `Seek`, like dragging.

- [x] **Tests:** one per rule; a hundred `Scrub`s in one epoch give two `Go`s, the last with the last target; `Seek` right after `Scrub` wins; a seek past the end goes to the duration; a picture-less
  wait ends by `Broken`; `until` before the Playable's end ends there (Review Focus 1); `OutputLost` while paused stays paused; `OutputLost` twice; a property test with random input sequences: `Run(true)` only in
  `Playing`, epochs only rise, nothing after `Stop` until `Open`, `deadline` never lies behind `now` after a `Tick`, and no input changes anything through an old epoch.
- [x] **Implement. Commit** `feat(player): decide seeks, ends and faults`. Gate; review; **pull request 4b-2**.

## Pull requests 4b-3 to 4b-5: the threads

### Task 8: workers and the demux thread
**Files:** Modify `src/worker.rs`. Create `src/demux.rs`.

**Produces:**
```rust
pub(crate) enum Step { Busy, Wait(Duration) }
pub(crate) trait Worker { type Command: Send; fn command(&mut self, command: Self::Command); fn step(&mut self) -> Step; }
pub(crate) struct Handle<C>;        // send(&self, C); wake() -> Wake; dropping it ends the thread
pub(crate) fn spawn<W: Worker>(name: &str, interrupt: Interrupt, build: impl FnOnce(Wake) -> W + Send + 'static,
                               gone: impl FnOnce(bool) + Send + 'static) -> io::Result<Handle<W::Command>>;   // gone(panicked)

pub type Opener = Arc<dyn Fn(&VPath, Interrupt) -> Result<Box<dyn RandomAccess>, SourceError> + Send + Sync>;
pub(crate) struct Feed { pub go: Go, pub video: Arc<PacketQueue<VideoDecoder>>, pub audio: Arc<PacketQueue<AudioDecoder>> }
impl DemuxWorker { pub fn new(playable: Arc<Playable>, opener: Opener, interrupt: Interrupt, tell: impl Fn(Input) + Send + 'static) -> Self; }  // Command = Feed
```
- The mailbox is a mutex. `send` adds the command **and triggers the interrupt under the lock**; the thread takes all commands **and clears it under the same lock**. So no trigger is lost and none hits
  the wrong work. Dropping the handle closes the mailbox the same way.
- The thread takes commands before every step, and parks for at most the time the step gave.
- `Taken` is told at once, but by a new thread only when its file is open, so that a slow disk does not get one thread after the other. A `Go` can lie beyond the duration (`Playable::locate` limits it).
- **A `Go`:** opens the segment's file unless it is open; seeks to the target, or 100 ms before it without video (decoders need a run-up) **[Call]**, or not at all at
  the start of a file just opened; opens the decoders and pushes each lane's `Part`.
- **No keyframe at the target** (MPEG-TS): packets are held back until the first video packet. If that is not a keyframe, an exact `Go` looks for a keyframe at or before the target from 0, 2, 5 and
  10 s earlier **[Call]**, seeks there again and skips video up to it; if there is none, it decodes from the target. A scrub skips video to the next keyframe.
- **Room:** reading waits while a lane holds 16 MiB or 10 s, unless another lane is empty; then up to 128 MiB, after which playback goes on without
  the empty lane: sound gets `Quiet` up to the time read so far, and video is told as `Ready`.
- **The end of a segment:** the next file's decoder follows as a `Part` in the same queue. The last segment plays to the real end of the data when `runs_to_end`. When a part ends more than 2 s early, or the next part lacks a track
  that plays, the lanes end and `Read` says `Continue(start of the next part)`.
- The times of all streams can jump together in the middle of an MPEG-TS recording. The jump is closed here (design, "Sound that does not cover the picture"): a step of more than 10 s **[Call]** against the stream's own last packet moves all later times.
- A read error, also one while opening or seeking, ends the lanes at what was read and says `Fail`. The file is then closed, so the next `Go` opens and seeks it anew. A decoder that does not open is `Broken` for its lane. `Interrupted` is never an error: a newer command is waiting.

- [x] **Tests, worker:** commands come before steps and in order; a panic reaches `gone(true)`; dropping the handle ends a parked thread; 100,000 sends from another thread: each is taken with the flag
  clear, and a trigger after the last take is still set.
- [x] **Tests, demux** (calling `step` directly): the MP4 clip gives each lane a `Part`, its packets in order and `End`; a seek to 1.5 s starts at the keyframe at 1 s; the TS clip seeked exactly to its 1.5 s decodes to a picture
  at the target; two parts give two `Part`s and rising times; a file cut in the middle says `Finish` with `until` at its last data, and as a first part `Continue`; a `Playable` whose
  end is 1 s too early still gives every packet (Review Focus 1); a full lane waits and goes on after a pop; a full lane beside an empty one goes on to 128 MiB and then gives `Quiet` or `Ready` (test with tiny limits passed in); an
  unsupported codec is `Broken` for one lane only (Review Focus 5); a missing file says `Fail(Source(NotFound))`; a blocking source returns to the mailbox when interrupted.
- [x] **Implement. Commit** `feat(player): demux on a thread of its own`.

### Task 9: the video thread
**Files:** Create `src/video.rs`.

**Produces:** `VideoWorker::new(frames: Arc<FrameQueue>, clock: LocalClock, now: TimeSource, tell)`; `enum VideoCommand { Attach { epoch: u32, queue: Arc<PacketQueue<VideoDecoder>>, from: Option<MediaTime> }, Detach }`;
`pub(crate) type TimeSource = Arc<dyn Fn() -> i64 + Send + Sync>`.

- `Attach` drops everything of the old epoch, also a picture that waits for room. `from` is the target of an exact seek: the last picture at or before it is the first one shown, so the thread keeps
  a candidate and passes it on when a later picture comes or the stream ends.
- A picture without a time follows the one before by its duration, or 40 ms **[Call]**. Pictures at or after the part's end are dropped.
- With the queue full it trims by the clock, and waits until the next picture is due, at most 1 s. With no packets it waits for the producer.
- Wrong times, as in damaged recordings: the queue shows the last due picture, so a few pictures stamped far ahead hold up nothing. When the queue is full of them, the picture in hand is due and none
  of those waiting is; they then go, and it takes their place.
- `Arrived` after the first picture, `Ready` after two or at the end, `Starved` when pictures and packets have run out before the end, `Ended` at the end, `Broken` after 50 failed packets in a row that span at least 30 s **[Call]** (the span was added after the review, 2026-12-13: 50 packets alone are 1 to 2 s).

- [x] **Tests:** the MP4 clip gives 50 pictures with rising times; an exact start at 1.5 s first gives the picture at 1.48 s; at the clip's last picture, at 0 and between two pictures likewise; a start without target begins at the
  keyframe; a change of parts loses no picture; `Attach` while full takes effect without a `take`; with a running clock and nobody taking, all 50 pictures pass through and the last one waits (Review Focus 2); each level is told once and in
  order; damaged packets are skipped and 50 in a row are `Broken`.
- [x] **Implement. Commit** `feat(player): decode video on its own thread`.

### Task 10: the sound thread
**Files:** Create `src/audio.rs`.

**Produces:** `AudioWorker::new(backend: Box<dyn Backend>, origin: Instant, tell)`; `enum AudioCommand { Open(u32), Close, Attach { epoch: u32, queue: Arc<PacketQueue<AudioDecoder>>, from: MediaTime }, Detach, Speed(Speed), Suspend, Resume }`;
it tells the engine's `Message` (Task 11; define the enum here). `FakeBackend` in `test_media.rs`: the test calls `play(Duration)` to run the callback, `lose()`, and sets what `device` and `open` answer.

- `Open`: device, plan, `pipe`, paused `Controls`, stream, `play`, then `Message::Sound`. `ended` tells `OutputLost` with the number from `Open`. `Resume` tells `Output(Ok)` when `play` has returned.
- `Attach` flushes the writer to `from` and cuts what lies before it, inside a block too.
- `Quiet` writes empty blocks stamped 1 s apart up to its time, because the writer fills gaps of up to 2 s at once.
- `set_source` only when the rate, the channel count or the positions change, and only after `drain` returned `true`. An unsupported rate is `Broken`.
- `Ready` from 100 ms in the writer or at the end; `Starved` at 0 before the end. A full ring waits 50 ms **[Call]**, an empty packet queue 10 ms while sound runs out, a suspended device 1 s.
- Without an output the packets are dropped, so the demux thread is never held up.

- [x] **Tests:** the FLAC clip comes out of the fake device bit-exact at 48 kHz stereo; an exact start at 0.5 s gives the 24,001st frame first; the second part follows without a gap; `End` gives silence up to `until` and then
  `is_finished`; `Quiet` of 60 s keeps the clock moving for 60 s, and sound that comes back after it is at its place; a change from 5.1 to stereo in the middle keeps the length; `Open` that fails drops packets; a lost device is told once; `Speed` reaches the clock; damaged packets leave silence of their length.
- [x] **Implement. Commit** `feat(player): decode sound on its own thread`.

### Task 11: the engine and the player
**Files:** Create `src/engine.rs`, `src/player.rs`.

**Produces:**
```rust
impl Player {
    pub fn new(opener: Opener, backend: Box<dyn Backend>, on_event: impl FnMut(PlayerEvent) + Send + 'static) -> io::Result<Player>;
    pub fn command(&self, command: Command);
    pub fn frame_at(&mut self, at: Instant) -> Picture<'_>;
}
pub struct Picture<'a> { pub frame: Option<&'a VideoFrame>, pub fresh: bool, pub busy: bool, pub skipped: u64 }   // skipped since the open
```
- `Engine` is a `Worker` too, with `enum Message { Input(Input), Sound { device: u32, reader: ClockReader, controls: Controls } }`: `Sound` keeps the two and becomes `Output(Ok)`. Messages arrive in its mailbox, and `step` sends `Tick` at `deadline` and waits until the next one. It performs each `Action` and decides nothing.
  All waiting messages come before a `Tick`, so that no answer is overtaken by its own deadline. `Crashed` from a demux thread that was replaced does nothing.
- After `Stop`, and when another film opens, the last picture goes; after a seek it stays until the next one. `PlayerEvent::Picture` asks for one draw, so `Picture` also says when the queue was in use
  (`Shown::busy`) and the caller has to ask again.
- `Go` makes new packet queues and sends them to the demux and decoder threads, so nothing of an old epoch is left in them. `Replace` drops the demux handle and starts a new thread without waiting for the old one.
- The sound and video threads start at the first `Open` and again after `Crashed`. `Controls::has_failed` is looked at on each tick and counts as `OutputLost`.
- Dropping the `Player` closes every mailbox and waits at most 100 ms in all for the threads; one that hangs is left to the end of the process. `on_event` runs on the engine thread and must not block.

- [x] **Tests** (fake sound device, time from the test): open, play to the end and `Ended`, with the states in order and every picture named at its time within one picture's length; pause holds position and picture; an exact seek while paused shows the target's
  picture; on a source that blocks until interrupted, and on one that never returns, `Seek`, `Stop` and dropping the player each finish within 100 ms of the player's time, and the next `Open` of a good file plays; a source that panics gives
  `Error`, and the next `Open` works; a lost device goes on at the same position on the next one, and without any on the system clock (Review Focus 3); a track change goes on within one block of the position.
- [x] **Implement. Commit** `feat(player): add the engine and its handle`.

### Task 12: the example, measurements and documents
**Files:** Create `crates/koma-player/examples/play.rs` (dev-dependency `koma-sources`). Modify the READMEs, `docs/architecture/overview.md`, `docs/roadmap.md`, `docs/progress.md`, `docs/glossary.md`, `docs/verify-register.md`, `docs/testing/performance.md`.

**Produces:** `cargo run --release -p koma-player --example play -- <file> [--speed N] [--seek SECONDS]...` plays a file without a window, asks for a picture every 1/60 s, and prints states, the time from each seek to its first picture, skipped pictures,
underruns and the largest distance between the picture's time and the clock. It prints no path.

- [x] By hand on a virtual output: the 4K 120 Mb/s sample and the clips at 0.25×, 1× and 2×, ten seeks each, on mains. Figures in `docs/testing/performance.md` (2026-12-13).
- [ ] The same on battery, with the owner.
- [ ] By hand with the owner's consent on real speakers: speech and music at 0.25× to 2× (V-87), and the tone example.
- [ ] Gate; review; **pull request 4b-5**. Step 4 is done in `docs/roadmap.md`.
