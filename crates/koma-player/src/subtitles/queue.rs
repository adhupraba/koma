//! The subtitle canvases between the worker that draws them and the thread that shows them.

use std::collections::VecDeque;
use std::mem;
use std::sync::Mutex;

use koma_core::MediaTime;
use koma_subs::SubtitleCanvas;

use crate::worker::{Wake, lock, try_lock};

/// How many changes wait at most.
pub(crate) const READY: usize = 2;

/// How many canvases can be spare: all there are, with those that wait, the visible one and the one being drawn.
const SPARES: usize = 4;

/// From `from` on, in `epoch`, this is what shows.
pub(crate) struct CanvasChange {
    /// The epoch of the pictures it belongs to.
    pub(crate) epoch: u32,
    /// The Playable time of the first picture it shows on.
    pub(crate) from: MediaTime,
    /// What shows; `None` shows nothing.
    pub(crate) canvas: Option<SubtitleCanvas>,
}

/// The subtitles on the screen.
#[derive(Default)]
pub(crate) struct Visible {
    /// The canvas, when something shows.
    pub(crate) canvas: Option<SubtitleCanvas>,
    /// The epoch of the change that brought the canvas.
    pub(crate) epoch: u32,
    /// Whether the last [`CanvasQueue::take`] changed what shows.
    pub(crate) fresh: bool,
}

/// The changes to come, in the order of their times, and the canvases to draw them in. The worker fills it, and the thread that shows
/// pictures never waits for it. The canvases travel by moving, so none is made once enough are in use.
#[derive(Default)]
pub(crate) struct CanvasQueue {
    state: Mutex<State>,
}

struct State {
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
            waiting: VecDeque::new(),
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
        lock(&self.state).drop_waiting();
    }

    /// Takes what shows off the screen with the next take, whatever the epoch of the picture, and drops the changes
    /// that wait. Changes pushed afterwards show.
    pub(crate) fn clear(&self) {
        let mut state = lock(&self.state);
        state.drop_waiting();
        state.cleared = true;
    }

    /// Drops the changes that are over before `first_waiting`, the time of the first picture of `epoch` that waits, because the one after
    /// them is over too. A hidden window has taken none of them, and only the last can still show.
    pub(crate) fn collapse(&self, epoch: u32, first_waiting: MediaTime) {
        let mut state = lock(&self.state);
        while state
            .waiting
            .get(1)
            .is_some_and(|next| next.epoch == epoch && next.from < first_waiting)
        {
            let passed = state.waiting.pop_front().and_then(|change| change.canvas);
            state.spare.extend(passed);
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
            state.spare.extend(visible.canvas.take());
        }
        if let Some((epoch, media)) = picture {
            // Changes of older epochs are due too, but they only return their canvases.
            while let Some(change) = state.due(epoch, media) {
                let mut unused = change.canvas;
                if change.epoch == epoch {
                    mem::swap(&mut visible.canvas, &mut unused);
                    visible.epoch = epoch;
                    applied = true;
                }
                state.spare.extend(unused);
            }
        }
        if picture.is_none_or(|(epoch, _)| epoch != visible.epoch) {
            state.spare.extend(visible.canvas.take());
        }
        visible.fresh = if visible.canvas.is_some() {
            applied
        } else {
            shown_before
        };
        if (state.waiting.len(), state.spare.len()) != before {
            state.wake.notify();
        }
        false
    }
}

impl State {
    /// Drops the changes that wait, and keeps their canvases as spares.
    fn drop_waiting(&mut self) {
        let canvases = self.waiting.drain(..).filter_map(|change| change.canvas);
        self.spare.extend(canvases);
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
    use super::*;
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
