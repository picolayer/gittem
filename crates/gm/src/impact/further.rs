//! From the files that use changed code to the tests behind them: how far a change is followed.
//! Between a framework's core and a test there are often four or five files, and between an
//! application's code and its tests one or two. So a change is followed on for as long as the tests
//! it reaches stay a small part of the suite; where that ends, the report says how many more it
//! reaches.

use std::collections::{BTreeSet, HashMap, VecDeque};

use serde::Serialize;

use super::reach::carried_names;
use super::users::Follow;
use super::{Link, is_test_path};
use crate::index::CodeIndex;

/// Every change is followed this far, and none further than `FAR` unless asked.
const NEAR: usize = 2;
const FAR: usize = 5;
/// Tests a longer way may select in a small suite; in a large one, a sixth of it.
const FEW: usize = 40;

/// Test files past the depth the change was followed to.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Further {
    /// How many more are reached (at least).
    pub tests: usize,
    /// The `depth` that selects them.
    pub depth: usize,
}

impl Further {
    pub fn note(&self, followed: usize) -> String {
        format!(
            "followed the change through {followed} files; {} more test file(s) use it from further away \
             (`--depth {}` selects them)",
            self.tests, self.depth
        )
    }
}

/// Carries the change on from `links`: in each impacted file, the functions and classes that use
/// what reached it, to the files using their names. Tests don't carry it further; test
/// infrastructure (helpers, builders) does, to the tests that use it, one hop past the depth.
/// `depth` 0 follows as far as pays. Returns the depth, and what is past it.
pub(super) fn carry(
    idx: &CodeIndex,
    follow: &Follow,
    changed: &BTreeSet<&str>,
    runnable: &dyn Fn(&str) -> bool,
    depth: usize,
    links: &mut HashMap<String, Link>,
    reached: &mut HashMap<String, BTreeSet<String>>,
) -> (usize, Option<Further>) {
    let within = |l: &Link, d: usize| l.depth <= d || (l.depth == d + 1 && is_test_path(&l.from));
    let tests =
        |links: &HashMap<String, Link>, d: usize| links.iter().filter(|(p, l)| runnable(p) && within(l, d)).count();
    let few = FEW.max(idx.files.iter().filter(|f| runnable(&f.path)).count() / 6);
    let mut far = if depth == 0 { FAR } else { depth };

    let carries = |p: &str| !runnable(p) && p.rsplit('/').next() != Some("conftest.py");
    let mut first: Vec<(String, usize)> =
        links.iter().filter(|(p, _)| carries(p)).map(|(p, l)| (p.clone(), l.depth)).collect();
    first.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
    let mut queue: VecDeque<(String, usize)> = first.into();
    let mut level = 0;
    while let Some((p, d)) = queue.pop_front() {
        // All that is `d` hops away is known: enough of it, and only its test helpers count still.
        if depth == 0 && d > level {
            level = d;
            if d > NEAR && tests(links, d) > few {
                far = far.min(d);
            }
        }
        if d > far || (d == far && !is_test_path(&p)) {
            continue;
        }
        let names = reached.get(&p).cloned().unwrap_or_default();
        let carried = carried_names(idx, &p, &names);
        let deps: BTreeSet<&str> = idx.dependents(&p).into_iter().collect();
        let mut users: BTreeSet<(String, String, String)> = BTreeSet::new();
        for name in &carried {
            users.extend(follow.of(&p, name, &deps, &[]).into_iter().map(|(user, l)| (user, name.clone(), l)));
        }
        // `export default memo(Button)` of a `Button` from elsewhere.
        if !names.contains("*") && !follow.default_export(&p).is_disjoint(&names) {
            users.extend(follow.importing(&p, "default").into_iter().map(|(user, l)| (user, "default".into(), l)));
        }
        for (user, uses, local) in users {
            if user == p || changed.contains(user.as_str()) {
                continue;
            }
            let fresh = !links.contains_key(&user);
            if fresh {
                links.insert(user.clone(), Link { depth: d + 1, from: p.clone(), uses });
                if carries(&user) {
                    queue.push_back((user.clone(), d + 1));
                }
            }
            if fresh || links.get(&user).is_some_and(|x| x.depth == d + 1 && x.from == p) {
                reached.entry(user).or_default().insert(local);
            }
        }
    }
    if depth != 0 {
        return (depth, None);
    }
    let kept = (NEAR + 1..=far).rev().find(|&d| tests(links, d) <= few).unwrap_or(NEAR);
    let more = tests(links, far) - tests(links, kept);
    links.retain(|_, l| within(l, kept));
    reached.retain(|p, _| links.contains_key(p));
    (kept, (more > 0).then_some(Further { tests: more, depth: far }))
}
