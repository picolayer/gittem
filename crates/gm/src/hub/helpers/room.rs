//! Whether the type checkers of a worktree, or a language server, fit into the budget before they
//! start. What a project's took the last time says what they will need: stopping one that has
//! grown to gigabytes only means that its work is done over.
//!
//! Checkers nobody uses at the moment make room, the longest unused first. A background check
//! waits its turn otherwise; what someone waits for starts at once, and counts for the rest.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::hub::state::Hub;

/// What to expect of a project never measured: this part of the budget.
const UNKNOWN: u64 = 4;
/// A background check doesn't take the place of one that was used just now: two worktrees edited
/// in turns would start theirs over with every edit. It stays for as long as its last run took,
/// within these: what is quickly started again soon makes room.
const RECENT: (Duration, Duration) = (Duration::from_secs(10), Duration::from_secs(60));
/// A background check that found no room for this long is left to whoever asks.
const PATIENCE: Duration = Duration::from_secs(5 * 60);
/// A server grows for a while after it says it is ready.
const GROWS: Duration = Duration::from_secs(60);

/// What holds memory.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Who {
    /// The checkers of a worktree.
    Checks(PathBuf),
    /// The language server of a folder in a checkout: (checkout, folder).
    Server(PathBuf, PathBuf),
}

#[derive(Debug)]
struct Claim {
    /// Whose size it is remembered as.
    like: String,
    server: bool,
    running: bool,
    now: u64,
    peak: u64,
    began: Instant,
    used: Instant,
    /// How long its last run took.
    took: Duration,
}

#[derive(Default)]
struct State {
    claims: HashMap<Who, Claim>,
    /// Held by checkers of no claim: those that check a base commit for someone who asked.
    loose: u64,
    /// The most each project's took; read from disk when first needed.
    known: Option<HashMap<String, u64>>,
}

#[derive(Default)]
pub struct Room {
    state: Mutex<State>,
    freed: Condvar,
}

/// Another holder, as [`decide`] sees it.
#[derive(Debug, Clone)]
struct Held {
    who: Who,
    bytes: u64,
    running: bool,
    idle: Duration,
    /// Not used for long enough to make room for one nobody waits for.
    rests: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    /// Start, once these are stopped.
    Start(Vec<Who>),
    Wait,
}

/// Whether something that needs `need` starts beside `held` and `loose` bytes more.
fn decide(mut held: Vec<Held>, loose: u64, need: u64, budget: u64, asked: bool) -> Verdict {
    let mut sum = loose + held.iter().map(|h| h.bytes).sum::<u64>();
    held.retain(|h| h.bytes > 0 && !h.running && (asked || h.rests));
    held.sort_by_key(|h| std::cmp::Reverse(h.idle));
    let mut stop = Vec::new();
    for h in held {
        if sum + need <= budget {
            break;
        }
        sum -= h.bytes;
        stop.push(h.who);
    }
    // One that is over the budget by itself runs alone.
    if sum + need <= budget || sum == 0 || asked { Verdict::Start(stop) } else { Verdict::Wait }
}

/// What to remember after a run that took `peak`, when `known` was the most before. One that
/// took less counts slowly: the next may have a base to check too.
fn learn(known: Option<u64>, peak: u64, complete: bool) -> Option<u64> {
    match known {
        _ if peak == 0 => known,
        Some(k) if peak < k => Some(if complete { k - (k - peak) / 4 } else { k }),
        _ => Some(peak),
    }
}

fn file() -> PathBuf {
    crate::sysdetect::gittem_dir().join("run").join("checker-memory.json")
}

impl State {
    fn known(&mut self) -> &mut HashMap<String, u64> {
        self.known.get_or_insert_with(|| {
            std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
        })
    }

    fn remember(&mut self, like: &str, peak: u64, complete: bool) {
        let known = self.known();
        let old = known.get(like).copied();
        let Some(new) = learn(old, peak, complete) else { return };
        known.insert(like.to_string(), new);
        // Written only when it says something else.
        if old.is_none_or(|o| o.abs_diff(new) > o / 20)
            && let Ok(text) = serde_json::to_string(known)
        {
            crate::files::save(&file(), text);
        }
    }
}

impl Room {
    /// Takes room for `who`, whose size is remembered as `like`. Why it doesn't start, when there
    /// was none; never for one that is `asked` for. `over`: no longer worth waiting.
    pub fn take(&self, hub: &Hub, who: &Who, like: &str, asked: bool, over: &dyn Fn() -> bool) -> Option<String> {
        self.take_of(super::budget(crate::hub::memory::machine()), who, like, asked, over, &|w| match w {
            Who::Checks(wt) => hub.diag.stop_worktree(wt),
            Who::Server(root, unit) => hub.lsp.stop_unit(root, unit),
        })
    }

    fn take_of(
        &self,
        budget: u64,
        who: &Who,
        like: &str,
        asked: bool,
        over: &dyn Fn() -> bool,
        stop: &dyn Fn(&Who),
    ) -> Option<String> {
        let since = Instant::now();
        let mut st = self.state.lock().unwrap();
        loop {
            let need = st.known().get(like).copied().unwrap_or(budget / UNKNOWN);
            let expect = |c: &Claim, known: &HashMap<String, u64>| {
                let grows = c.running || (c.server && c.began.elapsed() < GROWS);
                if grows { c.now.max(known.get(&c.like).copied().unwrap_or(budget / UNKNOWN)) } else { c.now }
            };
            let known = st.known.as_ref().unwrap();
            // The first of a project says what the rest will take.
            let first =
                !known.contains_key(like) && st.claims.iter().any(|(w, c)| w != who && c.running && c.like == like);
            let others = st.claims.iter().filter(|(w, _)| *w != who).map(|(w, c)| Held {
                who: w.clone(),
                bytes: expect(c, known),
                running: c.running,
                idle: c.used.elapsed(),
                rests: c.used.elapsed() >= c.took.clamp(RECENT.0, RECENT.1),
            });
            let verdict =
                if first && !asked { Verdict::Wait } else { decide(others.collect(), st.loose, need, budget, asked) };
            match verdict {
                Verdict::Start(gone) => {
                    for w in &gone {
                        st.claims.remove(w);
                    }
                    let now = Instant::now();
                    let c = st.claims.entry(who.clone()).or_insert_with(|| Claim {
                        like: like.to_string(),
                        server: matches!(who, Who::Server(..)),
                        running: true,
                        now: 0,
                        peak: 0,
                        began: now,
                        used: now,
                        took: Duration::ZERO,
                    });
                    (c.running, c.peak, c.began, c.used) = (true, 0, now, now);
                    drop(st);
                    for w in &gone {
                        tracing::debug!("helpers: {w:?} makes room for {who:?}");
                        stop(w);
                    }
                    return None;
                }
                Verdict::Wait if over() => return None,
                Verdict::Wait if since.elapsed() >= PATIENCE => {
                    return Some(
                        "not checked in the background: other checkers take the memory gittem gives them".into(),
                    );
                }
                Verdict::Wait => st = self.freed.wait_timeout(st, Duration::from_millis(500)).unwrap().0,
            }
        }
    }

    /// It is done, and what stays of it may make room for others. `complete`: it did all its work.
    pub fn done(&self, who: &Who, complete: bool) {
        let mut st = self.state.lock().unwrap();
        let Some(c) = st.claims.get_mut(who) else { return };
        (c.running, c.used, c.took) = (false, Instant::now(), c.began.elapsed());
        let server = c.server;
        let (like, peak) = (c.like.clone(), c.peak);
        if peak == 0 {
            // Over before the first look: what stays of it isn't known yet.
            let known = st.known().get(&like).copied().unwrap_or(0);
            st.claims.get_mut(who).unwrap().now = known;
        }
        // One that was stopped hadn't grown to its size: for a project nobody knows, that says nothing.
        if complete || server || st.known().contains_key(&like) {
            st.remember(&like, peak, complete);
        }
        drop(st);
        self.freed.notify_all();
    }

    /// Someone uses it.
    pub fn used(&self, who: &Who) {
        if let Some(c) = self.state.lock().unwrap().claims.get_mut(who) {
            c.used = Instant::now();
        }
    }

    /// The worktree whose check runs in `dir`.
    pub fn at(&self, dir: &Path) -> Option<Who> {
        let st = self.state.lock().unwrap();
        st.claims.keys().find(|w| matches!(w, Who::Checks(wt) if dir.starts_with(wt))).cloned()
    }

    /// What each holds now.
    pub fn measured(&self, sizes: &HashMap<Who, u64>, loose: u64) {
        let mut st = self.state.lock().unwrap();
        st.loose = loose;
        // Most checks are over between two looks: what stays of them says what they take.
        let mut grown = Vec::new();
        for (w, c) in &mut st.claims {
            c.now = sizes.get(w).copied().unwrap_or(0);
            c.peak = c.peak.max(c.now);
            grown.push((c.like.clone(), c.peak, c.server || !c.running));
        }
        for (like, peak, settled) in grown {
            // The first run of a project counts when it is over: until then it still grows.
            if settled || st.known().contains_key(&like) {
                st.remember(&like, peak, false);
            }
        }
        st.claims.retain(|_, c| c.running || c.now > 0 || c.began.elapsed() < GROWS);
        drop(st);
        self.freed.notify_all();
    }

    /// Something runs whose size isn't known yet.
    pub fn learns(&self) -> bool {
        let mut st = self.state.lock().unwrap();
        let State { claims, known: Some(known), .. } = &mut *st else { return false };
        claims.values().any(|c| c.running && !known.contains_key(&c.like))
    }

    pub fn is_empty(&self) -> bool {
        self.state.lock().unwrap().claims.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    fn who(n: &str) -> Who {
        Who::Checks(n.into())
    }

    fn held(n: &str, gb: u64, running: bool, idle: u64) -> Held {
        Held { who: who(n), bytes: gb * GB, running, idle: Duration::from_secs(idle), rests: idle >= 30 }
    }

    #[test]
    fn the_longest_unused_make_room_and_running_ones_dont() {
        let two = || vec![held("a", 4, false, 40), held("b", 3, false, 90)];
        assert_eq!(decide(two(), 0, GB, 8 * GB, false), Verdict::Start(vec![]), "it fits");
        assert_eq!(decide(two(), 0, 4 * GB, 8 * GB, false), Verdict::Start(vec![who("b")]));
        assert_eq!(decide(two(), 0, 7 * GB, 8 * GB, false), Verdict::Start(vec![who("b"), who("a")]));
        assert_eq!(decide(vec![held("a", 4, true, 90)], 0, 5 * GB, 8 * GB, false), Verdict::Wait);
        assert_eq!(decide(vec![], 4 * GB, 5 * GB, 8 * GB, false), Verdict::Wait);
        // Used a moment ago: whoever nobody waits for doesn't push it out.
        assert_eq!(decide(vec![held("a", 4, false, 5)], 0, 5 * GB, 8 * GB, false), Verdict::Wait);
        assert_eq!(decide(vec![held("a", 4, false, 5)], 0, 5 * GB, 8 * GB, true), Verdict::Start(vec![who("a")]));
        // Someone waits: it starts, whatever runs.
        assert_eq!(decide(vec![held("a", 4, true, 5)], 0, 5 * GB, 8 * GB, true), Verdict::Start(vec![]));
        // More than the budget by itself: alone.
        assert_eq!(decide(vec![], 0, 20 * GB, 8 * GB, false), Verdict::Start(vec![]));
        assert_eq!(decide(vec![held("a", 1, true, 90)], 0, 20 * GB, 8 * GB, false), Verdict::Wait);
    }

    #[test]
    fn remembers_the_most_and_forgets_slowly() {
        assert_eq!(learn(None, 0, true), None, "ended before it was measured");
        assert_eq!(learn(Some(4), 0, true), Some(4));
        assert_eq!(learn(Some(4), 6, false), Some(6));
        assert_eq!(learn(Some(8), 4, true), Some(7));
        assert_eq!(learn(Some(8), 4, false), Some(8), "it was stopped before it had grown");
    }

    #[test]
    fn the_second_worktree_waits_for_the_first_by_what_the_project_took() {
        let room = Room::default();
        let like = format!("checks {}", uuid::Uuid::new_v4());
        let (a, b, c) = (who("/a"), who("/b"), who("/c"));
        let none = |_: &Who| panic!("nothing is to stop");
        let never = || false;
        assert_eq!(room.take_of(8 * GB, &a, &like, false, &never, &none), None);
        // Nobody knows yet what one takes: the first is measured before a second begins.
        assert!(room.learns());
        assert_eq!(room.take_of(8 * GB, &b, &like, false, &|| true, &none), None);
        assert!(!room.state.lock().unwrap().claims.contains_key(&b));
        // Nor does its size a moment after it began say so.
        room.measured(&HashMap::from([(a.clone(), GB / 100)]), 0);
        assert!(room.learns());
        assert_eq!(room.take_of(8 * GB, &b, &like, false, &|| true, &none), None);
        assert!(!room.state.lock().unwrap().claims.contains_key(&b));
        room.measured(&HashMap::from([(a.clone(), 5 * GB)]), 0);
        room.done(&a, true);
        assert!(!room.learns());
        // Another worktree of the project is expected to take as much, and `a` was used just now.
        let t = Instant::now();
        let late = || t.elapsed() > Duration::from_millis(100);
        assert_eq!(room.take_of(8 * GB, &b, &like, false, &late, &none), None);
        assert!(!room.state.lock().unwrap().claims.contains_key(&b), "it gave up: nothing is held for it");
        std::thread::scope(|s| {
            let waits = s.spawn(|| room.take_of(8 * GB, &b, &like, false, &never, &none));
            std::thread::sleep(Duration::from_millis(100));
            assert!(!waits.is_finished());
            room.state.lock().unwrap().claims.get_mut(&a).unwrap().began -= GROWS;
            room.measured(&HashMap::new(), 0);
            assert_eq!(waits.join().unwrap(), None, "the first ended");
        });
        // `b` has only begun, and counts as what it will take: someone who asks doesn't wait.
        assert_eq!(room.take_of(8 * GB, &c, &like, true, &never, &none), None);
        assert_eq!(room.at(Path::new("/b/src")), Some(b));
        // A hub started later knows it too.
        let mut later = State::default();
        assert_eq!(later.known().get(&like), Some(&(5 * GB)));
    }
}
