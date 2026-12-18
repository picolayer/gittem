//! Answers kept in memory for a while, per key: for work that is slow to redo and changes slowly,
//! such as reading a project's CI history from GitHub.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub struct Cache<K, V> {
    /// How long an answer is kept, at most.
    keep: Duration,
    entries: Mutex<HashMap<K, (Instant, V)>>,
}

impl<K: Eq + Hash, V: Clone> Cache<K, V> {
    pub fn new(keep: Duration) -> Self {
        Self { keep, entries: Mutex::new(HashMap::new()) }
    }

    /// The answer for `key`, if it is younger than the cache keeps answers.
    pub fn get(&self, key: &K) -> Option<V> {
        self.get_within(key, self.keep)
    }

    /// The answer for `key`, if it is younger than `age`.
    pub fn get_within(&self, key: &K, age: Duration) -> Option<V> {
        self.lock().get(key).filter(|(at, _)| at.elapsed() < age).map(|(_, v)| v.clone())
    }

    pub fn put(&self, key: K, value: V) {
        self.put_at(key, value, Instant::now());
    }

    /// Keep `value` as if it had been found at `at`: an earlier time makes it expire sooner.
    pub fn put_at(&self, key: K, value: V, at: Instant) {
        let mut entries = self.lock();
        entries.retain(|_, (t, _)| t.elapsed() < self.keep);
        entries.insert(key, (at, value));
    }

    /// A panic while the lock was held leaves nothing half-written here, so the map is still good.
    fn lock(&self) -> MutexGuard<'_, HashMap<K, (Instant, V)>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_expire() {
        let c = Cache::new(Duration::from_secs(60));
        c.put("a", 1);
        assert_eq!(c.get(&"a"), Some(1));
        assert_eq!(c.get_within(&"a", Duration::ZERO), None, "older than asked for");
        c.put_at("b", 2, Instant::now() - Duration::from_secs(61));
        assert_eq!(c.get(&"b"), None, "found too long ago");
        c.put("c", 3);
        assert_eq!(c.lock().len(), 2, "expired answers are dropped when another is kept");
    }
}
