//! What an index may cost in memory. The hub keeps the index of every project it serves, so a
//! field added to each symbol or a second copy of the names shows up as hundreds of megabytes
//! on a large repository, and nothing else would fail.
//!
//! The test counts what the allocator was asked for, not what the system reports, so it gives
//! the same numbers on every machine. It measures in a process of its own: other tests would
//! count otherwise.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use super::CodeIndex;

struct Counting;

static HELD: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

#[global_allocator]
static ALLOCATOR: Counting = Counting;

// SAFETY: every call goes to the system's allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        PEAK.fetch_max(HELD.fetch_add(layout.size(), Relaxed) + layout.size(), Relaxed);
        // SAFETY: as the caller promises.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        HELD.fetch_sub(layout.size(), Relaxed);
        // SAFETY: as the caller promises.
        unsafe { System.dealloc(p, layout) }
    }

    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        HELD.fetch_sub(layout.size(), Relaxed);
        PEAK.fetch_max(HELD.fetch_add(size, Relaxed) + size, Relaxed);
        // SAFETY: as the caller promises.
        unsafe { System.realloc(p, layout, size) }
    }
}

const FILES: usize = 600;
const FUNCTIONS: usize = 25;

/// A module of a made-up bookshop: functions that call each other within the file and across
/// files, with the mix of short, shared and one-off names code has.
fn module(n: usize) -> String {
    const NOUNS: [&str; 8] = ["book", "author", "order", "shelf", "invoice", "review", "customer", "stock"];
    let noun = |i: usize| NOUNS[i % NOUNS.len()];
    let mut s = format!("\"\"\"Rules for {}s, part {n}.\"\"\"\n", noun(n));
    let other = (n * 7 + 1) % FILES;
    s += &format!("from shop.part_{other} import {}_{other}_0\n\n\nclass Shop{n}:\n", noun(other));
    for f in 0..FUNCTIONS {
        let (a, b) = (noun(n + f), noun(f * 3 + 1));
        s += &format!(
            "    def {a}_{f}(self, {b}, limit=None):\n        \"\"\"The {a} for a {b}, at most `limit`.\"\"\"\n        \
             total_{f} = self.count({b}.price, limit)\n        for item in {b}.items:\n            \
             total_{f} += item.price * item.count\n        return {}_{other}_0({b}, total_{f})\n\n",
            noun(other)
        );
    }
    s + &format!("\ndef {}_{n}_0({}, limit):\n    return Shop{n}().{}_0({0}, limit)\n", noun(n), noun(n + 1), noun(n))
}

#[test]
#[ignore = "run by an_index_stays_small, in a process of its own"]
fn measure() {
    let root = std::env::temp_dir().join(format!("gm-budget-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(root.join("shop")).unwrap();
    for n in 0..FILES {
        std::fs::write(root.join(format!("shop/part_{n}.py")), module(n)).unwrap();
    }
    // What the first build sets up for good (grammars, patterns) isn't the index's.
    let small = root.join("shop/small");
    std::fs::create_dir_all(&small).unwrap();
    std::fs::write(small.join("a.py"), module(0)).unwrap();
    let first = CodeIndex::build(&small).unwrap();
    first.warm_text();
    drop(first);
    std::fs::remove_dir_all(&small).unwrap();
    let before = HELD.load(Relaxed);
    PEAK.store(before, Relaxed);
    let idx = CodeIndex::build(&root).unwrap();
    let (built, peak) = (HELD.load(Relaxed) - before, PEAK.load(Relaxed) - before);
    idx.warm_text();
    let warm = HELD.load(Relaxed) - before;
    let source: usize = idx.files.iter().map(|f| f.text().len()).sum();
    println!("measured: {} {source} {built} {peak} {warm}", idx.sym_at.len());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_index_stays_small() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "index::budget::measure", "--ignored", "--nocapture", "--test-threads=1"])
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&out.stdout);
    let (_, numbers) = out.split_once("measured: ").unwrap_or_else(|| panic!("no measurement in: {out}"));
    let n: Vec<usize> = numbers.lines().next().unwrap().split(' ').map(|n| n.parse().unwrap()).collect();
    let [symbols, source, built, peak, warm] = n[..] else { panic!("{n:?}") };
    let per_symbol = |bytes: usize| bytes / symbols;
    let said = format!(
        "{symbols} symbols in {source} bytes of source; per symbol {} bytes, {} at the peak of the build, {} with \
         search terms",
        per_symbol(built),
        per_symbol(peak),
        per_symbol(warm)
    );
    println!("{said}");
    // The source is 263 bytes of each before it is compressed. Of the peak, a part is each core's own.
    assert!(per_symbol(built) < 400, "an index grew: {said}");
    assert!(per_symbol(peak) < 600, "building an index takes more: {said}");
    assert!(per_symbol(warm) < 450, "the search terms grew: {said}");
}
