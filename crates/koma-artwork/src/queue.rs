//! What pages ask for and how far each picture is.

use std::collections::HashMap;
use std::mem;

use koma_core::ItemId;

use crate::cache::PictureId;

/// A picture a page wants, and an item whose enrichment brings it back when its file is gone. A picture that several
/// items show is listed once for each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    /// The picture and its size.
    pub id: PictureId,
    /// The item it belongs to.
    pub item: ItemId,
}

/// Nothing new is loaded while this much is ready to upload: four frames of upload.
pub const READY_BYTES: u64 = 16 * 1024 * 1024;

/// How much one frame copies, unless one picture alone is larger, as a backdrop of 1920 x 1080 is. With 8 MiB and 64
/// pictures a frame took more than 0.5 ms (p99) on the measured machine (`docs/testing/performance.md`).
pub const FRAME_BYTES: u64 = 4 * 1024 * 1024;

/// How many pictures one frame copies: each costs a texture, a copy and work in the cache.
pub const FRAME_PICTURES: usize = 16;

#[derive(Debug)]
enum State<S> {
    Waiting,
    Loading {
        /// A retry came while it was loading.
        again: bool,
    },
    Ready {
        staged: S,
        bytes: u64,
    },
    /// The load brought no picture.
    Settled,
}

impl<S> State<S> {
    /// The picture in upload memory and its bytes, when it is ready.
    fn into_ready(self) -> Option<(S, u64)> {
        match self {
            Self::Ready { staged, bytes } => Some((staged, bytes)),
            Self::Waiting | Self::Loading { .. } | Self::Settled => None,
        }
    }
}

#[derive(Debug)]
struct Entry<S> {
    id: PictureId,
    /// Every item that the list names for this picture: at least one.
    items: Vec<ItemId>,
    state: State<S>,
}

/// What is asked for and how far it is, in the order in which the pictures matter. `S` is a picture in upload memory.
#[derive(Debug)]
pub struct PictureQueue<S> {
    entries: Vec<Entry<S>>,
}

impl<S> Default for PictureQueue<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S> PictureQueue<S> {
    /// A queue that nothing is asked from.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Replaces the list. What is in both lists keeps its state; the rest is dropped. Entries with the same id are one
    /// picture, in the place of the first, with all their items. A picture without a file that now has an item it did
    /// not have waits again. Returns the dropped upload memory, so that the caller can free it after unlocking.
    #[must_use]
    pub fn ask(&mut self, wanted: Vec<Wanted>) -> Vec<S> {
        let mut old: HashMap<PictureId, Entry<S>> = mem::take(&mut self.entries)
            .into_iter()
            .map(|entry| (entry.id.clone(), entry))
            .collect();
        let mut places: HashMap<PictureId, usize> = HashMap::with_capacity(wanted.len());
        for Wanted { id, item } in wanted {
            if let Some(&place) = places.get(&id) {
                let items = &mut self.entries[place].items;
                if !items.contains(&item) {
                    items.push(item);
                }
            } else {
                places.insert(id.clone(), self.entries.len());
                self.entries.push(Entry {
                    id,
                    items: vec![item],
                    state: State::Waiting,
                });
            }
        }
        for entry in &mut self.entries {
            if let Some(before) = old.remove(&entry.id) {
                let gained = entry.items.iter().any(|item| !before.items.contains(item));
                entry.state = match before.state {
                    State::Settled if gained => State::Waiting,
                    state => state,
                };
            }
        }
        old.into_values()
            .filter_map(|entry| entry.state.into_ready())
            .map(|(staged, _)| staged)
            .collect()
    }

    /// The items that the list names for a picture, empty when it is not in the list. When a load brings no picture,
    /// each of them is without it.
    #[must_use]
    pub fn items(&self, id: &PictureId) -> &[ItemId] {
        self.entries
            .iter()
            .find(|entry| entry.id == *id)
            .map_or(&[], |entry| &entry.items)
    }

    /// Whether the picture is in the list.
    #[must_use]
    pub fn is_asked(&self, id: &PictureId) -> bool {
        self.entries.iter().any(|entry| entry.id == *id)
    }

    /// The first waiting picture, now loading, with the first of its items. None while [`READY_BYTES`] or more are ready.
    // Not an iterator: what is waiting changes between two calls.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<Wanted> {
        let ready: u64 = self
            .entries
            .iter()
            .map(|entry| match &entry.state {
                State::Ready { bytes, .. } => *bytes,
                State::Waiting | State::Loading { .. } | State::Settled => 0,
            })
            .sum();
        if ready >= READY_BYTES {
            return None;
        }
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| matches!(entry.state, State::Waiting))?;
        entry.state = State::Loading { again: false };
        Some(Wanted {
            id: entry.id.clone(),
            item: entry.items[0],
        })
    }

    /// The end of a load: a picture with its bytes, or None when there is none. Without a picture the entry is settled, or
    /// waits again if [`Self::retry`] came meanwhile. Returns a picture that is not loading any more.
    ///
    /// A load that was interrupted must not call this: the queue cannot tell its end from that of a newer load of the
    /// same id, which a late None would settle.
    #[must_use]
    pub fn finish(&mut self, id: &PictureId, picture: Option<(S, u64)>) -> Option<S> {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == *id)
            && let State::Loading { again } = entry.state
        {
            entry.state = match picture {
                Some((staged, bytes)) => State::Ready { staged, bytes },
                None if again => State::Waiting,
                None => State::Settled,
            };
            return None;
        }
        picture.map(|(staged, _)| staged)
    }

    /// The ready pictures for one frame, in the order of the list: up to `bytes` and `pictures`, but at least one. They
    /// leave the queue.
    pub fn take(&mut self, bytes: u64, pictures: usize) -> Vec<(PictureId, S, u64)> {
        let (mut count, mut total, mut full) = (0, 0, false);
        self.entries
            .extract_if(.., |entry| {
                let State::Ready { bytes: size, .. } = &entry.state else {
                    return false;
                };
                // The first goes whatever its size, or a large one would wait for ever. After one that does not fit
                // nothing goes, so that the order holds.
                full |= count > 0 && (count >= pictures || total + *size > bytes);
                if !full {
                    count += 1;
                    total += *size;
                }
                !full
            })
            .filter_map(|Entry { id, state, .. }| {
                state
                    .into_ready()
                    .map(|(staged, bytes)| (id, staged, bytes))
            })
            .collect()
    }

    /// Whether a picture is ready to upload.
    #[must_use]
    pub fn has_ready(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| matches!(entry.state, State::Ready { .. }))
    }

    /// Lets the settled pictures of an item be loaded again, and those that are loading if that load brings nothing.
    /// A picture of several items is one of each.
    pub fn retry(&mut self, item: ItemId) {
        for entry in &mut self.entries {
            if entry.items.contains(&item) {
                match &mut entry.state {
                    State::Settled => entry.state = State::Waiting,
                    State::Loading { again } => *again = true,
                    State::Waiting | State::Ready { .. } => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::SizeBucket;

    type Queue = PictureQueue<&'static str>;

    fn wanted(key: &str, bucket: SizeBucket, item: i64) -> Wanted {
        Wanted {
            id: PictureId::new(key.into(), bucket, 1.0),
            item: ItemId(item),
        }
    }

    fn id(key: &str) -> PictureId {
        PictureId::new(key.into(), SizeBucket::Grid, 1.0)
    }

    /// Grid posters of one item each, asked in this order.
    fn list(keys: &[&str]) -> Vec<Wanted> {
        keys.iter()
            .zip(1..)
            .map(|(key, item)| wanted(key, SizeBucket::Grid, item))
            .collect()
    }

    fn asked(keys: &[&str]) -> Queue {
        let mut queue = Queue::new();
        assert_eq!(queue.ask(list(keys)), [] as [&str; 0]);
        queue
    }

    /// The keys of the pictures that start loading now, until none does.
    fn starts(queue: &mut Queue) -> Vec<String> {
        std::iter::from_fn(|| queue.next())
            // A queue that hands out one picture for ever fails the test and does not fill the memory.
            .take(16)
            .map(|picture| picture.id.key().to_string())
            .collect()
    }

    fn start(queue: &mut Queue, key: &str) {
        assert_eq!(queue.next().map(|picture| picture.id), Some(id(key)));
    }

    fn ready(queue: &mut Queue, key: &'static str, bytes: u64) {
        assert_eq!(queue.finish(&id(key), Some((key, bytes))), None);
    }

    /// Pictures of these bytes, ready in the order of the list.
    fn all_ready(pictures: &[(&'static str, u64)]) -> Queue {
        let keys: Vec<&str> = pictures.iter().map(|(key, _)| *key).collect();
        let mut queue = asked(&keys);
        for key in &keys {
            start(&mut queue, key);
        }
        for (key, bytes) in pictures {
            ready(&mut queue, key, *bytes);
        }
        queue
    }

    fn take(queue: &mut Queue, bytes: u64, pictures: usize) -> Vec<&'static str> {
        queue
            .take(bytes, pictures)
            .into_iter()
            .map(|(_, staged, _)| staged)
            .collect()
    }

    #[test]
    fn the_bounds_are_fixed() {
        assert_eq!(READY_BYTES, 16_777_216);
        assert_eq!(FRAME_BYTES, 4_194_304);
        assert_eq!(FRAME_PICTURES, 16);
        let mut queue = Queue::default();
        assert_eq!(queue.next(), None);
        assert!(!queue.has_ready());
    }

    #[test]
    fn pictures_come_in_the_order_of_the_list() {
        let pictures = vec![
            wanted("m", SizeBucket::Still, 3),
            wanted("z", SizeBucket::Row, 1),
            wanted("a", SizeBucket::Grid, 2),
        ];
        let mut queue = Queue::new();
        assert!(queue.ask(pictures.clone()).is_empty());
        for picture in pictures {
            assert!(queue.is_asked(&picture.id));
            assert_eq!(queue.next(), Some(picture));
        }
        assert_eq!(queue.next(), None);
        assert!(!queue.is_asked(&id("z")), "another size of an asked key");
    }

    #[test]
    fn a_new_list_drops_what_is_gone() {
        let mut queue = asked(&["r", "l", "w"]);
        start(&mut queue, "r");
        start(&mut queue, "l");
        ready(&mut queue, "r", READY_BYTES);
        assert!(queue.has_ready());
        assert_eq!(queue.ask(list(&["n"])), ["r"]);
        for gone in ["r", "l", "w"] {
            assert!(!queue.is_asked(&id(gone)), "{gone}");
        }
        assert!(!queue.has_ready());
        assert_eq!(starts(&mut queue), ["n"]);
    }

    #[test]
    fn a_new_list_keeps_the_state() {
        let mut queue = asked(&["s", "r", "l", "w"]);
        start(&mut queue, "s");
        start(&mut queue, "r");
        start(&mut queue, "l");
        assert_eq!(queue.finish(&id("s"), None), None);
        ready(&mut queue, "r", 5);
        // In another order, each with the item it had.
        let pictures = [("n", 5), ("w", 4), ("l", 3), ("r", 2), ("s", 1)];
        let pictures = pictures.map(|(key, item)| wanted(key, SizeBucket::Grid, item));
        assert!(queue.ask(pictures.to_vec()).is_empty());
        assert_eq!(starts(&mut queue), ["n", "w"]);
        ready(&mut queue, "l", 7);
        assert_eq!(
            queue.take(FRAME_BYTES, FRAME_PICTURES),
            [(id("l"), "l", 7), (id("r"), "r", 5)]
        );
    }

    #[test]
    fn a_new_order_counts_at_once() {
        let mut queue = asked(&["b", "c", "a"]);
        assert!(queue.ask(list(&["a", "b", "c"])).is_empty());
        assert_eq!(starts(&mut queue), ["a", "b", "c"]);
    }

    #[test]
    fn a_late_result_comes_back() {
        let mut queue = asked(&["a"]);
        start(&mut queue, "a");
        assert!(queue.ask(list(&[])).is_empty());
        assert_eq!(
            queue.finish(&id("a"), Some(("dropped", 1))),
            Some("dropped")
        );

        // Asked again: the entry waits and has not started.
        assert!(queue.ask(list(&["a"])).is_empty());
        assert_eq!(queue.finish(&id("a"), Some(("early", 1))), Some("early"));

        start(&mut queue, "a");
        ready(&mut queue, "a", 2);
        assert_eq!(queue.finish(&id("a"), Some(("second", 3))), Some("second"));
        assert_eq!(queue.finish(&id("a"), None), None);
        assert_eq!(queue.take(FRAME_BYTES, FRAME_PICTURES), [(id("a"), "a", 2)]);
    }

    #[test]
    fn nothing_starts_while_enough_is_ready() {
        let mut queue = asked(&["a", "b", "c"]);
        start(&mut queue, "a");
        ready(&mut queue, "a", READY_BYTES - 1);
        start(&mut queue, "b");
        ready(&mut queue, "b", 1);
        assert_eq!(queue.next(), None);
        assert_eq!(take(&mut queue, FRAME_BYTES, FRAME_PICTURES), ["a"]);
        start(&mut queue, "c");
    }

    #[test]
    fn a_frame_takes_up_to_its_bytes() {
        let mut queue = all_ready(&[("m", 60), ("z", 40), ("a", 1)]);
        assert_eq!(take(&mut queue, 100, 64), ["m", "z"]);
        assert_eq!(take(&mut queue, 100, 64), ["a"]);
        assert!(!queue.has_ready());

        let mut queue = all_ready(&[("m", 60), ("z", 41), ("a", 5)]);
        assert_eq!(take(&mut queue, 100, 64), ["m"]);
        assert_eq!(take(&mut queue, 100, 64), ["z", "a"]);
    }

    #[test]
    fn a_frame_takes_up_to_its_number() {
        let mut queue = all_ready(&[("m", 1), ("z", 2), ("a", 3)]);
        assert_eq!(take(&mut queue, 100, 3), ["m", "z", "a"]);
        let mut queue = all_ready(&[("m", 1), ("z", 2), ("a", 3)]);
        assert_eq!(take(&mut queue, 100, 2), ["m", "z"]);
        assert_eq!(take(&mut queue, 100, 2), ["a"]);
        assert_eq!(take(&mut queue, 100, 2), [] as [&str; 0]);
    }

    #[test]
    fn a_frame_takes_one_that_is_too_large() {
        let mut queue = all_ready(&[("m", 200), ("z", 1)]);
        assert_eq!(take(&mut queue, 100, 64), ["m"]);
        assert_eq!(take(&mut queue, 100, 0), ["z"]);
    }

    #[test]
    fn a_frame_skips_what_is_not_ready() {
        let mut queue = asked(&["w", "r"]);
        start(&mut queue, "w");
        start(&mut queue, "r");
        ready(&mut queue, "r", 4);
        assert_eq!(take(&mut queue, 100, 64), ["r"]);
        assert!(queue.is_asked(&id("w")));
        assert!(!queue.is_asked(&id("r")), "a taken picture left the queue");
    }

    #[test]
    fn a_picture_without_a_file_is_not_tried_again() {
        let mut queue = asked(&["a"]);
        start(&mut queue, "a");
        assert_eq!(queue.finish(&id("a"), None), None);
        assert_eq!(queue.next(), None);
        assert!(queue.ask(list(&["a"])).is_empty());
        assert_eq!(queue.next(), None);

        assert!(queue.ask(list(&[])).is_empty());
        assert!(queue.ask(list(&["a"])).is_empty());
        start(&mut queue, "a");
        assert_eq!(queue.finish(&id("a"), None), None);
        queue.retry(ItemId(1));
        start(&mut queue, "a");
    }

    #[test]
    fn retry_is_for_one_item() {
        let mut queue = Queue::new();
        let pictures = vec![
            wanted("a", SizeBucket::Grid, 7),
            wanted("b", SizeBucket::Grid, 3),
            wanted("c", SizeBucket::Grid, 7),
        ];
        assert!(queue.ask(pictures).is_empty());
        assert_eq!(starts(&mut queue), ["a", "b", "c"]);
        assert_eq!(queue.finish(&id("a"), None), None);
        assert_eq!(queue.finish(&id("b"), None), None);
        ready(&mut queue, "c", 9);
        queue.retry(ItemId(7));
        assert_eq!(starts(&mut queue), ["a"]);
        assert_eq!(take(&mut queue, 100, 64), ["c"]);
    }

    #[test]
    fn retry_during_a_load_counts() {
        let mut queue = asked(&["a", "b"]);
        start(&mut queue, "a");
        queue.retry(ItemId(1));
        assert_eq!(queue.finish(&id("a"), None), None);
        start(&mut queue, "a");
        assert_eq!(queue.finish(&id("a"), None), None);
        start(&mut queue, "b");
        assert_eq!(queue.next(), None, "one retry is one more load");

        queue.retry(ItemId(2));
        ready(&mut queue, "b", 6);
        assert_eq!(take(&mut queue, 100, 64), ["b"]);
    }

    #[test]
    fn a_double_entry_loads_once() {
        let mut queue = Queue::new();
        assert!(queue.ask(list(&["b", "a", "b"])).is_empty());
        assert_eq!(starts(&mut queue), ["b", "a"]);
    }

    /// The picture "a" for each of these items.
    fn shared(items: &[i64]) -> Vec<Wanted> {
        items
            .iter()
            .map(|item| wanted("a", SizeBucket::Grid, *item))
            .collect()
    }

    #[test]
    fn a_shared_picture_names_every_item() {
        let mut queue = Queue::new();
        assert!(queue.ask(shared(&[7, 3, 7])).is_empty());
        assert_eq!(queue.items(&id("a")), [ItemId(7), ItemId(3)]);
        assert_eq!(queue.items(&id("b")), [] as [ItemId; 0]);
        start(&mut queue, "a");
        assert_eq!(queue.next(), None);
        assert_eq!(queue.finish(&id("a"), None), None);
        queue.retry(ItemId(3));
        start(&mut queue, "a");
    }

    #[test]
    fn a_missing_picture_with_a_new_item_is_tried_again() {
        let mut queue = Queue::new();
        assert!(queue.ask(shared(&[1])).is_empty());
        start(&mut queue, "a");
        assert_eq!(queue.finish(&id("a"), None), None);
        assert!(queue.ask(shared(&[1, 2])).is_empty());
        start(&mut queue, "a");
        assert_eq!(queue.finish(&id("a"), None), None);

        // The same items, and then one fewer: nothing new.
        assert!(queue.ask(shared(&[2, 1])).is_empty());
        assert_eq!(queue.next(), None);
        assert!(queue.ask(shared(&[2])).is_empty());
        assert_eq!(queue.next(), None);
        queue.retry(ItemId(1));
        assert_eq!(queue.next(), None, "the item that left");

        // Another item in its place is a new one.
        assert!(queue.ask(shared(&[5])).is_empty());
        start(&mut queue, "a");
    }

    #[test]
    fn a_kept_entry_has_the_items_of_the_new_list() {
        let mut queue = Queue::new();
        assert!(queue.ask(shared(&[1])).is_empty());
        start(&mut queue, "a");
        assert!(queue.ask(shared(&[5])).is_empty());
        assert_eq!(queue.items(&id("a")), [ItemId(5)]);
        queue.retry(ItemId(1));
        assert_eq!(queue.finish(&id("a"), None), None);
        assert_eq!(queue.next(), None);
        queue.retry(ItemId(5));
        start(&mut queue, "a");

        // A new item does not throw away what is ready.
        ready(&mut queue, "a", 3);
        assert!(queue.ask(shared(&[5, 6])).is_empty());
        assert_eq!(take(&mut queue, 100, 64), ["a"]);
    }

    #[test]
    fn two_workers_get_different_pictures() {
        let mut queue = asked(&["b", "a"]);
        start(&mut queue, "b");
        start(&mut queue, "a");
        assert_eq!(queue.next(), None);
    }
}
