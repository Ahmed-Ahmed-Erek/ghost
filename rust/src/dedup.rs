//!
//! The previous `HashSet` evicted an arbitrary half once it hit 10k entries
//! (`iter().take(5000)` has no age order), so live IDs could be dropped while
//! stale ones survived. This cache evicts oldest-first in small batches.

use std::collections::{HashSet, VecDeque};

/// Bounded FIFO dedup set shared by the message pipelines.
pub(crate) struct DedupCache {
    seen: HashSet<String>,
    /// Insertion order (oldest front) for true FIFO eviction.
    order: VecDeque<String>,
}

impl DedupCache {
    pub(crate) const CAPACITY: usize = 10_000;
    /// Number of oldest entries to drop when full. Small batches keep
    /// amortized cost O(1) without the latency spike of a half-clear.
    const EVICT_BATCH: usize = 1_000;

    pub(crate) fn new() -> Self {
        Self {
            seen: HashSet::new(),
            order: VecDeque::new(),
        }
    }

    /// Returns true when `id` was already present (duplicate). New IDs are
    /// recorded; when full, the oldest `EVICT_BATCH` IDs are evicted first —
    /// never a random subset.
    pub(crate) fn check_and_insert(&mut self, id: &str) -> bool {
        if self.seen.contains(id) {
            return true;
        }
        if self.seen.len() >= Self::CAPACITY {
            for _ in 0..Self::EVICT_BATCH {
                if let Some(oldest) = self.order.pop_front() {
                    self.seen.remove(&oldest);
                } else {
                    break;
                }
            }
        }
        self.seen.insert(id.to_string());
        self.order.push_back(id.to_string());
        false
    }
}

#[cfg(test)]
mod tests {
    use super::DedupCache;

    #[test]
    fn rejects_replays_without_evicting_unrelated_ids() {
        let mut cache = DedupCache::new();
        assert!(!cache.check_and_insert("message-a"));
        assert!(cache.check_and_insert("message-a"));
        assert!(!cache.check_and_insert("message-b"));
    }

    #[test]
    fn evicts_oldest_entries_first() {
        let mut cache = DedupCache::new();
        for index in 0..DedupCache::CAPACITY {
            assert!(!cache.check_and_insert(&format!("message-{index}")));
        }

        assert!(!cache.check_and_insert("message-new"));
        assert!(!cache.check_and_insert("message-0"));
        assert!(cache.check_and_insert("message-1000"));
    }
}
