//! Credentials in a change: the lines it adds, in the checkout and in the commits not on the base
//! yet, read for tokens, keys and passwords. A value is never part of what is said: only where it
//! is, what it is and how it starts.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::Serialize;

use crate::checks::{Check, Kind};
use crate::git;

pub mod check;
pub mod formats;
mod gitleaks;
#[cfg(test)]
mod tests;

use formats::Hit;
use gitleaks::Gitleaks;

/// Commits of a branch that are read, newest first.
const MAX_COMMITS: &str = "--max-count=200";
/// A longer value shows its first four characters; of a shorter one they would say too much.
const SHOWN_FROM: usize = 16;

/// A credential in a change, without its value.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Found {
    pub path: String,
    /// In the checkout; None when only a commit has it.
    pub line: Option<usize>,
    /// "a GitHub token"
    pub what: String,
    /// Its first four characters, when it is long enough.
    pub starts: Option<String>,
    /// Known by its format or from the secrets store, not guessed from a name.
    pub sure: bool,
    /// The commit that added it.
    pub commit: Option<String>,
    /// The remote branch that has that commit.
    pub pushed: Option<String>,
}

/// Lines added to one file.
#[derive(Default)]
struct Added {
    path: String,
    commit: Option<String>,
    /// Their number in the new file.
    at: Vec<usize>,
    text: String,
}

/// A hit with the value it is about, kept inside this module.
struct Raw {
    path: String,
    hit: Hit,
    /// The line, and the one before it when that was added too.
    around: String,
    commit: Option<String>,
}

/// What the repository says about credentials: its own entry in the checks, and gitleaks' files.
struct Rules {
    id: String,
    own: Option<Check>,
    gitleaks: Gitleaks,
}

impl Rules {
    fn load(root: &Path) -> Rules {
        let own = crate::checks::load(root).checks.into_iter().find(|c| c.kind == Kind::Credentials);
        let id = own.as_ref().map_or(check::ID, |c| c.id.as_str()).to_string();
        Rules { id, own, gitleaks: Gitleaks::load(root) }
    }

    fn covers(&self, path: &str) -> bool {
        self.own.as_ref().is_none_or(|c| c.applies_to(path))
    }

    fn scan(&self, path: &str, text: &str) -> Vec<Hit> {
        let mut out = if self.gitleaks.only { vec![] } else { formats::scan(path, text) };
        // Tests and documents are full of made-up ones. What is known by its format can still be real.
        if formats::pretend(path) {
            out.retain(|h| h.sure && h.what != formats::PRIVATE_KEY_NAME);
        }
        for h in self.gitleaks.scan(path, text) {
            if !out.iter().any(|o| o.line == h.line && o.value == h.value) {
                out.push(h);
            }
        }
        out
    }

    /// Whether the line, or the one above it, says the value is no credential.
    fn allowed(&self, r: &Raw) -> bool {
        let line = r.around.lines().last().unwrap_or("");
        crate::checks::allowed(&r.around, &self.id) || self.gitleaks.allows(&r.path, r.hit.line, line, &r.hit.value)
    }
}

/// The added lines of `git diff -U0` or `git log -p -U0` (with `%x00%H` before each commit), and
/// the lines taken out.
fn added(out: &str) -> (Vec<Added>, HashSet<(Option<String>, String)>) {
    let mut files: Vec<Added> = Vec::new();
    let mut gone = HashSet::new();
    let mut commit: Option<String> = None;
    let (mut old, mut new, mut at) = (0usize, 0usize, 0usize);
    let mut open = false;
    for l in out.split('\n') {
        // Inside a hunk its counts say what a line is: an added `++ b/x` looks like a header.
        if new > 0
            && let Some(t) = l.strip_prefix('+')
        {
            new -= 1;
            if open && let Some(f) = files.last_mut() {
                f.at.push(at);
                f.text.push_str(t.trim_end_matches('\r'));
                f.text.push('\n');
            }
            at += 1;
        } else if old > 0
            && let Some(t) = l.strip_prefix('-')
        {
            old -= 1;
            gone.insert((commit.clone(), t.trim().to_string()));
        } else if let Some(c) = l.strip_prefix('\0') {
            commit = Some(c.to_string());
            open = false;
        } else if l.starts_with("diff --git ") {
            open = false;
        } else if let Some(p) = l.strip_prefix("+++ ") {
            open = false;
            if let Some(path) = git::diff_path(p, "b/") {
                files.push(Added { path, commit: commit.clone(), ..Default::default() });
                open = true;
            }
        } else if l.starts_with("@@ ") {
            let mut w = l.split(' ').skip(1);
            let mut side = || {
                let s = w.next().unwrap_or("").trim_start_matches(['-', '+']);
                let (a, n) = s.split_once(',').unwrap_or((s, "1"));
                (a.parse().unwrap_or(1), n.parse().unwrap_or(0))
            };
            (_, old) = side();
            (at, new) = side();
        }
    }
    (files, gone)
}

/// The hits in added lines that weren't there before the change in another place.
fn hits(rules: &Rules, files: &[Added], gone: &HashSet<(Option<String>, String)>, store: Option<&Store>) -> Vec<Raw> {
    let mut out = Vec::new();
    for f in files.iter().filter(|f| rules.covers(&f.path)) {
        let mut found = rules.scan(&f.path, &f.text);
        if let Some(s) = store {
            for (i, l) in f.text.lines().enumerate() {
                if let Some((name, value)) = s.find(l) {
                    // What it is by its format says less than which one it is.
                    found.retain(|h| h.line != i + 1);
                    found.push(Hit {
                        line: i + 1,
                        what: format!("the value of the secret `{name}`"),
                        value,
                        sure: true,
                    });
                }
            }
        }
        if found.is_empty() {
            continue;
        }
        let lines: Vec<&str> = f.text.lines().collect();
        for mut hit in found {
            let i = hit.line - 1;
            let moved = gone.iter().any(|(c, l)| *c == f.commit && l.contains(&hit.value));
            if moved {
                continue;
            }
            let next_to = i > 0 && f.at[i] == f.at[i - 1] + 1;
            let around = if next_to { format!("{}\n{}", lines[i - 1], lines[i]) } else { lines[i].to_string() };
            hit.line = f.at[i];
            out.push(Raw { path: f.path.clone(), hit, around, commit: f.commit.clone() });
        }
    }
    out
}

fn whole(path: &str, text: String) -> Added {
    Added { path: path.into(), commit: None, at: (1..=text.lines().count()).collect(), text }
}

fn read(root: &Path, path: &str) -> Option<String> {
    let p = root.join(path);
    let small = std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file() && m.len() <= crate::checks::MAX_FILE_BYTES);
    small.then(|| std::fs::read_to_string(p).ok()).flatten()
}

/// The lines the checkout has and `base` hasn't, of these files or of all.
fn in_checkout(root: &Path, base: &str, only: Option<&[String]>) -> (Vec<Added>, HashSet<(Option<String>, String)>) {
    let mut args = vec!["--literal-pathspecs", "diff", "-U0", "--relative", base, "--"];
    args.extend(only.into_iter().flatten().map(String::as_str));
    let (mut files, gone) = added(&git::read(root, &args).unwrap_or_default());
    let list = |only: &[String]| -> Option<Vec<String>> {
        let mut args = vec!["--literal-pathspecs", "ls-files", "-z", "--others", "--exclude-standard", "--"];
        args.extend(only.iter().map(String::as_str));
        let out = git::read(root, &args)?;
        Some(out.split('\0').filter(|p| !p.is_empty()).map(String::from).collect())
    };
    // Asked for the edited files alone, git doesn't walk a large repository.
    let untracked = match only {
        Some(o) => list(o).map(Arc::new),
        None => crate::gitstate::files(root, || list(&[])),
    };
    for p in untracked.iter().flat_map(|u| u.iter()) {
        files.extend(read(root, p).map(|t| whole(p, t)));
    }
    (files, gone)
}

/// The lines the commits of `base..tip` add, one by one: what a later commit takes out again is
/// still in the history that is pushed.
fn in_commits(root: &Path, base: &str, tip: &str) -> (Vec<Added>, HashSet<(Option<String>, String)>) {
    let range = format!("{base}..{tip}");
    let args = [
        "log",
        "-p",
        "-U0",
        "--no-ext-diff",
        "--no-textconv",
        "--no-merges",
        "--relative",
        MAX_COMMITS,
        "--format=%x00%H",
        &range,
    ];
    added(&git::read(root, &args).unwrap_or_default())
}

fn shown(r: &Raw, line: Option<usize>, commit: Option<String>) -> Found {
    let v = &r.hit.value;
    Found {
        path: r.path.clone(),
        line,
        what: r.hit.what.clone(),
        starts: (v.chars().count() >= SHOWN_FROM).then(|| v.chars().take(4).collect()),
        sure: r.hit.sure,
        commit,
        pushed: None,
    }
}

/// The remote branch that has a commit, if one does.
fn remote_with(root: &Path, commit: &str) -> Option<String> {
    let args = ["for-each-ref", "--count=1", "--contains", commit, "--format=%(refname:short)", "refs/remotes"];
    git::read_trimmed(root, &args).filter(|s| !s.is_empty())
}

/// The credentials a change adds: in the checkout first, then those only its commits have.
/// `store`: compare with the values in gittem's secrets store too.
pub fn of_change(root: &Path, base: &str, store: bool) -> (Vec<Found>, Vec<String>) {
    let rules = Rules::load(root);
    let store = store.then(|| Store::open(root)).flatten();
    let (now, gone) = in_checkout(root, base, None);
    let (past, past_gone) = in_commits(root, base, "HEAD");
    let here = hits(&rules, &now, &gone, store.as_ref());
    let there = hits(&rules, &past, &past_gone, store.as_ref());
    // The oldest commit that added each value.
    let first: HashMap<&str, &str> =
        there.iter().filter_map(|r| Some((r.hit.value.as_str(), r.commit.as_deref()?))).collect();
    let mut out: Vec<Found> = here
        .iter()
        .filter(|r| !rules.allowed(r))
        .map(|r| shown(r, Some(r.hit.line), first.get(r.hit.value.as_str()).map(|c| c.to_string())))
        .collect();
    let mut seen: HashSet<&str> = here.iter().map(|r| r.hit.value.as_str()).collect();
    for r in there.iter().filter(|r| !rules.allowed(r)) {
        if seen.insert(&r.hit.value) {
            out.push(shown(r, None, first.get(r.hit.value.as_str()).map(|c| c.to_string())));
        }
    }
    with_remotes(root, &mut out);
    (out, rules.gitleaks.notes)
}

fn with_remotes(root: &Path, found: &mut [Found]) {
    let mut asked: HashMap<String, Option<String>> = HashMap::new();
    for f in found {
        if let Some(c) = &f.commit {
            f.pushed = asked.entry(c.clone()).or_insert_with(|| remote_with(root, c)).clone();
        }
    }
}

/// The credentials these files gained since `base`, after an edit. The files are read first: the
/// diff is only asked for when one of them holds something.
pub fn of_edit(root: &Path, base: &str, files: &[String]) -> Vec<Found> {
    let holds = |p: &String| read(root, p).is_some_and(|t| !formats::scan(p, &t).is_empty());
    let own_rules = root.join(".gitleaks.toml").is_file();
    let mine: Vec<String> = files.iter().filter(|p| own_rules || holds(p)).cloned().collect();
    if mine.is_empty() {
        return vec![];
    }
    let rules = Rules::load(root);
    let (now, gone) = in_checkout(root, base, Some(&mine));
    let here = hits(&rules, &now, &gone, None);
    here.iter().filter(|r| !rules.allowed(r)).map(|r| shown(r, Some(r.hit.line), None)).collect()
}

/// The credentials of a branch's commits that a remote has. The commits are read once.
pub fn pushed(root: &Path, base: &str, tip: &str) -> Vec<Found> {
    type Seen = HashMap<(String, String), Arc<Vec<Found>>>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let key = (base.to_string(), tip.to_string());
    let kept = SEEN.lock().unwrap().get_or_insert_default().get(&key).cloned();
    let all = kept.unwrap_or_else(|| {
        let (past, gone) = in_commits(root, base, tip);
        let rules = Rules::load(root);
        let there = hits(&rules, &past, &gone, None);
        // Said to be made up in a later commit counts for the earlier one.
        let fine: HashSet<&str> = there.iter().filter(|r| rules.allowed(r)).map(|r| r.hit.value.as_str()).collect();
        let mut first: BTreeMap<&str, Found> = BTreeMap::new();
        for r in there.iter().filter(|r| r.hit.sure && !fine.contains(r.hit.value.as_str())) {
            first.insert(&r.hit.value, shown(r, None, r.commit.clone()));
        }
        let all = Arc::new(first.into_values().collect::<Vec<_>>());
        let mut seen = SEEN.lock().unwrap();
        let seen = seen.get_or_insert_default();
        if seen.len() > 1000 {
            seen.clear();
        }
        seen.insert(key, all.clone());
        all
    });
    let mut out = all.to_vec();
    with_remotes(root, &mut out);
    out.retain(|f| f.pushed.is_some());
    out
}

/// The values of the project's secrets, to look for.
struct Store(Vec<crate::secrets::Redactor>);

impl Store {
    /// None when the project has none: the key of the store isn't asked for then.
    fn open(root: &Path) -> Option<Store> {
        let all = crate::secrets::stored_values(root);
        (!all.is_empty()).then_some(Store(all))
    }

    fn find(&self, line: &str) -> Option<(String, String)> {
        self.0.iter().find_map(|r| r.find(line)).map(|(n, v)| (n.to_string(), v))
    }
}
