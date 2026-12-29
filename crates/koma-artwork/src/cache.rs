//! The pictures that are on the GPU, within the texture budget.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::decode::{SizeBucket, target_pixels};

/// One picture at one size.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PictureId {
    key: Arc<str>,
    size: (u32, u32),
}

impl PictureId {
    /// The picture of the store's `key` in the box of `bucket` at `scale`. Takes a shared key, so that building a list
    /// allocates nothing.
    #[must_use]
    pub fn new(key: Arc<str>, bucket: SizeBucket, scale: f32) -> Self {
        Self {
            key,
            size: target_pixels(bucket, scale),
        }
    }

    /// The key of the store.
    #[must_use]
    pub const fn key(&self) -> &Arc<str> {
        &self.key
    }

    /// The box in physical pixels.
    #[must_use]
    pub const fn size(&self) -> (u32, u32) {
        self.size
    }
}

/// How much the textures of pictures may take (`docs/testing/performance.md`).
pub const TEXTURE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug)]
struct Entry<T> {
    value: T,
    bytes: u64,
    /// Its place in the order of use.
    used: u64,
}

/// The pictures on the GPU. It evicts what was used longest ago, and never what a page wants.
#[derive(Debug)]
pub struct PictureCache<T> {
    entries: HashMap<PictureId, Entry<T>>,
    /// The order of use, the longest unused first.
    order: BTreeMap<u64, PictureId>,
    limit: u64,
    used: u64,
    counter: u64,
}

/// What [`PictureCache::add`] gives back.
#[derive(Debug, PartialEq, Eq)]
pub struct Added<T> {
    /// Values without a place: evicted, replaced, or refused.
    pub left: Vec<T>,
    /// New pictures for which the kept ones leave no room. Their values are in `left`.
    pub refused: Vec<PictureId>,
}

impl<T> PictureCache<T> {
    /// An empty cache of at most `limit` bytes.
    #[must_use]
    pub fn new(limit: u64) -> Self {
        Self {
            entries: HashMap::new(),
            order: BTreeMap::new(),
            limit,
            used: 0,
            counter: 0,
        }
    }

    /// The value of a picture that is there.
    #[must_use]
    pub fn get(&self, id: &PictureId) -> Option<&T> {
        self.entries.get(id).map(|entry| &entry.value)
    }

    /// The bytes of all pictures that are there.
    #[must_use]
    pub const fn used_bytes(&self) -> u64 {
        self.used
    }

    /// Marks a picture as used now. Returns whether it is there.
    pub fn touch(&mut self, id: &PictureId) -> bool {
        let Some(entry) = self.entries.get_mut(id) else {
            return false;
        };
        self.counter += 1;
        self.order.remove(&entry.used);
        self.order.insert(self.counter, id.clone());
        entry.used = self.counter;
        true
    }

    /// Stores the pictures of one frame with their bytes, in their order. Evicts what was used longest ago, but nothing
    /// in `keep`.
    pub fn add(
        &mut self,
        pictures: Vec<(PictureId, T, u64)>,
        keep: &HashSet<PictureId>,
    ) -> Added<T> {
        let mut added = Added {
            left: Vec::new(),
            refused: Vec::new(),
        };
        // What is replaced goes first: its bytes are free.
        for (id, _, _) in &pictures {
            added.left.extend(self.remove(id));
        }
        // What fits beside the kept ones is decided before anything is evicted, so that nothing leaves for a picture
        // that is refused.
        let kept: u64 = keep
            .iter()
            .filter_map(|id| self.entries.get(id))
            .map(|entry| entry.bytes)
            .sum();
        let mut room = self.limit - kept;
        let mut needed = 0;
        let mut fitting = Vec::with_capacity(pictures.len());
        for (id, value, bytes) in pictures {
            if bytes <= room {
                room -= bytes;
                needed += bytes;
                fitting.push((id, value, bytes));
            } else {
                added.refused.push(id);
                added.left.push(value);
            }
        }
        self.evict(
            needed.saturating_sub(self.limit - self.used),
            keep,
            &mut added.left,
        );
        for (id, value, bytes) in fitting {
            // An id that is there twice in one call replaces itself.
            added.left.extend(self.remove(&id));
            self.counter += 1;
            self.order.insert(self.counter, id.clone());
            self.used += bytes;
            let used = self.counter;
            self.entries.insert(id, Entry { value, bytes, used });
        }
        added
    }

    /// Empties the cache.
    pub fn drain(&mut self) -> Vec<T> {
        self.order.clear();
        self.used = 0;
        self.entries.drain().map(|(_, entry)| entry.value).collect()
    }

    /// Takes pictures that are not kept, the longest unused first, until `bytes` are free: one walk for a whole frame,
    /// because a full cache of list rows holds about 10,900.
    fn evict(&mut self, mut bytes: u64, keep: &HashSet<PictureId>, left: &mut Vec<T>) {
        let mut victims = Vec::new();
        for id in self.order.values() {
            if bytes == 0 {
                break;
            }
            if !keep.contains(id)
                && let Some(entry) = self.entries.get(id)
            {
                bytes = bytes.saturating_sub(entry.bytes);
                victims.push(id.clone());
            }
        }
        for id in victims {
            left.extend(self.remove(&id));
        }
    }

    fn remove(&mut self, id: &PictureId) -> Option<T> {
        let entry = self.entries.remove(id)?;
        self.order.remove(&entry.used);
        self.used -= entry.bytes;
        Some(entry.value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Cache = PictureCache<&'static str>;

    fn id(key: &str) -> PictureId {
        PictureId::new(key.into(), SizeBucket::Grid, 1.0)
    }

    /// A picture whose value is its key.
    fn picture(key: &'static str, bytes: u64) -> (PictureId, &'static str, u64) {
        (id(key), key, bytes)
    }

    fn keep(keys: &[&str]) -> HashSet<PictureId> {
        keys.iter().map(|key| id(key)).collect()
    }

    /// Adds the pictures one frame each, so that their order of use is theirs here.
    fn cache_of(limit: u64, pictures: &[(&'static str, u64)]) -> Cache {
        let mut cache = Cache::new(limit);
        for (key, bytes) in pictures {
            let added = cache.add(vec![picture(key, *bytes)], &keep(&[]));
            assert_eq!((added.left, added.refused), (vec![], vec![]), "{key}");
        }
        cache
    }

    fn add(cache: &mut Cache, key: &'static str, bytes: u64) -> Vec<&'static str> {
        let added = cache.add(vec![picture(key, bytes)], &keep(&[]));
        assert_eq!(added.refused, []);
        added.left
    }

    fn holds(cache: &Cache, key: &'static str) -> bool {
        cache.get(&id(key)) == Some(&key)
    }

    #[test]
    fn a_picture_has_the_size_of_its_box() {
        let picture = PictureId::new("q".into(), SizeBucket::Row, 2.0);
        assert_eq!(&**picture.key(), "q");
        assert_eq!(picture.size(), (96, 144));
        assert_eq!(TEXTURE_BYTES, 268_435_456);
    }

    #[test]
    fn the_longest_unused_leaves_first() {
        let mut cache = cache_of(100, &[("q", 30), ("b", 40), ("m", 20)]);
        assert!(cache.touch(&id("b")));
        assert!(cache.touch(&id("q")));
        assert_eq!(add(&mut cache, "x", 25), ["m"]);
        assert_eq!(add(&mut cache, "y", 25), ["b"]);
        assert!(holds(&cache, "q") && holds(&cache, "x") && holds(&cache, "y"));
        assert!(!holds(&cache, "m") && !holds(&cache, "b"));
    }

    #[test]
    fn a_kept_picture_never_leaves() {
        let mut cache = cache_of(100, &[("q", 30), ("b", 40), ("m", 20)]);
        let added = cache.add(vec![picture("x", 35)], &keep(&["q", "x"]));
        assert_eq!(added.left, ["b"]);
        assert_eq!(added.refused, []);
        assert!(holds(&cache, "q") && holds(&cache, "m") && holds(&cache, "x"));
    }

    #[test]
    fn several_small_ones_make_room_for_a_large_one() {
        let mut cache = cache_of(100, &[("q", 10), ("b", 25), ("m", 15), ("d", 50)]);
        assert_eq!(add(&mut cache, "x", 45), ["q", "b", "m"]);
        assert!(holds(&cache, "d") && holds(&cache, "x"));
        assert_eq!(cache.used_bytes(), 95);
    }

    #[test]
    fn nothing_more_leaves_than_needed() {
        let mut cache = cache_of(100, &[("q", 30), ("b", 40), ("m", 20)]);
        // 10 are free, so 30 and 15 need 35 more: the two oldest.
        let added = cache.add(vec![picture("x", 30), picture("y", 15)], &keep(&[]));
        assert_eq!(added.left, ["q", "b"]);
        assert_eq!(added.refused, []);
        assert_eq!(cache.used_bytes(), 65);

        // A picture that is refused evicts nothing for itself: "q" would free 30 that nobody needs.
        let mut cache = cache_of(100, &[("m", 20), ("q", 30), ("b", 50)]);
        let added = cache.add(vec![picture("x", 60), picture("y", 10)], &keep(&["b"]));
        assert_eq!(added.left, ["x", "m"]);
        assert_eq!(added.refused, [id("x")]);
        assert!(holds(&cache, "q") && holds(&cache, "b") && holds(&cache, "y"));
    }

    #[test]
    fn a_full_budget_is_allowed() {
        let mut cache = cache_of(100, &[("q", 60)]);
        assert_eq!(add(&mut cache, "b", 40), [] as [&str; 0]);
        assert_eq!(cache.used_bytes(), 100);
        let mut cache = cache_of(100, &[("q", 60)]);
        assert_eq!(add(&mut cache, "b", 41), ["q"]);
        assert_eq!(cache.used_bytes(), 41);
        // The same beside a picture that stays.
        let mut cache = cache_of(100, &[("q", 60)]);
        let added = cache.add(vec![picture("b", 41), picture("m", 40)], &keep(&["q"]));
        assert_eq!(added.refused, [id("b")]);
        assert_eq!(cache.used_bytes(), 100);
    }

    #[test]
    fn no_room_refuses_the_new_picture() {
        let mut cache = cache_of(100, &[("q", 50), ("b", 30)]);
        let added = cache.add(
            vec![picture("x", 40), picture("y", 20), picture("z", 1)],
            &keep(&["q", "b"]),
        );
        assert_eq!(added.left, ["x", "z"]);
        assert_eq!(added.refused, [id("x"), id("z")]);
        assert!(holds(&cache, "q") && holds(&cache, "b") && holds(&cache, "y"));
        assert!(!holds(&cache, "x"));
        assert_eq!(cache.used_bytes(), 100);

        // Larger than the whole budget: nothing leaves for it.
        let added = cache.add(vec![picture("x", 101)], &keep(&[]));
        assert_eq!(added.left, ["x"]);
        assert_eq!(added.refused, [id("x")]);
        assert_eq!(cache.used_bytes(), 100);
    }

    #[test]
    fn the_same_id_replaces_its_value() {
        let mut cache = cache_of(100, &[("q", 60), ("b", 30)]);
        // Kept or not, its old bytes make room for the new ones.
        let added = cache.add(vec![(id("q"), "new", 70)], &keep(&["q"]));
        assert_eq!(added.left, ["q"]);
        assert_eq!(added.refused, []);
        assert_eq!(cache.get(&id("q")), Some(&"new"));
        assert_eq!(cache.used_bytes(), 100);

        // Twice in one frame: the later one stays and is counted once.
        let added = cache.add(
            vec![(id("m"), "first", 10), (id("m"), "second", 20)],
            &keep(&[]),
        );
        assert_eq!(added.left, ["b", "first"]);
        assert_eq!(cache.get(&id("m")), Some(&"second"));
        assert_eq!(cache.used_bytes(), 90);
        // "new" was used before the second "m".
        assert_eq!(add(&mut cache, "x", 20), ["new"]);
    }

    #[test]
    fn the_same_key_in_two_sizes_is_two_pictures() {
        let small = PictureId::new("q".into(), SizeBucket::Row, 1.0);
        let large = PictureId::new("q".into(), SizeBucket::Row, 2.0);
        let mut cache = Cache::new(100);
        cache.add(
            vec![(large.clone(), "large", 40), (small.clone(), "small", 10)],
            &keep(&[]),
        );
        assert_eq!(cache.get(&small), Some(&"small"));
        assert_eq!(cache.get(&large), Some(&"large"));
        assert_eq!(cache.used_bytes(), 50);
    }

    #[test]
    fn used_bytes_follow_every_change() {
        let mut cache = cache_of(100, &[]);
        assert_eq!(cache.used_bytes(), 0);
        add(&mut cache, "q", 30);
        add(&mut cache, "b", 45);
        assert_eq!(cache.used_bytes(), 75);
        assert!(cache.touch(&id("q")));
        assert_eq!(cache.used_bytes(), 75);
        add(&mut cache, "q", 10);
        assert_eq!(cache.used_bytes(), 55);
        add(&mut cache, "m", 80);
        assert_eq!(cache.used_bytes(), 90);
    }

    #[test]
    fn drain_returns_all_and_counts_zero() {
        let mut cache = cache_of(100, &[("q", 30), ("b", 40)]);
        let mut all = cache.drain();
        all.sort_unstable();
        assert_eq!(all, ["b", "q"]);
        assert_eq!(cache.used_bytes(), 0);
        assert!(!holds(&cache, "q"));
        // Nothing of before is left in the order of use.
        add(&mut cache, "m", 60);
        assert_eq!(add(&mut cache, "x", 50), ["m"]);
        assert_eq!(cache.used_bytes(), 50);
    }

    #[test]
    fn touch_tells_whether_it_is_there() {
        let mut cache = cache_of(100, &[("q", 30)]);
        assert!(cache.touch(&id("q")));
        assert!(!cache.touch(&id("b")));
        assert!(!holds(&cache, "b"));
    }
}
