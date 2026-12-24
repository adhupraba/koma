//! LRU byte-budget tracker for GPU artwork textures (`docs/testing/performance.md`).

use std::collections::HashMap;

/// Default GPU artwork texture cache budget (256 MiB, `docs/testing/performance.md`).
pub const DEFAULT_VRAM_BUDGET_BYTES: u64 = 256 * 1024 * 1024;

/// Tracks cached GPU texture sizes against a fixed byte budget and reports LRU evictions.
#[derive(Clone, Debug)]
pub struct TextureBudget {
    limit_bytes: u64,
    used_bytes: u64,
    clock: u64,
    entries: HashMap<String, (u64, u64)>,
}

impl TextureBudget {
    /// Creates an empty tracker capped at `limit_bytes`.
    #[must_use]
    pub fn new(limit_bytes: u64) -> Self {
        Self {
            limit_bytes,
            used_bytes: 0,
            clock: 0,
            entries: HashMap::new(),
        }
    }

    /// Maximum bytes allowed before evicting least-recently-used entries.
    #[must_use]
    pub const fn limit_bytes(&self) -> u64 {
        self.limit_bytes
    }

    /// Current total tracked bytes.
    #[must_use]
    pub const fn used_bytes(&self) -> u64 {
        self.used_bytes
    }

    /// Number of tracked textures.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no textures are tracked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns `true` if `key` is currently tracked.
    #[must_use]
    pub fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    /// Marks `key` as most recently used, returning `true` if present.
    pub fn touch(&mut self, key: &str) -> bool {
        let Some(entry) = self.entries.get_mut(key) else {
            return false;
        };
        self.clock = self.clock.saturating_add(1);
        entry.1 = self.clock;
        true
    }

    /// Removes `key`, returning `true` if it was present.
    pub fn remove(&mut self, key: &str) -> bool {
        if let Some((size, _)) = self.entries.remove(key) {
            self.used_bytes = self.used_bytes.saturating_sub(size);
            true
        } else {
            false
        }
    }

    /// Inserts or replaces `key` with `bytes`, returning keys evicted in LRU order to stay within
    /// [`Self::limit_bytes`]. Entries strictly larger than the budget are dropped without evicting others.
    pub fn insert(&mut self, key: String, bytes: u64) -> Vec<String> {
        let _ = self.remove(&key);
        if bytes > self.limit_bytes {
            return Vec::new();
        }
        let mut evicted = Vec::new();
        let overflow = bytes.saturating_sub(self.limit_bytes.saturating_sub(self.used_bytes));
        if overflow != 0 {
            let mut order: Vec<(String, u64, u64)> = self
                .entries
                .iter()
                .map(|(k, (size, tick))| (k.clone(), *size, *tick))
                .collect();
            order.sort_by_key(|(_, _, tick)| *tick);
            let mut freed = 0u64;
            for (oldest_key, size, _) in order {
                if freed >= overflow {
                    break;
                }
                let _ = self.remove(&oldest_key);
                freed = freed.saturating_add(size);
                evicted.push(oldest_key);
            }
        }
        self.clock = self.clock.saturating_add(1);
        self.entries.insert(key, (bytes, self.clock));
        self.used_bytes = self.used_bytes.saturating_add(bytes);
        evicted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recently_used_and_respects_budget() {
        assert_eq!(DEFAULT_VRAM_BUDGET_BYTES, 268_435_456);
        let mut budget = TextureBudget::new(100);
        assert_eq!(budget.limit_bytes(), 100);
        assert!(budget.is_empty());
        assert_eq!(budget.len(), 0);
        assert_eq!(budget.used_bytes(), 0);
        assert!(!budget.touch("missing"));
        assert!(!budget.remove("missing"));

        assert!(budget.insert("a".to_owned(), 40).is_empty());
        assert!(budget.insert("b".to_owned(), 40).is_empty());
        assert_eq!(budget.used_bytes(), 80);
        assert_eq!(budget.len(), 2);
        assert!(!budget.is_empty());
        assert!(budget.contains("a"));
        assert!(budget.touch("a"));

        // Inserting `c` (40) evicts `b` (oldest after touching `a`).
        assert_eq!(budget.insert("c".to_owned(), 40), vec!["b".to_owned()]);
        assert!(!budget.contains("b"));
        assert!(budget.contains("a"));
        assert!(budget.contains("c"));
        assert_eq!(budget.used_bytes(), 80);

        // Replacing `a` updates bytes cleanly.
        assert!(budget.insert("a".to_owned(), 60).is_empty());
        assert_eq!(budget.used_bytes(), 100);

        // Oversized entry removes any existing key of the same name and does not evict others.
        assert!(budget.insert("a".to_owned(), 101).is_empty());
        assert!(!budget.contains("a"));
        assert_eq!(budget.used_bytes(), 40);
        assert!(budget.insert("big".to_owned(), 101).is_empty());
        assert_eq!(budget.used_bytes(), 40);

        // Exact-budget entry is accepted and evicts older entries.
        assert_eq!(budget.insert("exact".to_owned(), 100), vec!["c".to_owned()]);
        assert_eq!(budget.used_bytes(), 100);
        assert!(budget.remove("exact"));
        assert_eq!(budget.used_bytes(), 0);
        assert!(budget.is_empty());

        // Exact-overflow eviction stops once `freed == overflow`.
        assert!(budget.insert("x".to_owned(), 40).is_empty());
        assert!(budget.insert("y".to_owned(), 40).is_empty());
        assert!(budget.insert("z".to_owned(), 20).is_empty());
        assert_eq!(budget.insert("w".to_owned(), 40), vec!["x".to_owned()]);
        assert_eq!(budget.used_bytes(), 100);
        assert!(budget.contains("y"));
        assert!(budget.contains("z"));
        assert!(budget.contains("w"));

        // `u64::MAX` boundary does not saturate overflow to zero.
        let mut huge = TextureBudget::new(u64::MAX);
        assert!(huge.insert("a".to_owned(), u64::MAX - 5).is_empty());
        assert_eq!(huge.insert("b".to_owned(), 10), vec!["a".to_owned()]);
        assert_eq!(huge.used_bytes(), 10);
    }
}
