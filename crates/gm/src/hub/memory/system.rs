//! What the system says of this process's memory, and giving back what is free.

/// Bytes of memory this process takes.
///
/// macOS: the footprint, as its tools show it, or what the allocator has handed out when that is
/// more. With the setting of [`start`], pages used again after they were returned are
/// missing from the footprint: one hub held 545 MB, and its footprint was 383 MB.
#[cfg(target_os = "macos")]
pub fn used() -> Option<u64> {
    #[repr(C)]
    #[derive(Default)]
    struct Statistics {
        blocks_in_use: libc::c_uint,
        size_in_use: libc::size_t,
        max_size_in_use: libc::size_t,
        size_allocated: libc::size_t,
    }
    unsafe extern "C" {
        fn malloc_zone_statistics(zone: *mut libc::c_void, stats: *mut Statistics);
    }
    let mut u = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    let mut s = Statistics::default();
    let pid = libc::c_int::try_from(std::process::id()).ok()?;
    // SAFETY: the first call fills a `rusage_info_v4` when asked for that version, and says so
    // with 0; the second fills `malloc_statistics_t`, declared above as in malloc.h, for all zones.
    unsafe {
        if libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, u.as_mut_ptr().cast()) != 0 {
            return None;
        }
        malloc_zone_statistics(std::ptr::null_mut(), &mut s);
        Some(u.assume_init().ri_phys_footprint.max(s.size_in_use as u64))
    }
}

#[cfg(target_os = "linux")]
pub fn used() -> Option<u64> {
    let pages: u64 = std::fs::read_to_string("/proc/self/statm").ok()?.split(' ').nth(1)?.parse().ok()?;
    // SAFETY: sysconf only reads a constant of the system.
    Some(pages * u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok()?)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn used() -> Option<u64> {
    let mut s = sysinfo::System::new().ok()?;
    let pid = sysinfo::Pid::from_u32(std::process::id());
    let what = sysinfo::ProcessRefreshKind::nothing().with_memory();
    s.refresh_processes_specifics(sysinfo::ProcessesToUpdate::Some(&[pid]), true, what);
    s.process(pid).map(sysinfo::Process::memory)
}

/// Bytes of memory this machine has.
pub fn total() -> u64 {
    static TOTAL: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *TOTAL.get_or_init(|| {
        sysinfo::System::new().map_or(0, |mut s| {
            s.refresh_memory();
            s.total_memory()
        })
    })
}

/// Return freed memory to the system. glibc keeps what a thread frees in that thread's own arena:
/// a hub held 22 GB of free memory. macOS has no call that does this ([`start`]).
pub fn give_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim takes the allocator's own locks; any thread may call it.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Starts this process over, once, with macOS's allocator told to return what is freed: it keeps
/// hundreds of MB of it otherwise, and reads the setting only when a process starts. The process
/// keeps its number, arguments and open files. Call it first in `main`, for a hub.
#[cfg(target_os = "macos")]
pub fn start() {
    use std::os::unix::process::CommandExt;
    const SETTING: &str = "MallocSpaceEfficient";
    const DONE: &str = "GITTEM_HUB_RESTARTED";
    if std::env::var_os(DONE).is_some() {
        // SAFETY: no other thread runs yet. What the hub starts isn't to inherit these.
        unsafe {
            std::env::remove_var(DONE);
            std::env::remove_var(SETTING);
        }
        return;
    }
    let mut args = std::env::args_os();
    let (Ok(exe), Some(name)) = (std::env::current_exe(), args.next()) else { return };
    // Only returns when it fails: the hub then runs as it is.
    let _ = std::process::Command::new(exe).arg0(name).args(args).env(SETTING, "1").env(DONE, "1").exec();
}

#[cfg(not(target_os = "macos"))]
pub fn start() {}
