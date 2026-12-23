//! Known violations: what already broke a rule when it was switched on, as a count per file in
//! `.gittem/known/<check id>.txt`. The counts can only go down. A file over its count fails, and so
//! does one under it, so the list can't turn into a permanent exemption.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;

use super::{CheckReport, Mode, Violation};
use crate::git;

pub(super) const DIR: &str = ".gittem/known/";

pub(super) type Counts = BTreeMap<String, usize>;

pub fn path(id: &str) -> String {
    format!("{DIR}{id}.txt")
}

/// `count path` lines; `#` starts a comment.
fn parse(text: &str) -> Result<Counts, usize> {
    let mut out = Counts::new();
    for (i, l) in text.lines().enumerate() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let (n, p) = l.split_once(char::is_whitespace).ok_or(i + 1)?;
        out.insert(p.trim().to_string(), n.parse().map_err(|_| i + 1)?);
    }
    Ok(out)
}

/// The counts recorded for a check; none without a file, or the line that can't be read.
pub(super) fn load(root: &Path, id: &str) -> Option<Result<Counts, usize>> {
    std::fs::read_to_string(root.join(path(id))).ok().map(|t| parse(&t))
}

/// Compare what a check found with what is known. `looked_at` says whether a file was part of
/// this run. Returns what to report, and how many known violations are left.
pub(super) fn compare(
    root: &Path,
    id: &str,
    found: Vec<Violation>,
    known: &Counts,
    looked_at: impl Fn(&str) -> bool,
) -> (Vec<Violation>, usize) {
    let mut now = Counts::new();
    for v in &found {
        *now.entry(v.path.clone()).or_default() += 1;
    }
    let count = |p: &str| (now.get(p).copied().unwrap_or(0), known.get(p).copied().unwrap_or(0));
    let mut out: Vec<Violation> = found
        .into_iter()
        .filter(|v| {
            let (n, k) = count(&v.path);
            n > k
        })
        .map(|mut v| {
            let (n, k) = count(&v.path);
            if k > 0 {
                v.message = format!("{} ({n} in this file, {k} known)", v.message);
            }
            v
        })
        .collect();
    let left = known.iter().map(|(p, k)| now.get(p).copied().unwrap_or(0).min(*k)).sum();
    for (p, k) in known.iter().filter(|(p, _)| looked_at(p)) {
        let n = now.get(p).copied().unwrap_or(0);
        if n < *k {
            let what = if root.join(p).exists() { format!("{n} left here") } else { "this file is gone".into() };
            out.push(Violation {
                path: p.clone(),
                line: None,
                excerpt: None,
                message: format!("{what}, and {k} are recorded: run `gm check --record {id} --shrink`"),
            });
        }
    }
    (out, left)
}

/// Write today's violations of a check to its file. `shrink` lowers counts and never raises one.
pub fn record(root: &Path, id: &str, shrink: bool) -> anyhow::Result<String> {
    let root = root.canonicalize()?;
    let mut cfg = super::load(&root);
    anyhow::ensure!(cfg.found, "no checks in {} of {}", super::CONFIG_PATH, root.display());
    cfg.checks.retain(|c| c.id == id);
    let Some(check) = cfg.checks.first() else { anyhow::bail!("no check `{id}` in {}", super::CONFIG_PATH) };
    anyhow::ensure!(check.enabled, "`{id}` is off (`enabled = false`)");
    anyhow::ensure!(
        check.counts_per_file(),
        "`{id}` can't have known violations: a check of its kind looks at the change, not at files"
    );
    let before = match load(&root, id) {
        Some(Ok(c)) => Some(c),
        Some(Err(line)) if shrink => anyhow::bail!("{}:{line} isn't `count path`", path(id)),
        _ => None,
    };
    anyhow::ensure!(!shrink || before.is_some(), "nothing is recorded for `{id}`: leave --shrink out to record it");
    let mut now = super::engine::counts(&root, &cfg);
    if shrink {
        let old = before.clone().unwrap_or_default();
        now =
            old.into_iter().filter_map(|(p, k)| now.get(&p).map(|n| (p, k.min(*n)))).filter(|(_, n)| *n > 0).collect();
    }
    let (n, files) = (now.values().sum::<usize>(), now.len());
    let was = before.map(|b| b.values().sum::<usize>());
    let file = root.join(path(id));
    if now.is_empty() {
        std::fs::remove_file(&file).ok();
        return Ok(match was {
            Some(_) => format!("No violations of `{id}` are left: removed {}.", path(id)),
            None => format!("Nothing breaks `{id}`: there is nothing to record."),
        });
    }
    let mut text = format!(
        "# Known violations of `{id}`, a count per file. They can only go down:\n# `gm check --record {id} --shrink` lowers them.\n"
    );
    for (p, n) in &now {
        text.push_str(&format!("{n} {p}\n"));
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&file, text)?;
    Ok(format!(
        "{} known violation{} of `{id}` in {files} file{} written to {}{}. Commit it: only new ones fail now.",
        n,
        if n == 1 { "" } else { "s" },
        if files == 1 { "" } else { "s" },
        path(id),
        was.filter(|w| *w != n).map(|w| format!(" (it was {w})")).unwrap_or_default(),
    ))
}

/// What is left of a check's known violations, and how that went.
#[derive(Debug, Serialize)]
pub struct Left {
    pub id: String,
    pub count: usize,
    pub files: Vec<(String, usize)>,
    /// Oldest first: (when, how many were recorded), from the file's history.
    pub trend: Vec<(u64, usize)>,
}

/// The recorded violations of every check, with their history in git.
pub fn left(root: &Path) -> Vec<Left> {
    let Ok(rd) = std::fs::read_dir(root.join(DIR)) else { return vec![] };
    let mut out: Vec<Left> = rd
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_str()?.strip_suffix(".txt")?.to_string();
            let counts = load(root, &id)?.ok()?;
            let mut files: Vec<(String, usize)> = counts.into_iter().collect();
            files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let count = files.iter().map(|f| f.1).sum();
            let log = git::read(root, &["log", "-n", "30", "--format=%H %ct", "--", &path(&id)]).unwrap_or_default();
            let mut trend: Vec<(u64, usize)> = log
                .lines()
                .filter_map(|l| {
                    let (sha, at) = l.split_once(' ')?;
                    let text = git::read(root, &["show", &format!("{sha}:./{}", path(&id))]).unwrap_or_default();
                    Some((at.parse::<u64>().ok()? * 1000, parse(&text).ok()?.values().sum()))
                })
                .collect();
            trend.reverse();
            Some(Left { id, count, files, trend })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Files recorded for checks that no longer exist: said once, on a whole-tree run.
pub(super) fn orphans(root: &Path, r: &CheckReport) -> Vec<String> {
    if r.mode != Mode::Tree {
        return vec![];
    }
    let Ok(rd) = std::fs::read_dir(root.join(DIR)) else { return vec![] };
    let mut v: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".txt").map(String::from))
        // gittem's own check, there only when a change breaks something.
        .filter(|id| id != crate::breaking::check::ID)
        .filter(|id| !r.checks.iter().any(|c| c.def.id == *id))
        .map(|id| format!("{} is for a check that doesn't exist: delete it", path(&id)))
        .collect();
    v.sort();
    v
}
