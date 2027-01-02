//! The decoded pictures between the video thread and the thread that shows them, and the choice of the picture to show.

use std::collections::VecDeque;
use std::mem;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use koma_audio::Position;
use koma_core::MediaTime;
use koma_ffmpeg::{FfmpegError, VideoFrame};
use koma_render::Slot;

use crate::worker::{Wake, lock, try_lock};

/// How many pictures wait at most.
pub(crate) const ROOM: usize = 6;

/// Pre-allocated capacity for hardware frames still being read by the GPU after replacement.
const IN_FLIGHT_CAPACITY: usize = 16;

/// The picture on the screen.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // independent facts of the last take, each passed on as is in `Picture`
pub(crate) struct Shown {
    /// The picture, once there was one.
    pub(crate) frame: Option<VideoFrame>,
    /// Pre-staged GPU upload buffer for a software picture, moved out on the first [`Player::frame_at`] that sees it.
    pub(crate) staged: Option<Slot>,
    /// The picture's epoch.
    pub(crate) epoch: u32,
    /// The picture's Playable time.
    pub(crate) media: MediaTime,
    /// How many were skipped since the film was opened.
    pub(crate) skipped: u64,
    /// Whether the last [`FrameQueue::take`] brought it, or took the last one away.
    pub(crate) fresh: bool,
    /// Whether the last [`FrameQueue::take`] brought the first picture of another epoch than the picture before it.
    pub(crate) discontinuity: bool,
    /// The media time from the picture before to the one the last [`FrameQueue::take`] brought, within one epoch;
    /// zero at a discontinuity and when it brought none.
    pub(crate) elapsed: Duration,
    /// Whether the last [`FrameQueue::take`] found the queue in use. There may be a newer picture, so ask again soon, also while paused.
    pub(crate) busy: bool,
    /// Monotonic identifier of the currently shown picture (`0` when none).
    frame_gen: u64,
    /// Whether [`FrameQueue::defer_release`] has been called for the currently shown picture.
    deferred: bool,
}

/// Keeps a shown [`VideoFrame`] alive until the GPU finishes reading it.
///
/// Call [`Self::complete`] from `wgpu::Queue::on_submitted_work_done`. Dropping an uncompleted
/// ticket (for example on shutdown or device loss) releases the reference cleanly too.
#[must_use = "dropping the ticket releases the frame at once, while the GPU may still read it"]
pub struct ReleaseTicket {
    queue: Arc<FrameQueue>,
    frame_gen: u64,
}

impl ReleaseTicket {
    /// Marks the GPU submission as finished and returns the frame to the pool if it was already replaced.
    pub fn complete(self) {
        // Dropping `self` invokes `Drop`, which releases the in-flight reference.
    }
}

impl Drop for ReleaseTicket {
    fn drop(&mut self) {
        self.queue.complete_ticket(self.frame_gen);
    }
}

struct ReadyFrame {
    frame: VideoFrame,
    staged: Option<Slot>,
    media: MediaTime,
}

struct InFlightFrame {
    frame_gen: u64,
    epoch: u32,
    refs: u32,
    frame: Option<VideoFrame>,
}

/// The times of the pictures that a follower of the queue works ahead of.
pub(crate) struct Upcoming {
    /// The epoch of the queue.
    pub(crate) epoch: u32,
    /// The time of the picture on the screen, when it is of this epoch.
    pub(crate) shown: Option<MediaTime>,
    /// The times of the pictures that wait, in the first `len` places.
    pub(crate) waiting: [MediaTime; ROOM],
    /// How many pictures wait.
    pub(crate) len: usize,
}

/// Pictures of one epoch, in the order of their times. The video thread fills it, and the thread that shows them never waits for it to
/// take a picture; only [`FrameQueue::defer_release`] and the completion of a [`ReleaseTicket`] wait for the lock, which every user holds
/// for a few pointer moves. The pictures travel by swapping, so no frame is made once enough are in use.
pub(crate) struct FrameQueue {
    state: Mutex<State>,
    /// The first epoch of the open film.
    first: AtomicU32,
}

struct State {
    epoch: u32,
    waiting: VecDeque<ReadyFrame>,
    /// Frames for the next pushes. They still hold their last picture.
    spare: Vec<VideoFrame>,
    /// Frames currently referenced by submitted GPU work. Preserved across [`FrameQueue::restart`].
    in_flight: Vec<InFlightFrame>,
    /// Next generation number to assign to a newly shown picture.
    next_gen: u64,
    producer: Wake,
    /// Woken when a picture comes or is taken.
    follower: Wake,
    /// The time of the picture of this epoch on the screen.
    shown: Option<MediaTime>,
}

impl State {
    fn with_capacity(
        epoch: u32,
        producer: Wake,
        in_flight: Vec<InFlightFrame>,
        next_gen: u64,
    ) -> Self {
        Self {
            epoch,
            waiting: VecDeque::new(),
            spare: Vec::new(),
            in_flight,
            next_gen,
            producer,
            follower: Wake::default(),
            shown: None,
        }
    }

    /// Retires `old` (which belonged to `epoch` and `frame_gen`): parks it in `in_flight` while the
    /// GPU still holds a reference, otherwise pushes it to `spare` when `keep_spare` is true or
    /// returns it to be dropped outside the lock.
    fn retire(
        &mut self,
        old: VideoFrame,
        frame_gen: u64,
        deferred: bool,
        keep_spare: bool,
    ) -> Option<VideoFrame> {
        if deferred
            && let Some(entry) = self
                .in_flight
                .iter_mut()
                .find(|entry| entry.frame_gen == frame_gen)
        {
            entry.frame = Some(old);
            return None;
        }
        if keep_spare {
            self.spare.push(old);
            None
        } else {
            Some(old)
        }
    }
}

impl FrameQueue {
    /// An empty queue of epoch 0.
    pub(crate) fn new() -> Self {
        let state = State::with_capacity(
            0,
            Wake::default(),
            Vec::with_capacity(IN_FLIGHT_CAPACITY),
            1,
        );
        Self {
            state: Mutex::new(state),
            first: AtomicU32::new(0),
        }
    }

    /// Sets the video thread to wake when there is room.
    pub(crate) fn set_producer(&self, producer: Wake) {
        lock(&self.state).producer = producer;
    }

    /// Drops what waits and begins `epoch`. Only the video thread calls it: a picture says nothing about its epoch, so one pushed afterwards
    /// counts as of this one. Hardware frames still referenced by GPU submissions stay alive in `in_flight`.
    pub(crate) fn restart(&self, epoch: u32) {
        let mut state = lock(&self.state);
        let in_flight = mem::take(&mut state.in_flight);
        let mut next =
            State::with_capacity(epoch, state.producer.clone(), in_flight, state.next_gen);
        next.follower = state.follower.clone();
        let old = mem::replace(&mut *state, next);
        // Pictures are large: they go after the lock, and no spare keeps one.
        drop(state);
        drop(old);
    }

    /// Sets the thread that follows the pictures, woken when one comes or is taken.
    pub(crate) fn set_follower(&self, follower: Wake) {
        lock(&self.state).follower = follower;
    }

    /// The times of the picture on the screen and of those that wait.
    pub(crate) fn upcoming(&self) -> Upcoming {
        let state = lock(&self.state);
        let mut waiting = [MediaTime::ZERO; ROOM];
        for (place, ready) in waiting.iter_mut().zip(&state.waiting) {
            *place = ready.media;
        }
        Upcoming {
            epoch: state.epoch,
            shown: state.shown,
            waiting,
            len: state.waiting.len(),
        }
    }

    /// Takes the picture (and any pre-staged upload slot) and leaves another frame to decode into.
    /// `false` when the queue is full; the picture and slot then stay with the caller.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when no frame can be made.
    pub(crate) fn push(
        &self,
        frame: &mut VideoFrame,
        staged: &mut Option<Slot>,
        media: MediaTime,
    ) -> Result<bool, FfmpegError> {
        let mut state = lock(&self.state);
        if state.waiting.len() >= ROOM {
            return Ok(false);
        }
        let spare = state.spare.pop().map_or_else(VideoFrame::new, Ok);
        spare.map(|spare| {
            let frame = mem::replace(frame, spare);
            let staged = staged.take();
            state.waiting.push_back(ReadyFrame {
                frame,
                staged,
                media,
            });
            state.follower.notify();
            true
        })
    }

    /// Drops the pictures that are over, because the next one is due too. With a hidden window nobody takes them, and the sound must
    /// not stop for them. Returns when the next one will be over.
    pub(crate) fn trim(&self, heard: Position) -> Option<MediaTime> {
        let mut state = lock(&self.state);
        if heard.epoch != state.epoch {
            return None;
        }
        let due = |picture: &ReadyFrame| picture.media <= heard.media;
        let last_due = state.waiting.iter().rposition(due);
        state.skip(last_due.unwrap_or(0));
        state
            .waiting
            .iter()
            .skip(1)
            .map(|picture| picture.media)
            .min()
    }

    /// Takes the pictures of this epoch and those before it from the screen, because their film is closed.
    pub(crate) fn forget(&self, epoch: u32) {
        self.first.store(epoch + 1, Ordering::Relaxed);
    }

    /// Drops all pictures that wait, because a due one comes and their times are wrong.
    pub(crate) fn clear(&self) {
        let mut state = lock(&self.state);
        let count = state.waiting.len();
        state.skip(count);
    }

    /// How many pictures wait.
    pub(crate) fn len(&self) -> usize {
        lock(&self.state).waiting.len()
    }

    /// How many spare frames the queue holds, for tests.
    #[cfg(test)]
    pub(crate) fn spare_len(&self) -> usize {
        lock(&self.state).spare.len()
    }

    /// Keeps the queue in use until the guard goes, for tests.
    #[cfg(test)]
    pub(crate) fn hold(&self) -> impl Drop + '_ {
        lock(&self.state)
    }

    /// How many pictures the GPU may still read, for tests.
    #[cfg(test)]
    pub(crate) fn in_flight_len(&self) -> usize {
        lock(&self.state).in_flight.len()
    }

    /// Registers an in-flight GPU reference to the currently shown frame, returning a ticket to
    /// complete once the GPU finishes reading it. Returns `None` when no picture is shown.
    pub(crate) fn defer_release(self: &Arc<Self>, shown: &mut Shown) -> Option<ReleaseTicket> {
        shown.frame.as_ref()?;
        let frame_gen = shown.frame_gen;
        let epoch = shown.epoch;
        let mut state = lock(&self.state);
        if let Some(entry) = state
            .in_flight
            .iter_mut()
            .find(|entry| entry.frame_gen == frame_gen)
        {
            entry.refs += 1;
        } else {
            state.in_flight.push(InFlightFrame {
                frame_gen,
                epoch,
                refs: 1,
                frame: None,
            });
        }
        drop(state);
        shown.deferred = true;
        Some(ReleaseTicket {
            queue: Arc::clone(self),
            frame_gen,
        })
    }

    /// Safely retires `shown`'s frame on player teardown, keeping it alive in `in_flight` if any
    /// [`ReleaseTicket`] is still outstanding.
    pub(crate) fn release_shown(&self, shown: &mut Shown) {
        if shown.deferred
            && let Some(old) = shown.frame.take()
        {
            let frame_gen = shown.frame_gen;
            shown.deferred = false;
            let dropped = lock(&self.state).retire(old, frame_gen, true, false);
            drop(dropped);
        }
    }

    fn complete_ticket(&self, frame_gen: u64) {
        let dropped = {
            let mut state = lock(&self.state);
            let pos = state
                .in_flight
                .iter()
                .position(|entry| entry.frame_gen == frame_gen);
            if let Some(pos) = pos {
                state.in_flight[pos].refs -= 1;
                if state.in_flight[pos].refs == 0 {
                    let entry = state.in_flight.swap_remove(pos);
                    let keep = entry.epoch == state.epoch
                        && entry.epoch >= self.first.load(Ordering::Relaxed);
                    match entry.frame {
                        Some(frame) if keep => {
                            state.spare.push(frame);
                            None
                        }
                        other => other,
                    }
                } else {
                    None
                }
            } else {
                None
            }
        };
        drop(dropped);
    }

    /// Puts the picture for the time `clock` on the screen, if it is another one. Never waits: while the video thread holds the lock, the
    /// picture stays.
    pub(crate) fn take(&self, shown: &mut Shown, clock: Option<Position>) {
        shown.fresh = false;
        shown.discontinuity = false;
        shown.elapsed = Duration::ZERO;
        let is_old = |epoch| epoch < self.first.load(Ordering::Relaxed);
        let state = try_lock(&self.state);
        shown.busy = state.is_none();
        let mut dropped = None;
        let Some(mut state) = state else {
            // An un-deferred old picture has no GPU reader and can disappear immediately.
            if shown.frame.is_some() && is_old(shown.epoch) && !shown.deferred {
                *shown = Shown {
                    fresh: true,
                    busy: true,
                    ..Shown::default()
                };
            }
            return;
        };
        if is_old(shown.epoch)
            && let Some(old) = shown.frame.take()
        {
            dropped = state.retire(old, shown.frame_gen, shown.deferred, false);
            *shown = Shown {
                fresh: true,
                ..Shown::default()
            };
        }
        if is_old(state.epoch) {
            drop(state);
            drop(dropped);
            return;
        }
        let epoch = shown.frame.as_ref().map(|_| shown.epoch);
        let times = state.waiting.iter().map(|ready| ready.media);
        let count = choose(state.epoch, times, epoch, clock);
        let skipped = count.saturating_sub(1);
        state.skip(skipped);
        if count > 0
            && let Some(ready) = state.waiting.pop_front()
        {
            let old_gen = shown.frame_gen;
            let old_deferred = shown.deferred;
            if let Some(old) = shown.frame.replace(ready.frame) {
                dropped = state.retire(old, old_gen, old_deferred, true);
            }
            shown.staged = ready.staged;
            shown.discontinuity = epoch != Some(state.epoch);
            if !shown.discontinuity {
                shown.elapsed = media_between(shown.media, ready.media);
            }
            shown.epoch = state.epoch;
            shown.media = ready.media;
            shown.frame_gen = state.next_gen;
            state.next_gen += 1;
            shown.deferred = false;
            shown.fresh = true;
            state.shown = Some(ready.media);
            state.producer.notify();
            state.follower.notify();
        }
        shown.skipped += skipped as u64;
        drop(state);
        drop(dropped);
    }
}

impl State {
    /// Drops the first `count` pictures, of which there are as many, and keeps their frames.
    fn skip(&mut self, count: usize) {
        let frames = self.waiting.drain(..count).map(|ready| ready.frame);
        self.spare.extend(frames);
    }
}

/// The media time from `earlier` to `later`; zero when `later` is not after it.
fn media_between(earlier: MediaTime, later: MediaTime) -> Duration {
    let nanos = later.as_nanos().saturating_sub(earlier.as_nanos());
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(0))
}

/// How many of the pictures `waiting` to take; the last of them is the one to show. They belong to `epoch`, and the picture on the screen to
/// the epoch `shown`. The first picture of an epoch shows at once, and the next ones wait until the clock has reached that epoch. A picture with
/// a wrong time, far ahead, holds up none of those behind it.
fn choose(
    epoch: u32,
    mut waiting: impl ExactSizeIterator<Item = MediaTime> + DoubleEndedIterator,
    shown: Option<u32>,
    clock: Option<Position>,
) -> usize {
    let first = usize::from(shown != Some(epoch)).min(waiting.len());
    let last_due = clock
        .filter(|clock| clock.epoch == epoch)
        .and_then(|clock| waiting.rposition(|media| media <= clock.media));
    last_due.map_or(first, |last| last + 1)
}

#[cfg(test)]
mod tests {
    use koma_ffmpeg::{Packet, ReceiveOutcome, VideoDecoder};

    use super::*;
    use crate::test_media::{H264_AAC_MP4, demuxer};
    use crate::worker::tests::{wakes_me, was_woken};

    fn ms(millis: i64) -> MediaTime {
        MediaTime::from_millis(millis).unwrap()
    }

    /// The clock at `media` milliseconds.
    fn at(epoch: u32, media: i64) -> Position {
        Position {
            epoch,
            media: ms(media),
        }
    }

    /// A decoded picture, 320 wide; a new frame is 0 wide.
    fn picture() -> VideoFrame {
        let mut file = demuxer(H264_AAC_MP4);
        file.set_active_streams(&[0]);
        let mut decoder = VideoDecoder::open(&file, 0, None).unwrap();
        let mut packet = Packet::new().unwrap();
        file.read_packet(&mut packet).unwrap();
        decoder.send_packet(&packet).unwrap();
        decoder.send_end_of_stream().unwrap();
        let mut frame = VideoFrame::new().unwrap();
        let got = decoder.receive_frame(&mut frame).unwrap();
        assert_eq!((got, frame.width()), (ReceiveOutcome::Frame, 320));
        frame
    }

    /// Pushes an empty picture for each time.
    fn push(queue: &FrameQueue, times: &[i64]) {
        let mut frame = VideoFrame::new().unwrap();
        let mut staged = None;
        for time in times {
            assert!(
                queue.push(&mut frame, &mut staged, ms(*time)).unwrap(),
                "{time}"
            );
        }
    }

    /// Takes at the clock; the time on the screen, whether it is fresh, and the number skipped.
    fn take(queue: &FrameQueue, shown: &mut Shown, clock: Option<Position>) -> (i64, bool, u64) {
        let before = shown.skipped;
        queue.take(shown, clock);
        let skipped = shown.skipped.saturating_sub(before);
        (shown.media.as_millis(), shown.fresh, skipped)
    }

    #[test]
    fn the_last_due_picture_is_chosen() {
        let waiting = [40, 80, 120];
        let chosen = |clock| choose(1, waiting.map(ms).into_iter(), Some(1), Some(at(1, clock)));
        let cases = [
            (0, 0),
            (39, 0),
            (40, 1),
            (79, 1),
            (80, 2),
            (119, 2),
            (120, 3),
            (900, 3),
        ];
        for (clock, count) in cases {
            assert_eq!(chosen(clock), count, "at {clock} ms");
        }
    }

    #[test]
    fn the_first_picture_of_an_epoch_is_chosen_at_once() {
        let chosen = |waiting: &[i64], shown, clock| {
            choose(2, waiting.iter().map(|time| ms(*time)), shown, clock)
        };
        for shown in [None, Some(1)] {
            for clock in [None, Some(at(1, 900)), Some(at(2, 0)), Some(at(2, 40))] {
                assert_eq!(chosen(&[40, 80], shown, clock), 1, "{shown:?} {clock:?}");
                assert_eq!(chosen(&[], shown, clock), 0);
            }
            assert_eq!(chosen(&[40, 80], shown, Some(at(2, 80))), 2);
        }
        // The next one waits for the clock to reach the epoch.
        for clock in [None, Some(at(1, 900)), Some(at(3, 900)), Some(at(2, 79))] {
            assert_eq!(chosen(&[80, 120], Some(2), clock), 0, "{clock:?}");
        }
        assert_eq!(chosen(&[80, 120], Some(2), Some(at(2, 80))), 1);
    }

    #[test]
    fn a_full_queue_leaves_the_picture_with_the_caller() {
        let queue = FrameQueue::new();
        push(&queue, &[0, 40, 80, 120, 160]);
        let mut frame = picture();
        let mut staged = None;
        assert!(queue.push(&mut frame, &mut staged, ms(200)).unwrap());
        assert_eq!((queue.len(), frame.width()), (ROOM, 0));
        frame = picture();
        assert!(!queue.push(&mut frame, &mut staged, ms(240)).unwrap());
        assert_eq!((queue.len(), frame.width()), (ROOM, 320));
    }

    #[test]
    fn taking_shows_the_due_picture_and_counts_the_skipped() {
        let (queue, mut shown) = (FrameQueue::new(), Shown::default());
        queue.restart(1);
        assert_eq!(take(&queue, &mut shown, Some(at(1, 0))), (0, false, 0));
        assert!(shown.frame.is_none());
        let mut frame = picture();
        let mut staged = None;
        queue.push(&mut frame, &mut staged, ms(40)).unwrap();
        push(&queue, &[80, 120, 160]);
        assert_eq!(take(&queue, &mut shown, None), (40, true, 0));
        assert_eq!(shown.frame.as_ref().unwrap().width(), 320);
        assert_eq!(shown.epoch, 1);
        assert_eq!(take(&queue, &mut shown, Some(at(1, 50))), (40, false, 0));
        assert_eq!(take(&queue, &mut shown, Some(at(1, 130))), (120, true, 1));
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn a_held_lock_keeps_the_picture() {
        let (queue, mut shown) = (FrameQueue::new(), Shown::default());
        push(&queue, &[0, 40]);
        assert_eq!(take(&queue, &mut shown, Some(at(0, 0))), (0, true, 0));
        let held = lock(&queue.state);
        assert!(!shown.busy);
        assert_eq!(take(&queue, &mut shown, Some(at(0, 40))), (0, false, 0));
        assert!(shown.busy);
        drop(held);
        assert_eq!(take(&queue, &mut shown, Some(at(0, 40))), (40, true, 0));
        assert!(!shown.busy);
    }

    #[test]
    fn after_a_restart_the_picture_stays_until_the_next_comes() {
        let (queue, mut shown) = (FrameQueue::new(), Shown::default());
        push(&queue, &[0, 40, 80]);
        take(&queue, &mut shown, Some(at(0, 0)));
        queue.restart(1);
        assert_eq!(queue.len(), 0);
        assert_eq!(take(&queue, &mut shown, Some(at(0, 80))), (0, false, 0));
        assert!(shown.frame.is_some());
        push(&queue, &[9_000]);
        assert_eq!(take(&queue, &mut shown, Some(at(0, 80))), (9_000, true, 0));
        assert_eq!(shown.epoch, 1);
        // Pictures are large, so a restart keeps none.
        queue.restart(2);
        assert!(lock(&queue.state).spare.is_empty());
    }

    #[test]
    fn the_picture_of_an_old_film_goes() {
        let (queue, mut shown) = (FrameQueue::new(), Shown::default());
        queue.restart(1);
        push(&queue, &[0, 40, 80]);
        take(&queue, &mut shown, Some(at(1, 0)));
        assert_eq!(take(&queue, &mut shown, Some(at(1, 80))), (80, true, 1));
        assert_eq!(shown.skipped, 1);
        push(&queue, &[120, 160]);
        // The next film begins with epoch 2, and the video thread does not know that yet.
        queue.forget(1);
        assert_eq!(take(&queue, &mut shown, Some(at(1, 160))), (0, true, 0));
        assert!(shown.frame.is_none());
        assert_eq!(shown.skipped, 0);
        assert_eq!(take(&queue, &mut shown, Some(at(1, 160))), (0, false, 0));
        queue.restart(2);
        push(&queue, &[500]);
        assert_eq!(take(&queue, &mut shown, None), (500, true, 0));
        assert!(shown.frame.is_some());
        // It stays when the same film goes on elsewhere.
        queue.restart(3);
        assert_eq!(take(&queue, &mut shown, None), (500, false, 0));
        assert!(shown.frame.is_some());
    }

    #[test]
    fn frames_are_used_again() {
        let (queue, mut shown) = (FrameQueue::new(), Shown::default());
        for round in 0..10 {
            push(&queue, &[round * 100, round * 100 + 40]);
            take(&queue, &mut shown, Some(at(0, round * 100 + 40)));
            assert_eq!(lock(&queue.state).spare.len(), 1 + usize::from(round > 0));
        }
    }

    #[test]
    fn a_taken_picture_wakes_the_video_thread() {
        let (queue, mut shown) = (FrameQueue::new(), Shown::default());
        let wake = wakes_me();
        queue.set_producer(wake.clone());
        // A restart keeps the thread.
        queue.restart(1);
        push(&queue, &[0, 40]);
        take(&queue, &mut shown, Some(at(1, 0)));
        assert!(was_woken(&wake));
        take(&queue, &mut shown, Some(at(1, 39)));
        assert!(!was_woken(&wake));
    }

    #[test]
    fn a_wrong_time_holds_up_no_picture() {
        let hour = 3_600_000;
        // One and two pictures stamped an hour ahead, as in a damaged recording.
        for times in [&[0, hour, 40, 80][..], &[0, hour, hour, 40, 80]] {
            let (queue, mut shown) = (FrameQueue::new(), Shown::default());
            push(&queue, times);
            assert_eq!(take(&queue, &mut shown, Some(at(0, 0))), (0, true, 0));
            let wrong = times.len() as u64 - 3;
            assert_eq!(take(&queue, &mut shown, Some(at(0, 40))), (40, true, wrong));

            let queue = FrameQueue::new();
            push(&queue, times);
            assert_eq!(queue.trim(at(0, 0)), Some(ms(40)));
            assert_eq!(queue.trim(at(0, 40)), Some(ms(80)));
            assert_eq!(queue.len(), 2);
        }
    }

    #[test]
    fn clearing_drops_everything_but_the_epoch() {
        let queue = FrameQueue::new();
        queue.restart(1);
        push(&queue, &[40, 80]);
        queue.clear();
        assert_eq!((queue.len(), lock(&queue.state).spare.len()), (0, 2));
        push(&queue, &[120]);
        let mut shown = Shown::default();
        assert_eq!(take(&queue, &mut shown, Some(at(1, 120))), (120, true, 0));
        assert_eq!(shown.epoch, 1);
    }

    #[test]
    fn trimming_drops_what_is_over() {
        let queue = FrameQueue::new();
        queue.restart(1);
        assert_eq!(queue.trim(at(1, 900)), None);
        push(&queue, &[40, 80, 120, 160]);
        // Before the first picture, and while it is the one to show.
        assert_eq!(queue.trim(at(1, 0)), Some(ms(80)));
        assert_eq!(queue.trim(at(1, 79)), Some(ms(80)));
        assert_eq!(queue.len(), 4);
        // Another epoch says nothing about these pictures.
        assert_eq!(queue.trim(at(0, 900)), None);
        assert_eq!(queue.trim(at(2, 900)), None);
        assert_eq!(queue.len(), 4);
        assert_eq!(queue.trim(at(1, 120)), Some(ms(160)));
        assert_eq!((queue.len(), lock(&queue.state).spare.len()), (2, 2));
        // The last one stays, however late it is.
        assert_eq!(queue.trim(at(1, 900)), None);
        assert_eq!(queue.len(), 1);
        let mut shown = Shown::default();
        assert_eq!(take(&queue, &mut shown, Some(at(1, 900))), (160, true, 0));
    }

    #[test]
    fn upcoming_times_start_with_the_shown_picture() {
        let (queue, mut shown) = (FrameQueue::new(), Shown::default());
        let upcoming = || {
            let upcoming = queue.upcoming();
            let waiting = upcoming.waiting[..upcoming.len].to_vec();
            (upcoming.epoch, upcoming.shown, waiting)
        };
        queue.restart(1);
        assert_eq!(upcoming(), (1, None, Vec::new()));
        push(&queue, &[40, 80, 120]);
        assert_eq!(upcoming(), (1, None, vec![ms(40), ms(80), ms(120)]));
        take(&queue, &mut shown, None);
        assert_eq!(upcoming(), (1, Some(ms(40)), vec![ms(80), ms(120)]));
        take(&queue, &mut shown, Some(at(1, 80)));
        assert_eq!(upcoming(), (1, Some(ms(80)), vec![ms(120)]));
        // The picture stays on the screen, but it is not of the new epoch.
        queue.restart(2);
        assert_eq!(upcoming(), (2, None, Vec::new()));
        push(&queue, &[0, 40, 80, 120, 160, 200]);
        assert_eq!(queue.upcoming().len, ROOM);
        assert_eq!(upcoming().2[ROOM - 1], ms(200));
    }

    #[test]
    fn the_follower_is_woken_and_survives_a_restart() {
        let (queue, mut shown) = (FrameQueue::new(), Shown::default());
        let wake = wakes_me();
        queue.set_follower(wake.clone());
        queue.restart(1);
        push(&queue, &[0]);
        assert!(was_woken(&wake));
        take(&queue, &mut shown, Some(at(1, 0)));
        assert!(was_woken(&wake));
        take(&queue, &mut shown, Some(at(1, 0)));
        assert!(!was_woken(&wake));
        push(&queue, &[40, 80, 120, 160, 200, 240]);
        assert!(was_woken(&wake));
        let mut frame = VideoFrame::new().unwrap();
        assert!(!queue.push(&mut frame, &mut None, ms(280)).unwrap());
        assert!(!was_woken(&wake));
    }

    #[test]
    fn defer_release_holds_displaced_frame_until_ticket_completes() {
        let queue = Arc::new(FrameQueue::new());
        let mut shown = Shown::default();
        assert!(queue.defer_release(&mut shown).is_none());
        // Pre-allocated capacity avoids heap allocation in steady state.
        assert!(lock(&queue.state).in_flight.capacity() >= IN_FLIGHT_CAPACITY);

        let mut frame1 = picture();
        let mut staged = None;
        queue.push(&mut frame1, &mut staged, ms(0)).unwrap();
        push(&queue, &[40, 80]);

        // Show frame 1 and defer its release twice (e.g. two redraws while paused).
        assert_eq!(take(&queue, &mut shown, Some(at(0, 0))), (0, true, 0));
        let t1 = queue.defer_release(&mut shown).unwrap();
        let t2 = queue.defer_release(&mut shown).unwrap();

        // Advancing to frame 2 parks frame 1 in `in_flight` instead of `spare`.
        assert_eq!(take(&queue, &mut shown, Some(at(0, 40))), (40, true, 0));
        {
            let state = lock(&queue.state);
            assert!(state.spare.is_empty());
            assert_eq!(state.in_flight.len(), 1);
            assert_eq!(state.in_flight[0].refs, 2);
            assert_eq!(state.in_flight[0].frame.as_ref().unwrap().width(), 320);
        }

        // First ticket completes: frame 1 stays in flight because second ticket is still live.
        t1.complete();
        {
            let state = lock(&queue.state);
            assert!(state.spare.is_empty());
            assert_eq!(state.in_flight.len(), 1);
            assert_eq!(state.in_flight[0].refs, 1);
        }

        // Second ticket completes: frame 1 recycles into `spare` with its pixel buffer intact.
        t2.complete();
        {
            let state = lock(&queue.state);
            assert!(state.in_flight.is_empty());
            assert_eq!(state.spare.len(), 1);
            assert_eq!(state.spare[0].width(), 320);
        }

        // Early completion (before replacement) removes the in-flight slot and recycles on take.
        let t3 = queue.defer_release(&mut shown).unwrap();
        t3.complete();
        assert!(lock(&queue.state).in_flight.is_empty());
        assert_eq!(take(&queue, &mut shown, Some(at(0, 80))), (80, true, 0));
        assert_eq!(lock(&queue.state).spare.len(), 2);
    }

    #[test]
    fn restart_forget_and_teardown_keep_in_flight_frames_alive() {
        let queue = Arc::new(FrameQueue::new());
        let mut shown = Shown::default();
        queue.restart(1);
        let mut frame = picture();
        let mut staged = None;
        queue.push(&mut frame, &mut staged, ms(0)).unwrap();
        take(&queue, &mut shown, Some(at(1, 0)));
        let t1 = queue.defer_release(&mut shown).unwrap();

        // Restart preserves in-flight entries across epochs.
        queue.restart(2);
        push(&queue, &[500]);
        take(&queue, &mut shown, Some(at(2, 500)));
        assert_eq!(lock(&queue.state).in_flight.len(), 1);
        assert!(lock(&queue.state).spare.is_empty());
        // Dropping an old-epoch ticket drops the frame without polluting the new epoch's `spare`.
        drop(t1);
        assert!(lock(&queue.state).in_flight.is_empty());
        assert!(lock(&queue.state).spare.is_empty());

        // Forget while deferred keeps the frame in flight when lock is held, then parks it once free.
        let t2 = queue.defer_release(&mut shown).unwrap();
        queue.forget(2);
        {
            let _held = lock(&queue.state);
            take(&queue, &mut shown, Some(at(2, 500)));
            assert!(shown.busy);
            assert!(shown.frame.is_some());
        }
        take(&queue, &mut shown, Some(at(2, 500)));
        assert!(!shown.busy && shown.fresh && shown.frame.is_none());
        assert_eq!(lock(&queue.state).in_flight.len(), 1);
        assert!(lock(&queue.state).in_flight[0].frame.is_some());
        t2.complete();
        assert!(lock(&queue.state).in_flight.is_empty());
        assert!(lock(&queue.state).spare.is_empty());

        // Non-deferred old picture disappears immediately even when lock is held.
        queue.restart(3);
        push(&queue, &[100]);
        take(&queue, &mut shown, Some(at(3, 100)));
        queue.forget(3);
        {
            let _held = lock(&queue.state);
            take(&queue, &mut shown, Some(at(3, 100)));
            assert!(shown.busy && shown.fresh && shown.frame.is_none());
        }

        // Teardown via `release_shown` parks a deferred frame and is a no-op when not deferred.
        queue.release_shown(&mut shown);
        queue.restart(4);
        push(&queue, &[200]);
        take(&queue, &mut shown, Some(at(4, 200)));
        let t3 = queue.defer_release(&mut shown).unwrap();
        queue.release_shown(&mut shown);
        assert!(shown.frame.is_none());
        assert!(lock(&queue.state).in_flight[0].frame.is_some());
        t3.complete();
        assert!(lock(&queue.state).in_flight.is_empty());
    }

    #[test]
    fn unknown_tickets_and_empty_deferred_shown_are_no_ops() {
        let queue = FrameQueue::new();
        queue.complete_ticket(u64::MAX);
        assert!(lock(&queue.state).in_flight.is_empty());

        let mut shown = Shown {
            deferred: true,
            ..Shown::default()
        };
        queue.release_shown(&mut shown);
        assert!(shown.deferred);
        assert!(shown.frame.is_none());
    }

    #[test]
    fn frame_generations_keep_deferred_frames_distinct() {
        let queue = Arc::new(FrameQueue::new());
        let mut shown = Shown::default();
        queue.restart(1);
        push(&queue, &[0, 40, 80]);

        take(&queue, &mut shown, Some(at(1, 0)));
        let t1 = queue.defer_release(&mut shown).unwrap();
        take(&queue, &mut shown, Some(at(1, 40)));
        let t2 = queue.defer_release(&mut shown).unwrap();
        assert_eq!(lock(&queue.state).in_flight.len(), 2);

        t1.complete();
        assert_eq!(lock(&queue.state).spare.len(), 1);
        assert_eq!(lock(&queue.state).in_flight.len(), 1);

        take(&queue, &mut shown, Some(at(1, 80)));
        {
            let state = lock(&queue.state);
            assert_eq!(state.spare.len(), 1);
            assert_eq!(state.in_flight.len(), 1);
            assert!(state.in_flight[0].frame.is_some());
            assert_eq!(state.in_flight[0].refs, 1);
        }
        t2.complete();
        assert_eq!(lock(&queue.state).spare.len(), 2);
        assert!(lock(&queue.state).in_flight.is_empty());
    }

    #[test]
    fn discontinuity_marks_the_first_picture_of_a_new_epoch() {
        let (queue, mut shown) = (FrameQueue::new(), Shown::default());
        queue.restart(1);
        push(&queue, &[0, 40]);
        assert_eq!(take(&queue, &mut shown, Some(at(1, 0))), (0, true, 0));
        assert!(shown.discontinuity);
        assert_eq!(take(&queue, &mut shown, Some(at(1, 40))), (40, true, 0));
        assert!(!shown.discontinuity);
        queue.restart(2);
        push(&queue, &[500, 540]);
        assert_eq!(take(&queue, &mut shown, None), (500, true, 0));
        assert!(shown.discontinuity);
        // A take that brings nothing new clears it, and so does the next picture of the epoch.
        assert_eq!(take(&queue, &mut shown, None), (500, false, 0));
        assert!(!shown.discontinuity);
        assert_eq!(take(&queue, &mut shown, Some(at(2, 540))), (540, true, 0));
        assert!(!shown.discontinuity);
    }

    #[test]
    fn elapsed_is_the_media_time_between_shown_pictures() {
        const STEP: i64 = 41_700_000;
        let (queue, mut shown) = (FrameQueue::new(), Shown::default());
        let clock = |epoch, nanos| Position {
            epoch,
            media: MediaTime::from_nanos(nanos),
        };
        let mut frame = VideoFrame::new().unwrap();
        let mut staged = None;
        queue.restart(1);
        for nanos in [0, STEP, 2 * STEP] {
            let media = MediaTime::from_nanos(nanos);
            assert!(queue.push(&mut frame, &mut staged, media).unwrap());
        }
        let step = Duration::from_micros(41_700);
        for (nanos, elapsed) in [(0, Duration::ZERO), (STEP, step), (2 * STEP, step)] {
            queue.take(&mut shown, Some(clock(1, nanos)));
            assert!(shown.fresh);
            assert_eq!(shown.elapsed, elapsed, "at {nanos} ns");
        }
        // A repeated picture shows no time passing.
        queue.take(&mut shown, Some(clock(1, 3 * STEP)));
        assert_eq!((shown.fresh, shown.elapsed), (false, Duration::ZERO));
        queue.restart(2);
        assert!(
            queue
                .push(&mut frame, &mut staged, MediaTime::from_nanos(9 * STEP))
                .unwrap()
        );
        queue.take(&mut shown, None);
        assert_eq!((shown.fresh, shown.elapsed), (true, Duration::ZERO));
    }
}
