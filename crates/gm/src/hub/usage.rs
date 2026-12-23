//! Whether anyone uses the hub now: the GUI is open, an agent or a person asked something lately,
//! or a watch or an extension waits for events. While nobody does, work that only answers them
//! (the conflict report, linking pull requests) waits for the next question, which then waits for
//! that work.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use super::state::{Hub, SharedHub};
use crate::sysdetect::now_ms;

/// Someone who asked this lately may still act on what the hub tells.
const LATELY_MS: u64 = 10 * 60 * 1000;

#[derive(Default)]
pub struct Usage {
    asked_at: AtomicU64,
    /// Event streams open: a GUI, or a program that listens.
    looking: AtomicUsize,
    /// Projects whose conflict report is known to be out of date.
    behind: Mutex<HashSet<String>>,
    changed: Condvar,
}

impl Usage {
    /// Someone asked the hub something.
    pub fn asked(&self) {
        let before = self.asked_at.swap(now_ms(), Relaxed);
        if now_ms().saturating_sub(before) >= LATELY_MS {
            self.wake();
        }
    }

    fn wake(&self) {
        // Under the lock, so a sleeper between its look and its wait hears it.
        let _g = self.behind.lock().unwrap();
        self.changed.notify_all();
    }

    fn lately(&self) -> bool {
        self.looking.load(Relaxed) > 0 || now_ms().saturating_sub(self.asked_at.load(Relaxed)) < LATELY_MS
    }

    /// Sleep for `most`, or until someone comes back to a report that is out of date.
    pub fn sleep(&self, most: Duration) {
        let g = self.behind.lock().unwrap();
        let _ = self.changed.wait_timeout_while(g, most, |b| b.is_empty() || !self.lately());
    }

    /// The projects whose conflict report is out of date, after a look at all of them.
    pub fn conflicts_behind(&self, projects: HashSet<String>) {
        *self.behind.lock().unwrap() = projects;
        self.changed.notify_all();
    }

    /// Wait until the conflict report of `project` is current, `most` at most. Whether it wasn't.
    pub fn wait_for_conflicts(&self, project: &str, most: Duration) -> bool {
        let g = self.behind.lock().unwrap();
        let late = g.contains(project);
        let _ = self.changed.wait_timeout_while(g, most, |b| b.contains(project));
        late
    }
}

/// An open event stream.
pub struct Looking(SharedHub);

impl Looking {
    pub fn at(hub: &SharedHub) -> Looking {
        hub.usage.looking.fetch_add(1, Relaxed);
        hub.usage.wake();
        Looking(hub.clone())
    }
}

impl Drop for Looking {
    fn drop(&mut self) {
        self.0.usage.looking.fetch_sub(1, Relaxed);
        // Whoever looked until now may be back in a moment.
        self.0.usage.asked_at.store(now_ms(), Relaxed);
    }
}

impl Hub {
    /// Whether work that only answers questions about `project` is worth doing now.
    pub fn in_use(&self, project: &str) -> bool {
        self.usage.lately() || self.hooks.polls(project) || self.watches.watched_projects().contains(project)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_hub_nobody_asks_is_not_in_use_until_someone_does() {
        let hub = Hub::new("t".into(), "t".into(), None);
        assert!(!hub.in_use("shop"));
        let l = Looking::at(&hub);
        assert!(hub.in_use("shop"));
        drop(l);
        assert!(hub.in_use("shop"), "for a while after");
        hub.usage.asked_at.store(now_ms() - LATELY_MS, Relaxed);
        assert!(!hub.in_use("shop"));

        // Whoever comes back wakes the work, and waits for it.
        hub.usage.conflicts_behind(HashSet::from(["shop".to_string()]));
        let h = hub.clone();
        let worker = std::thread::spawn(move || {
            h.usage.sleep(Duration::from_secs(20));
            assert!(h.in_use("shop"));
            h.usage.conflicts_behind(HashSet::new());
        });
        let t = Instant::now();
        std::thread::sleep(Duration::from_millis(50));
        hub.usage.asked();
        hub.usage.wait_for_conflicts("shop", Duration::from_secs(20));
        worker.join().unwrap();
        assert!(t.elapsed() < Duration::from_secs(10));
    }
}
