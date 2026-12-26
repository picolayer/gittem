//! What the hub may take of this machine's memory, and keeping to it (`memory` in the machine's
//! a person's `gittem.toml`).
//!
//! Most of what a hub holds is the code indexes, and over half of an index is the files' text. When
//! the hub is over its allowance it moves that text to a file, the project not used for the longest
//! first. When that isn't enough, indexes nobody asked for in a while are dropped, and built again
//! from the parse cache when someone asks. Answers are the same in every case; only how long they
//! take differs.
//!
//! What was freed also has to go back to the system (`system`): the allocators keep much of it.
//! On Linux it is asked to when the process has grown, and every few minutes after that, since
//! what was in use at a peak is freed later, when the process no longer grows.

mod profile;
mod system;
pub use system::{start, total as machine};

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::projects::Project;
use super::state::SharedHub;
use crate::index::{Keep, Sizes};
use crate::resources::Allowance;

const MB: u64 = 1024 * 1024;
/// Grown by this much since the last look, the hub returns what is free.
const GROWN: u64 = 256 * MB;
const EVERY: Duration = Duration::from_secs(20);
/// An index nobody asked for in this long may be dropped (ms).
const UNUSED: u64 = 30 * 60 * 1000;
/// After taking less, the hub waits this long before it takes more, so it doesn't go back and
/// forth.
const CALM: Duration = Duration::from_secs(10 * 60);
/// Texts smaller than this aren't worth moving.
const WORTH: usize = 4 * 1024 * 1024;

/// Whether to return free memory: `rss` is well above `floor`, what was left the last time.
fn grown(rss: u64, floor: u64) -> bool {
    rss > floor + GROWN.max(floor / 4)
}

/// Seconds until the next look at a process that doesn't grow: soon again when the last one gave
/// much back, else later each time.
fn next_wait(before: u64, after: u64, wait: u64) -> u64 {
    if before.saturating_sub(after) > before / 10 { 60 } else { (wait * 2).min(600) }
}

/// A project whose index is in memory, as the rules below see it.
#[derive(Debug, Clone, Copy)]
struct Loaded {
    keep: Keep,
    sizes: Sizes,
    unused_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Keep(usize, Keep),
    Sleep(usize),
}

/// What to do next to take less: the cheapest to undo first, and of those the project not used
/// for the longest.
fn tighten(ps: &[Loaded]) -> Option<Step> {
    let mut order: Vec<usize> = (0..ps.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(ps[i].unused_ms));
    let text = order.iter().copied().find(|&i| ps[i].keep == Keep::Memory && ps[i].sizes.all >= WORTH);
    if let Some(i) = text {
        return Some(Step::Keep(i, Keep::Disk));
    }
    order.first().copied().filter(|&i| ps[i].unused_ms >= UNUSED).map(Step::Sleep)
}

/// What to do next with room to spare: bring back the text of the project used last, when that
/// leaves a part of the allowance free.
fn loosen(ps: &[Loaded], used: u64, allowed: u64) -> Option<Step> {
    let mut order: Vec<usize> = (0..ps.len()).filter(|&i| ps[i].unused_ms < UNUSED).collect();
    order.sort_by_key(|&i| ps[i].unused_ms);
    let fits = |i: &usize| {
        let more = ps[*i].sizes.all as u64;
        ps[*i].keep == Keep::Disk && used + more / 10 * 11 < allowed / 100 * 85
    };
    order.into_iter().find(fits).map(|i| Step::Keep(i, Keep::Memory))
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectMemory {
    pub id: String,
    pub name: String,
    /// How its files' text is kept; None: the index isn't in memory.
    pub text: Option<Keep>,
    /// Dropped to save memory until someone asks for it.
    pub asleep: bool,
    pub unused_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemoryView {
    /// As written in the file: `auto`, `2 GB`, `10%`.
    pub setting: String,
    pub allowed_mb: u64,
    pub used_mb: u64,
    pub machine_mb: u64,
    /// It takes more than it may, and there is nothing left to give up.
    pub over: bool,
    pub projects: Vec<ProjectMemory>,
    /// With all the hub started, now and at the most of each day; None before the first look.
    pub all: Option<profile::Profiled>,
    /// What is wrong with the setting; `auto` counts until it is fixed.
    pub error: Option<String>,
}

#[derive(Default)]
struct State {
    /// Look again now.
    asked: bool,
    /// The setting was changed: what was decided before no longer counts.
    changed: bool,
    over: bool,
    /// How each project's text is to be kept, by id; those not here in memory.
    keep: HashMap<String, Keep>,
}

/// Keeps the hub to its allowance.
#[derive(Default)]
pub struct Memory {
    pub profile: profile::Profile,
    state: Mutex<State>,
    ask: Condvar,
}

impl Memory {
    /// Look now, not at the next turn: an index was built.
    pub fn look(&self) {
        self.state.lock().unwrap().asked = true;
        self.ask.notify_all();
    }

    pub fn setting_changed(&self) {
        self.state.lock().unwrap().changed = true;
        self.look();
    }

    /// Waits for the next turn, or until asked. Whether the setting was changed.
    fn wait(&self) -> bool {
        let g = self.state.lock().unwrap();
        let (mut g, _) = self.ask.wait_timeout_while(g, EVERY, |s| !s.asked).unwrap();
        g.asked = false;
        std::mem::take(&mut g.changed)
    }

    pub fn text(v: &MemoryView) -> String {
        let how =
            if v.setting == "auto" { "chosen by gittem (`auto`)".into() } else { format!("set to {}", v.setting) };
        let mut out = format!(
            "The hub uses {} MB of the {} MB it may take, {how}. This machine has {} MB.\n",
            v.used_mb, v.allowed_mb, v.machine_mb
        );
        if let Some(e) = &v.error {
            out.push_str(&format!("The setting can't be read, so `auto` counts: {e}\n"));
        }
        if v.over {
            out.push_str(
                "It needs more than that for the projects in use: there is nothing left to move out of memory.\n",
            );
        }
        for p in &v.projects {
            let how = match p.text {
                Some(Keep::Memory) => "in memory",
                Some(Keep::Disk) => "in memory, files' text on disk",
                None if p.asleep => "not in memory: loaded when someone asks",
                None => "not indexed yet",
            };
            out.push_str(&format!("  {}: {how}\n", p.name));
        }
        if let Some(p) = &v.all {
            out.push_str(&profile::text(p));
        }
        out
    }

    fn keep_of(&self, id: &str) -> Keep {
        self.state.lock().unwrap().keep.get(id).copied().unwrap_or(Keep::Memory)
    }

    pub fn view(&self, projects: &[Arc<Project>]) -> MemoryView {
        let (a, error) = allowance();
        let over = self.state.lock().unwrap().over;
        let of = |p: &Arc<Project>| ProjectMemory {
            id: p.id.clone(),
            name: p.name.clone(),
            text: p.loaded().map(|_| self.keep_of(&p.id)),
            asleep: p.asleep(),
            unused_ms: p.unused_ms(),
        };
        MemoryView {
            allowed_mb: a.bytes / MB,
            used_mb: system::used().unwrap_or(0) / MB,
            machine_mb: system::total() / MB,
            over,
            setting: a.setting,
            projects: projects.iter().map(of).collect(),
            all: self.profile.view(),
            error,
        }
    }

    /// The projects with an index in memory.
    fn loaded(&self, projects: Vec<Arc<Project>>) -> (Vec<Arc<Project>>, Vec<Loaded>) {
        let with = |p: Arc<Project>| {
            let sizes = p.loaded()?.text_sizes();
            let l = Loaded { keep: self.keep_of(&p.id), sizes, unused_ms: p.unused_ms() };
            Some((p, l))
        };
        projects.into_iter().filter_map(with).unzip()
    }

    /// Takes the step. Whether it changed anything.
    fn take(&self, s: Step, projects: &[Arc<Project>]) -> bool {
        match s {
            Step::Sleep(i) => {
                let slept = projects[i].sleep(UNUSED);
                if slept {
                    tracing::info!("memory: {} isn't used now, so its index was dropped until it is", projects[i].id);
                }
                slept
            }
            Step::Keep(i, how) => {
                let p = &projects[i];
                let Some(idx) = p.loaded() else { return false };
                if let Err(e) = idx.keep_text(how) {
                    tracing::warn!("memory: {}: the files' text stays where it is: {e}", p.id);
                    return false;
                }
                tracing::info!("memory: {}: the files' text is now kept {how:?}", p.id);
                self.state.lock().unwrap().keep.insert(p.id.clone(), how);
                true
            }
        }
    }

    /// Texts of files that changed since are kept like the project's others.
    fn settle(&self, projects: &[Arc<Project>], done: &mut HashMap<String, u64>) {
        for p in projects {
            let (Some(idx), how) = (p.loaded(), self.keep_of(&p.id)) else { continue };
            if done.insert(p.id.clone(), idx.indexed_at) != Some(idx.indexed_at) && idx.keep_text(how).is_err() {
                tracing::debug!("memory: {}: new text stays in memory", p.id);
            }
        }
    }
}

/// The machine's allowance, and what is wrong with the file it is in.
fn allowance() -> (Allowance, Option<String>) {
    let auto = || Allowance::auto(system::total());
    match crate::resources::load_config(&crate::sysdetect::gittem_dir()) {
        Err(e) => (auto(), Some(e)),
        Ok(c) => match Allowance::parse(c.memory.as_deref().unwrap_or("auto"), system::total()) {
            Ok(a) => (a, None),
            Err(e) => (auto(), Some(e)),
        },
    }
}

pub fn spawn(hub: SharedHub) {
    std::thread::Builder::new().name("gm-memory".into()).spawn(move || run(&hub)).ok();
}

fn run(hub: &SharedHub) {
    let (mut floor, mut wait) = (0, 60);
    let mut last = Instant::now();
    let mut calm_until = Instant::now();
    let mut settled = HashMap::new();
    let trim = || {
        system::give_back();
        system::used()
    };
    loop {
        if hub.memory.wait() {
            calm_until = Instant::now();
            floor = 0;
        }
        let Some(mut now) = system::used() else { return };
        let all = hub.projects();
        hub.memory.settle(&all, &mut settled);
        let (a, _) = allowance();
        let due = now > GROWN && last.elapsed().as_secs() >= wait;
        // Over, and more than after the last time everything was tried.
        let over = now > a.bytes && now > floor + a.bytes / 20;
        if grown(now, floor) || due || over {
            let (before, t) = (now, Instant::now());
            now = trim().unwrap_or(now);
            floor = now;
            wait = next_wait(before, now, if due { wait } else { 30 });
            last = Instant::now();
            tracing::debug!("memory: {} MB, {} MB after a trim in {:?}", before / MB, now / MB, t.elapsed());
        }
        floor = floor.min(now);
        // A build holds two indexes for a moment, and the next look comes when it is done.
        let building = all.iter().any(|p| p.building()) && now < a.bytes * 2;
        let step = || {
            let (projects, ps) = hub.memory.loaded(hub.projects());
            tighten(&ps).is_some_and(|s| hub.memory.take(s, &projects))
        };
        while now > a.bytes && !building && step() {
            now = trim().unwrap_or(now);
            floor = now;
            calm_until = Instant::now() + CALM;
        }
        hub.memory.state.lock().unwrap().over = now > a.bytes && !building;
        if !building && Instant::now() >= calm_until {
            let (projects, ps) = hub.memory.loaded(hub.projects());
            if let Some(step) = loosen(&ps, now, a.bytes)
                && hub.memory.take(step, &projects)
            {
                // There may be room for more.
                hub.memory.look();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60 * 1000;

    fn project(keep: Keep, mb: usize, unused_ms: u64) -> Loaded {
        let all = mb << 20;
        Loaded { keep, sizes: Sizes { now: if keep == Keep::Disk { 0 } else { all }, all }, unused_ms }
    }

    #[test]
    fn returns_memory_only_after_growing() {
        assert!(grown(300 * MB, 0));
        assert!(!grown(300 * MB, 200 * MB));
        assert!(grown(500 * MB, 200 * MB));
        // A hub that needs 4 GB isn't trimmed for every few hundred MB.
        assert!(!grown(4500 * MB, 4000 * MB));
        assert!(grown(5100 * MB, 4000 * MB));
    }

    #[test]
    fn looks_again_soon_after_giving_much_back() {
        assert_eq!(next_wait(10_000, 2_000, 600), 60);
        assert_eq!(next_wait(2_000, 1_990, 60), 120);
        assert_eq!(next_wait(2_000, 2_000, 480), 600);
    }

    #[test]
    fn takes_less_where_it_is_missed_least() {
        let (now, hour) = (MIN, 60 * MIN);
        let of = |unused| project(Keep::Memory, 50, unused);
        let mut ps = vec![of(now), of(hour), of(2 * hour)];
        let mut steps = Vec::new();
        while let Some(s) = tighten(&ps) {
            steps.push(s);
            match s {
                Step::Keep(i, k) => ps[i].keep = k,
                Step::Sleep(i) => {
                    ps.remove(i);
                }
            }
        }
        let disk = |i| Step::Keep(i, Keep::Disk);
        // The one in use stays, however little there is.
        assert_eq!(steps, [disk(2), disk(1), disk(0), Step::Sleep(2), Step::Sleep(1)]);
        // Small projects aren't worth moving.
        assert_eq!(tighten(&[project(Keep::Memory, 2, now)]), None);
    }

    #[test]
    fn takes_more_only_with_room_to_spare() {
        let of = |unused| project(Keep::Disk, 100, unused);
        let ps = [of(20 * MIN), of(MIN), of(60 * MIN)];
        assert_eq!(loosen(&ps, 300 * MB, 1000 * MB), Some(Step::Keep(1, Keep::Memory)));
        // What was just given up doesn't come straight back.
        assert_eq!(loosen(&ps, 900 * MB, 1000 * MB), None);
        assert_eq!(loosen(&[of(60 * MIN)], 300 * MB, 4000 * MB), None, "nobody uses it");
        assert_eq!(loosen(&[project(Keep::Memory, 100, MIN)], 300 * MB, 4000 * MB), None);
    }

    #[test]
    fn moves_text_and_says_where_it_is() {
        let d = std::env::temp_dir().join(format!("gm-memory-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        // Enough of it for a file of its own.
        for f in 0..30 {
            let text: String = (0..40_000).map(|i| format!("v{} = {}\n", i * f, i ^ f)).collect();
            std::fs::write(d.join(format!("shop{f}.py")), text).unwrap();
        }
        let hub = super::super::state::Hub::new("t".into(), "t".into(), None);
        let p = hub.add_project(&d.to_string_lossy(), None, false).unwrap();
        hub.reindex_project(&p).unwrap();
        let text = || p.loaded().unwrap().file_content("shop3.py").unwrap().to_string();
        let sizes = || p.loaded().unwrap().text_sizes();
        let before = text();
        assert!(hub.memory.take(Step::Keep(0, Keep::Disk), std::slice::from_ref(&p)));
        assert!(sizes().now < sizes().all / 10);
        assert_eq!(text(), before);
        let v = hub.memory.view(&hub.projects());
        assert_eq!(v.projects[0].text, Some(Keep::Disk));
        assert!(Memory::text(&v).contains("files' text on disk"), "{}", Memory::text(&v));

        // Files that changed go where the others are, once there are enough of them.
        for f in 0..30 {
            let path = d.join(format!("shop{f}.py"));
            let text = std::fs::read_to_string(&path).unwrap() + "more = 1\n";
            std::fs::write(path, text).unwrap();
        }
        hub.reindex_project(&p).unwrap();
        assert_eq!(sizes().now, sizes().all);
        hub.memory.settle(std::slice::from_ref(&p), &mut HashMap::new());
        assert!(sizes().now < sizes().all / 10);
        assert_eq!(text(), before + "more = 1\n");

        assert!(!hub.memory.take(Step::Sleep(0), std::slice::from_ref(&p)), "it is in use");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_system_says_what_this_process_takes() {
        let before = system::used().unwrap();
        assert!(before > MB && before < system::total());
        let much = vec![1u8; 64 << 20];
        assert!(system::used().unwrap() > before + 32 * MB, "{}", much.len());
        system::give_back();
    }
}
