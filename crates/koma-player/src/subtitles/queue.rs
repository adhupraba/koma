//! The subtitle canvases between the worker that draws them and the thread that shows them.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::{array, mem};

use koma_core::MediaTime;
use koma_render::SubtitleSlot;
use koma_subs::SubtitleCanvas;

use crate::worker::{Wake, lock, try_lock};

/// How many changes wait at most.
pub(crate) const READY: usize = 2;

/// How many canvases can be spare: all there are, with those that wait, the visible one and the one being drawn.
const SPARES: usize = 4;

/// How many upload buffers one take can leave unused: that of the visible canvas and those of the changes that wait.
const UNUSED: usize = READY + 1;

/// From `from` on, in `epoch`, this is what shows.
pub(crate) struct CanvasChange {
    /// The epoch of the pictures it belongs to.
    pub(crate) epoch: u32,
    /// The Playable time of the first picture it shows on.
    pub(crate) from: MediaTime,
    /// What shows; `None` shows nothing.
    pub(crate) canvas: Option<SubtitleCanvas>,
    /// The canvas in an upload buffer, when there was one for it.
    pub(crate) staged: Option<SubtitleSlot>,
}

/// The subtitles on the screen.
pub(crate) struct Visible {
    /// The canvas, when something shows.
    pub(crate) canvas: Option<SubtitleCanvas>,
    /// The canvas in an upload buffer, from the [`CanvasQueue::take`] that brought it until someone takes it.
    pub(crate) staged: Option<SubtitleSlot>,
    /// The epoch of the change that brought the canvas.
    pub(crate) epoch: u32,
    /// Whether the last [`CanvasQueue::take`] changed what shows.
    pub(crate) fresh: bool,
    /// Upload buffers nobody needs, until the queue is no longer locked. Empty between two takes. It has room for
    /// [`UNUSED`] from the start.
    unused: Vec<SubtitleSlot>,
}

impl Default for Visible {
    fn default() -> Self {
        Self {
            canvas: None,
            staged: None,
            epoch: 0,
            fresh: false,
            unused: Vec::with_capacity(UNUSED),
        }
    }
}

impl Visible {
    /// Takes what shows off the screen. Its canvas becomes a spare one.
    fn hide(&mut self, spare: &mut Vec<SubtitleCanvas>) {
        spare.extend(self.canvas.take());
        self.unused.extend(self.staged.take());
    }
}

/// The changes to come, in the order of their times, and the canvases to draw them in. The worker fills it, and the thread that shows
/// pictures never waits for it. The canvases travel by moving, so none is made once enough are in use. Dropping a
/// [`SubtitleSlot`] calls into `wgpu`, so that happens only after the lock is released.
#[derive(Default)]
pub(crate) struct CanvasQueue {
    state: Mutex<State>,
}

struct State {
    /// It has room for [`READY`] from the start.
    waiting: VecDeque<CanvasChange>,
    /// What shows goes with the next take, before any change that waits.
    cleared: bool,
    /// Canvases for the next changes. They still hold their last drawing. It has room for [`SPARES`] from the start.
    spare: Vec<SubtitleCanvas>,
    /// The worker, woken when it can go on.
    wake: Wake,
}

impl Default for State {
    fn default() -> Self {
        Self {
            waiting: VecDeque::with_capacity(READY),
            cleared: false,
            spare: Vec::with_capacity(SPARES),
            wake: Wake::default(),
        }
    }
}

impl CanvasQueue {
    /// Whether another change can be pushed.
    pub(crate) fn has_room(&self) -> bool {
        lock(&self.state).waiting.len() < READY
    }

    /// A canvas to draw in, when one has come back.
    pub(crate) fn spare(&self) -> Option<SubtitleCanvas> {
        lock(&self.state).spare.pop()
    }

    /// Adds the next change. The caller checks [`Self::has_room`] first.
    pub(crate) fn push(&self, change: CanvasChange) {
        lock(&self.state).waiting.push_back(change);
    }

    /// Drops the changes that wait, and keeps their canvases as spares.
    pub(crate) fn reset(&self) {
        let dropped = lock(&self.state).drop_waiting();
        drop(dropped);
    }

    /// Takes what shows off the screen with the next take, whatever the epoch of the picture, and drops the changes
    /// that wait. Changes pushed afterwards show.
    pub(crate) fn clear(&self) {
        let mut state = lock(&self.state);
        let dropped = state.drop_waiting();
        state.cleared = true;
        drop(state);
        drop(dropped);
    }

    /// Drops the changes that are over before `first_waiting`, the time of the first picture of `epoch` that waits, because the one after
    /// them is over too. A hidden window has taken none of them, and only the last can still show.
    pub(crate) fn collapse(&self, epoch: u32, first_waiting: MediaTime) {
        loop {
            // The lock lasts for this line, and the change goes after it.
            let passed = lock(&self.state).passed(epoch, first_waiting);
            if passed.is_none() {
                return;
            }
        }
    }

    /// Keeps the queue in use until the guard is dropped.
    #[cfg(test)]
    pub(crate) fn hold(&self) -> impl Drop + '_ {
        lock(&self.state)
    }

    /// How many spare canvases there are.
    #[cfg(test)]
    pub(crate) fn spares(&self) -> usize {
        lock(&self.state).spare.len()
    }

    /// Drops every spare canvas.
    pub(crate) fn free(&self) {
        let empty = Vec::with_capacity(SPARES);
        // Canvases are large: they go after the lock.
        let spare = mem::replace(&mut lock(&self.state).spare, empty);
        drop(spare);
    }

    /// Sets the worker to wake when a canvas comes back or there is room.
    pub(crate) fn set_wake(&self, wake: Wake) {
        lock(&self.state).wake = wake;
    }

    /// Puts on `visible` what shows with `picture`, its epoch and time: every change due by then, in order. Nothing shows without a
    /// picture, or before the first change of its epoch. Never waits: `true` when the queue was in use, so ask again.
    pub(crate) fn take(&self, visible: &mut Visible, picture: Option<(u32, MediaTime)>) -> bool {
        visible.fresh = false;
        let Some(mut state) = try_lock(&self.state) else {
            return true;
        };
        let before = (state.waiting.len(), state.spare.len());
        let shown_before = visible.canvas.is_some();
        let mut applied = false;
        if mem::take(&mut state.cleared) {
            visible.hide(&mut state.spare);
        }
        if let Some((epoch, media)) = picture {
            // Changes of older epochs are due too, but they only return their canvases.
            while let Some(change) = state.due(epoch, media) {
                let (mut unused, mut staged) = (change.canvas, change.staged);
                if change.epoch == epoch {
                    mem::swap(&mut visible.canvas, &mut unused);
                    mem::swap(&mut visible.staged, &mut staged);
                    visible.epoch = epoch;
                    applied = true;
                }
                state.spare.extend(unused);
                visible.unused.extend(staged);
            }
        }
        if picture.is_none_or(|(epoch, _)| epoch != visible.epoch) {
            visible.hide(&mut state.spare);
        }
        visible.fresh = if visible.canvas.is_some() {
            applied
        } else {
            shown_before
        };
        if (state.waiting.len(), state.spare.len()) != before {
            state.wake.notify();
        }
        drop(state);
        visible.unused.clear();
        false
    }
}

impl State {
    /// Removes the changes that wait, and keeps their canvases as spares. The caller drops the rest without the lock.
    fn drop_waiting(&mut self) -> [Option<CanvasChange>; READY] {
        for change in &mut self.waiting {
            self.spare.extend(change.canvas.take());
        }
        array::from_fn(|_| self.waiting.pop_front())
    }

    /// Removes the first change when the one after it is over too, and keeps its canvas as a spare one.
    fn passed(&mut self, epoch: u32, first_waiting: MediaTime) -> Option<CanvasChange> {
        let next = self.waiting.get(1)?;
        if next.epoch != epoch || next.from >= first_waiting {
            return None;
        }
        self.waiting.pop_front().map(|mut passed| {
            self.spare.extend(passed.canvas.take());
            passed
        })
    }

    /// Takes the first change, when it is of an older epoch, or of `epoch` and from `media` or before.
    fn due(&mut self, epoch: u32, media: MediaTime) -> Option<CanvasChange> {
        let first = self.waiting.front()?;
        if (first.epoch, first.from) > (epoch, media) {
            return None;
        }
        self.waiting.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use koma_render::SubtitleStaging;

    use super::*;
    use crate::test_media::{free_buffers, shared_gpu, staged_line};
    use crate::worker::tests::{wakes_me, was_woken};

    fn ms(millis: i64) -> MediaTime {
        MediaTime::from_millis(millis).unwrap()
    }

    /// Pushes a change; its canvas is told apart by its width.
    fn push(queue: &CanvasQueue, epoch: u32, from: i64, width: Option<u32>) {
        queue.push(CanvasChange {
            epoch,
            from: ms(from),
            canvas: width.map(|width| SubtitleCanvas::new(width, 1).unwrap()),
            staged: None,
        });
    }

    /// Pushes a change with a canvas in an upload buffer of `ring`.
    fn push_staged(queue: &CanvasQueue, ring: &mut SubtitleStaging, epoch: u32, from: i64) {
        let (canvas, staged) = staged_line(ring);
        assert!(staged.is_some(), "the ring is full");
        queue.push(CanvasChange {
            epoch,
            from: ms(from),
            canvas: Some(canvas),
            staged,
        });
    }

    fn width(visible: &Visible) -> Option<u32> {
        visible.canvas.as_ref().map(SubtitleCanvas::width)
    }

    /// Takes for the picture; the width of what shows, and whether that is fresh.
    fn take(
        queue: &CanvasQueue,
        visible: &mut Visible,
        epoch: u32,
        media: i64,
    ) -> (Option<u32>, bool) {
        assert!(!queue.take(visible, Some((epoch, ms(media)))));
        (width(visible), visible.fresh)
    }

    /// The widths of the spare canvases, in order.
    fn spares(queue: &CanvasQueue) -> Vec<u32> {
        let state = lock(&queue.state);
        let mut widths: Vec<_> = state.spare.iter().map(SubtitleCanvas::width).collect();
        widths.sort_unstable();
        widths
    }

    fn waiting(queue: &CanvasQueue) -> usize {
        lock(&queue.state).waiting.len()
    }

    #[test]
    fn a_change_shows_from_its_time_on() {
        let (queue, mut visible) = (CanvasQueue::default(), Visible::default());
        push(&queue, 1, 40, Some(8));
        assert_eq!(take(&queue, &mut visible, 1, 39), (None, false));
        assert_eq!(take(&queue, &mut visible, 1, 40), (Some(8), true));
        assert_eq!(visible.epoch, 1);
        assert_eq!(take(&queue, &mut visible, 1, 80), (Some(8), false));
        // A change to nothing is fresh, and another one is not.
        push(&queue, 1, 100, None);
        assert_eq!(take(&queue, &mut visible, 1, 100), (None, true));
        push(&queue, 1, 120, None);
        assert_eq!(take(&queue, &mut visible, 1, 120), (None, false));
        assert_eq!(spares(&queue), [8]);
    }

    #[test]
    fn late_changes_are_applied_in_order() {
        let (queue, mut visible) = (CanvasQueue::default(), Visible::default());
        push(&queue, 1, 40, Some(8));
        push(&queue, 1, 80, Some(16));
        assert_eq!(take(&queue, &mut visible, 1, 900), (Some(16), true));
        assert_eq!((waiting(&queue), spares(&queue)), (0, vec![8]));
        // What has come and gone between two takes was never seen.
        let (queue, mut visible) = (CanvasQueue::default(), Visible::default());
        push(&queue, 1, 40, Some(8));
        push(&queue, 1, 80, None);
        assert_eq!(take(&queue, &mut visible, 1, 900), (None, false));
        assert_eq!(spares(&queue), [8]);
    }

    #[test]
    fn clearing_takes_what_shows_off_whatever_the_picture() {
        for picture in [Some((1, ms(0))), Some((9, ms(0))), None] {
            let (queue, mut visible) = (CanvasQueue::default(), Visible::default());
            push(&queue, 1, 0, Some(8));
            assert_eq!(take(&queue, &mut visible, 1, 0), (Some(8), true));
            push(&queue, 1, 40, Some(16));
            queue.clear();
            assert!(!queue.take(&mut visible, picture));
            assert_eq!((width(&visible), visible.fresh), (None, true));
            assert_eq!((waiting(&queue), spares(&queue)), (0, vec![8, 16]));
        }
    }

    #[test]
    fn a_clear_takes_no_later_change_off() {
        let (queue, mut visible) = (CanvasQueue::default(), Visible::default());
        push(&queue, 1, 0, Some(8));
        assert_eq!(take(&queue, &mut visible, 1, 0), (Some(8), true));
        queue.clear();
        push(&queue, 1, 40, Some(16));
        assert_eq!(take(&queue, &mut visible, 1, 0), (None, true));
        assert_eq!(take(&queue, &mut visible, 1, 40), (Some(16), true));
        assert_eq!(take(&queue, &mut visible, 1, 80), (Some(16), false));
        // Both wait for the same take.
        queue.clear();
        push(&queue, 1, 80, Some(4));
        assert_eq!(take(&queue, &mut visible, 1, 80), (Some(4), true));
        // A reset does not take a clear back.
        queue.clear();
        queue.reset();
        assert_eq!(take(&queue, &mut visible, 1, 80), (None, true));
    }

    #[test]
    fn an_older_epoch_shows_nothing() {
        let (queue, mut visible) = (CanvasQueue::default(), Visible::default());
        push(&queue, 1, 0, Some(8));
        assert_eq!(take(&queue, &mut visible, 1, 0), (Some(8), true));
        push(&queue, 1, 40, Some(16));
        assert_eq!(take(&queue, &mut visible, 2, 0), (None, true));
        assert_eq!((waiting(&queue), spares(&queue)), (0, vec![8, 16]));
        assert_eq!(take(&queue, &mut visible, 2, 40), (None, false));
        // Changes for a later epoch wait until its picture is on the screen.
        push(&queue, 3, 0, Some(4));
        assert_eq!(take(&queue, &mut visible, 2, 900), (None, false));
        assert_eq!(waiting(&queue), 1);
        assert_eq!(take(&queue, &mut visible, 3, 0), (Some(4), true));
        // Without a picture there is nothing to show it on, and the changes stay.
        push(&queue, 3, 40, Some(2));
        assert!(!queue.take(&mut visible, None));
        assert_eq!((width(&visible), visible.fresh), (None, true));
        assert_eq!(waiting(&queue), 1);
    }

    #[test]
    fn taking_never_waits() {
        let (queue, mut visible) = (CanvasQueue::default(), Visible::default());
        push(&queue, 1, 0, Some(8));
        assert_eq!(take(&queue, &mut visible, 1, 0), (Some(8), true));
        push(&queue, 1, 40, Some(16));
        let held = lock(&queue.state);
        for picture in [Some((1, ms(40))), Some((2, ms(0))), None] {
            visible.fresh = true;
            assert!(queue.take(&mut visible, picture));
            assert_eq!((width(&visible), visible.fresh), (Some(8), false));
        }
        drop(held);
        assert_eq!(take(&queue, &mut visible, 1, 40), (Some(16), true));
    }

    #[test]
    fn replaced_canvases_return_and_wake_the_worker() {
        let (queue, mut visible) = (CanvasQueue::default(), Visible::default());
        let wake = wakes_me();
        queue.set_wake(wake.clone());
        push(&queue, 1, 0, Some(8));
        assert!(queue.has_room());
        push(&queue, 1, 40, Some(16));
        assert!(!queue.has_room());
        assert!(queue.spare().is_none());
        take(&queue, &mut visible, 1, 0);
        assert!(was_woken(&wake));
        assert!(queue.has_room());
        take(&queue, &mut visible, 1, 39);
        assert!(!was_woken(&wake));
        take(&queue, &mut visible, 1, 40);
        assert!(was_woken(&wake));
        assert_eq!(queue.spare().map(|canvas| canvas.width()), Some(8));
        // A canvas that returns with no change applied.
        take(&queue, &mut visible, 2, 0);
        assert!(was_woken(&wake));
        assert_eq!(spares(&queue), [16]);
        // Room that is freed with no canvas returned.
        push(&queue, 2, 0, None);
        take(&queue, &mut visible, 2, 0);
        assert!(was_woken(&wake));
        take(&queue, &mut visible, 2, 0);
        assert!(!was_woken(&wake));
    }

    #[test]
    fn resetting_keeps_the_canvases_as_spares() {
        let queue = CanvasQueue::default();
        push(&queue, 1, 0, Some(8));
        push(&queue, 1, 40, None);
        queue.reset();
        assert!(queue.has_room());
        assert_eq!((waiting(&queue), spares(&queue)), (0, vec![8]));
        queue.free();
        assert!(spares(&queue).is_empty());
    }

    #[test]
    fn the_spares_keep_their_room() {
        let queue = CanvasQueue::default();
        let room = || lock(&queue.state).spare.capacity();
        // So that returning a canvas allocates nothing on the thread that shows them.
        assert!(room() >= SPARES);
        push(&queue, 1, 0, Some(8));
        queue.reset();
        queue.free();
        assert!(room() >= SPARES);
    }

    #[test]
    fn the_changes_and_the_unused_upload_buffers_keep_their_room() {
        let (queue, visible) = (CanvasQueue::default(), Visible::default());
        let room = || lock(&queue.state).waiting.capacity();
        assert!(room() >= READY);
        assert!(visible.unused.capacity() >= UNUSED);
        for empty in [CanvasQueue::reset, CanvasQueue::clear] {
            push(&queue, 1, 0, Some(8));
            push(&queue, 1, 40, None);
            empty(&queue);
            assert_eq!(waiting(&queue), 0);
            assert!(room() >= READY);
        }
    }

    #[test]
    fn passed_changes_collapse_to_the_last_one() {
        let (queue, mut visible) = (CanvasQueue::default(), Visible::default());
        push(&queue, 1, 40, Some(8));
        push(&queue, 1, 80, Some(16));
        queue.collapse(1, ms(120));
        assert_eq!((waiting(&queue), spares(&queue)), (1, vec![8]));
        assert_eq!(take(&queue, &mut visible, 1, 80), (Some(16), true));
        // A change of an older epoch goes for one that is over.
        let queue = CanvasQueue::default();
        push(&queue, 1, 900, Some(8));
        push(&queue, 2, 0, Some(16));
        queue.collapse(2, ms(40));
        assert_eq!((waiting(&queue), spares(&queue)), (1, vec![8]));
    }

    #[test]
    fn a_staged_canvas_comes_with_the_take_that_shows_it() {
        let gpu = shared_gpu();
        let mut ring = SubtitleStaging::new(gpu.device.clone());
        let (queue, mut visible) = (CanvasQueue::default(), Visible::default());
        push_staged(&queue, &mut ring, 1, 40);
        assert!(!take(&queue, &mut visible, 1, 39).1);
        assert!(visible.staged.is_none());
        assert!(take(&queue, &mut visible, 1, 40).1);
        assert!(visible.staged.take().is_some());
        assert!(!take(&queue, &mut visible, 1, 80).1);
        assert!(visible.staged.is_none());
        // One that nobody took does not stay with a canvas that has none.
        push_staged(&queue, &mut ring, 1, 80);
        take(&queue, &mut visible, 1, 80);
        push(&queue, 1, 120, Some(8));
        assert_eq!(take(&queue, &mut visible, 1, 120), (Some(8), true));
        assert!(visible.staged.is_none());
        assert_eq!(free_buffers(&gpu.device, &mut ring), 5);
    }

    /// Something that drops changes.
    type Drops = fn(&CanvasQueue, &mut Visible);

    #[test]
    fn upload_buffers_that_are_not_shown_go_back() {
        let gpu = shared_gpu();
        let mut ring = SubtitleStaging::new(gpu.device.clone());
        // What happens to two changes that wait, and how many of them still hold a buffer then.
        let cases: [(&str, Drops, usize); 7] = [
            ("nothing", |_, _| {}, 2),
            ("reset", |queue, _| queue.reset(), 0),
            ("clear", |queue, _| queue.clear(), 0),
            ("collapse", |queue, _| queue.collapse(1, ms(900)), 1),
            ("late", |queue, visible| _ = take(queue, visible, 1, 900), 1),
            ("old", |queue, visible| _ = take(queue, visible, 2, 0), 0),
            (
                "shown and cleared",
                |queue, visible| {
                    take(queue, visible, 1, 900);
                    queue.clear();
                    take(queue, visible, 1, 900);
                },
                0,
            ),
        ];
        for (name, drops, held) in cases {
            let (queue, mut visible) = (CanvasQueue::default(), Visible::default());
            push_staged(&queue, &mut ring, 1, 40);
            push_staged(&queue, &mut ring, 1, 80);
            drops(&queue, &mut visible);
            assert_eq!(free_buffers(&gpu.device, &mut ring), 5 - held, "{name}");
            drop((queue, visible));
            assert_eq!(free_buffers(&gpu.device, &mut ring), 5, "{name}, dropped");
        }
    }

    #[test]
    fn a_change_for_the_shown_picture_stays_while_the_next_one_waits() {
        let queue = CanvasQueue::default();
        queue.collapse(1, ms(900));
        push(&queue, 1, 0, Some(8));
        queue.collapse(1, ms(900));
        assert_eq!(waiting(&queue), 1);
        push(&queue, 1, 40, Some(16));
        queue.collapse(1, ms(40));
        // Another epoch says nothing about these times.
        queue.collapse(2, ms(900));
        assert_eq!((waiting(&queue), spares(&queue)), (2, Vec::new()));
    }
}
