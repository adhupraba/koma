//! The decoded pictures between the video thread and the thread that shows them, and the choice of the picture to show.

use std::collections::VecDeque;
use std::mem;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use koma_audio::Position;
use koma_core::MediaTime;
use koma_ffmpeg::{FfmpegError, VideoFrame};

use crate::worker::{Wake, lock, try_lock};

/// How many pictures wait at most.
pub(crate) const ROOM: usize = 6;

/// The picture on the screen.
#[derive(Default)]
pub(crate) struct Shown {
    /// The picture, once there was one.
    pub(crate) frame: Option<VideoFrame>,
    /// The picture's epoch.
    pub(crate) epoch: u32,
    /// The picture's Playable time.
    pub(crate) media: MediaTime,
    /// How many were skipped since the film was opened.
    pub(crate) skipped: u64,
    /// Whether the last [`FrameQueue::take`] brought it, or took the last one away.
    pub(crate) fresh: bool,
    /// Whether the last [`FrameQueue::take`] found the queue in use. There may be a newer picture, so ask again soon, also while paused.
    pub(crate) busy: bool,
}

/// Pictures of one epoch, in the order of their times. The video thread fills it, and the thread that shows them never waits for it. The
/// pictures travel by swapping, so no frame is made once enough are in use.
pub(crate) struct FrameQueue {
    state: Mutex<State>,
    /// The first epoch of the open film.
    first: AtomicU32,
}

#[derive(Default)]
struct State {
    epoch: u32,
    waiting: VecDeque<(VideoFrame, MediaTime)>,
    /// Frames for the next pushes. They still hold their last picture.
    spare: Vec<VideoFrame>,
    producer: Wake,
}

impl FrameQueue {
    /// An empty queue of epoch 0.
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::default(),
            first: AtomicU32::new(0),
        }
    }

    /// Sets the video thread to wake when there is room.
    pub(crate) fn set_producer(&self, producer: Wake) {
        lock(&self.state).producer = producer;
    }

    /// Drops what waits and begins `epoch`. Only the video thread calls it: a picture says nothing about its epoch, so one pushed afterwards
    /// counts as of this one.
    pub(crate) fn restart(&self, epoch: u32) {
        let mut state = lock(&self.state);
        let next = State {
            epoch,
            producer: state.producer.clone(),
            ..State::default()
        };
        let old = mem::replace(&mut *state, next);
        // Pictures are large: they go after the lock, and no spare keeps one.
        drop(state);
        drop(old);
    }

    /// Takes the picture and leaves another frame to decode into. `false` when the queue is full; the picture then stays with the caller.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when no frame can be made.
    pub(crate) fn push(
        &self,
        frame: &mut VideoFrame,
        media: MediaTime,
    ) -> Result<bool, FfmpegError> {
        let mut state = lock(&self.state);
        if state.waiting.len() >= ROOM {
            return Ok(false);
        }
        let spare = state.spare.pop().map_or_else(VideoFrame::new, Ok);
        spare.map(|spare| {
            let frame = mem::replace(frame, spare);
            state.waiting.push_back((frame, media));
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
        let due = |picture: &(VideoFrame, MediaTime)| picture.1 <= heard.media;
        let last_due = state.waiting.iter().rposition(due);
        state.skip(last_due.unwrap_or(0));
        state.waiting.iter().skip(1).map(|picture| picture.1).min()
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

    /// Puts the picture for the time `clock` on the screen, if it is another one. Never waits: while the video thread holds the lock, the
    /// picture stays.
    pub(crate) fn take(&self, shown: &mut Shown, clock: Option<Position>) {
        shown.fresh = false;
        let is_old = |epoch| epoch < self.first.load(Ordering::Relaxed);
        if shown.frame.is_some() && is_old(shown.epoch) {
            *shown = Shown {
                fresh: true,
                ..Shown::default()
            };
        }
        let state = try_lock(&self.state);
        shown.busy = state.is_none();
        let Some(mut state) = state.filter(|state| !is_old(state.epoch)) else {
            return;
        };
        let epoch = shown.frame.as_ref().map(|_| shown.epoch);
        let times = state.waiting.iter().map(|(_, media)| *media);
        let count = choose(state.epoch, times, epoch, clock);
        let skipped = count.saturating_sub(1);
        state.skip(skipped);
        if count > 0
            && let Some((frame, media)) = state.waiting.pop_front()
        {
            state.spare.extend(shown.frame.replace(frame));
            shown.epoch = state.epoch;
            shown.media = media;
            shown.fresh = true;
            state.producer.notify();
        }
        shown.skipped += skipped as u64;
    }
}

impl State {
    /// Drops the first `count` pictures, of which there are as many, and keeps their frames.
    fn skip(&mut self, count: usize) {
        let frames = self.waiting.drain(..count).map(|(frame, _)| frame);
        self.spare.extend(frames);
    }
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
    use crate::worker::tests::{wakes_me, was_left_alone, was_woken};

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
        for time in times {
            assert!(queue.push(&mut frame, ms(*time)).unwrap(), "{time}");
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
        assert!(queue.push(&mut frame, ms(200)).unwrap());
        assert_eq!((queue.len(), frame.width()), (ROOM, 0));
        frame = picture();
        assert!(!queue.push(&mut frame, ms(240)).unwrap());
        assert_eq!((queue.len(), frame.width()), (ROOM, 320));
    }

    #[test]
    fn taking_shows_the_due_picture_and_counts_the_skipped() {
        let (queue, mut shown) = (FrameQueue::new(), Shown::default());
        queue.restart(1);
        assert_eq!(take(&queue, &mut shown, Some(at(1, 0))), (0, false, 0));
        assert!(shown.frame.is_none());
        let mut frame = picture();
        queue.push(&mut frame, ms(40)).unwrap();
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
        queue.set_producer(wakes_me());
        // A restart keeps the thread.
        queue.restart(1);
        push(&queue, &[0, 40]);
        take(&queue, &mut shown, Some(at(1, 0)));
        assert!(was_woken());
        take(&queue, &mut shown, Some(at(1, 39)));
        assert!(was_left_alone());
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
}
