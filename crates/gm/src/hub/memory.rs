//! Memory given back to the system. glibc keeps what a thread frees in that thread's own arena
//! and rarely returns it, so a hub that reads large diffs on many threads grows for hours: one
//! held 22 GB of free memory. This returns it when the process has grown. Other platforms'
//! allocators do it themselves.

/// Grown by this much since the last look, the hub returns what is free.
#[cfg(any(test, all(target_os = "linux", target_env = "gnu")))]
const GROWN: u64 = 256 * 1024 * 1024;

/// Whether to return free memory: `rss` is well above `floor`, what was left the last time.
#[cfg(any(test, all(target_os = "linux", target_env = "gnu")))]
fn grown(rss: u64, floor: u64) -> bool {
    rss > floor + GROWN.max(floor / 4)
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn spawn() {
    fn rss() -> Option<u64> {
        let pages: u64 = std::fs::read_to_string("/proc/self/statm").ok()?.split(' ').nth(1)?.parse().ok()?;
        // SAFETY: sysconf only reads a constant of the system.
        Some(pages * u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok()?)
    }
    let run = || {
        let mut floor = 0;
        while let Some(now) = rss() {
            if grown(now, floor) {
                let t = std::time::Instant::now();
                // SAFETY: malloc_trim takes the allocator's own locks; any thread may call it.
                unsafe { libc::malloc_trim(0) };
                floor = rss().unwrap_or(now);
                let mb = |b: u64| b / 1024 / 1024;
                tracing::debug!("memory: {} MB, {} MB after a trim in {:?}", mb(now), mb(floor), t.elapsed());
            }
            floor = floor.min(now);
            std::thread::sleep(std::time::Duration::from_secs(20));
        }
    };
    std::thread::Builder::new().name("gm-memory".into()).spawn(run).ok();
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn spawn() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_memory_only_after_growing() {
        const MB: u64 = 1024 * 1024;
        assert!(grown(300 * MB, 0));
        assert!(!grown(300 * MB, 200 * MB));
        assert!(grown(500 * MB, 200 * MB));
        // A hub that needs 4 GB isn't trimmed for every few hundred MB.
        assert!(!grown(4500 * MB, 4000 * MB));
        assert!(grown(5100 * MB, 4000 * MB));
    }
}
