//! Breaks that are meant. A commit that says so (`feat!: …`, a `BREAKING CHANGE:` footer) accepts
//! what it breaks itself, not what a later commit breaks in the same file. Before there is a
//! commit, `gm check --record contract-breaks` writes them to `.gittem/known/contract-breaks.txt`.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use super::{Change, Level, Sides, compare};
use crate::checks::known;
use crate::git;

/// Commits that say they break something, looked into for one change.
const MAX_COMMITS: usize = 30;

/// Whether a commit's message says it breaks callers.
pub fn says_so(message: &str) -> bool {
    let header = message.lines().next().unwrap_or("");
    // `feat(api)!: drop v1`, whatever types the project uses.
    let marked = header.split_once(": ").is_some_and(|(kind, _)| {
        kind.strip_suffix('!').is_some_and(|k| {
            let word = k.split('(').next().unwrap_or(k);
            !word.is_empty() && word.chars().all(|c| c.is_alphanumeric() || c == '-')
        })
    });
    let foot = |l: &str| ["BREAKING CHANGE:", "BREAKING-CHANGE:"].iter().any(|m| l.starts_with(m));
    marked || message.lines().any(foot)
}

fn recorded(root: &Path) -> BTreeSet<String> {
    let text = std::fs::read_to_string(root.join(known::path(super::check::ID))).unwrap_or_default();
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect()
}

pub(super) fn mark(root: &Path, base_sha: &str, changes: &mut [Change]) {
    let known = recorded(root);
    for c in changes.iter_mut().filter(|c| c.level == Level::Breaking && known.contains(&c.id())) {
        c.accepted = Some(known::path(super::check::ID));
    }
    if !changes.iter().any(Change::open) {
        return;
    }
    let range = format!("{base_sha}..HEAD");
    let log = git::read(root, &["log", "--no-merges", "--format=%H%x00%B%x01", &range]).unwrap_or_default();
    let commits = log.split('\u{1}').filter_map(|c| c.trim_start().split_once('\0')).filter(|(_, m)| says_so(m));
    let mut meant: HashMap<String, String> = HashMap::new();
    for (sha, _) in commits.take(MAX_COMMITS) {
        let files =
            git::read(root, &["diff", "--name-only", "--no-renames", "--relative", "-z", &format!("{sha}^"), sha]);
        let files: Vec<String> =
            files.unwrap_or_default().split('\0').filter(|p| !p.is_empty()).map(String::from).collect();
        let parent = format!("{sha}^");
        let there = compare(&Sides { root, from: &parent, to: Some(sha) }, &files, true);
        for c in there.changes {
            meant.entry(c.id()).or_insert_with(|| sha[..sha.len().min(10)].to_string());
        }
    }
    for c in changes.iter_mut().filter(|c| c.open()) {
        c.accepted = meant.get(&c.id()).map(|sha| format!("commit {sha}"));
    }
}

/// Write the breaks of the change as meant. What the file already had stays while the change
/// still has it, and goes once the base does too.
pub fn record(root: &Path, base: Option<&str>) -> anyhow::Result<String> {
    let root = root.canonicalize()?;
    let cfg = crate::checks::load(&root);
    let base = crate::checks::resolve_base(&root, base, cfg.base.as_deref());
    let Some(sha) = &base.base_sha else {
        anyhow::bail!("{}", base.note.unwrap_or_else(|| "no base revision".into()));
    };
    let changed = crate::checks::changed_files(&root, &base).unwrap_or_default();
    let mut found = super::changes(&root, sha, &changed, false).changes;
    found.retain(|c| c.level == Level::Breaking && !c.accepted.as_ref().is_some_and(|a| a.starts_with("commit ")));
    let rel = known::path(super::check::ID);
    let file = root.join(&rel);
    if found.is_empty() {
        std::fs::remove_file(&file).ok();
        return Ok("The change breaks no contract that isn't accepted already: there is nothing to record.".into());
    }
    let mut lines: Vec<String> = found.iter().map(Change::id).collect();
    lines.sort();
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let head = "# Breaks of contracts that are meant. `gm check --record contract-breaks` writes them.";
    std::fs::write(&file, format!("{head}\n{}\n", lines.join("\n")))?;
    let n = lines.len();
    Ok(format!(
        "{n} break{} recorded as meant in {rel}. Commit it with the change, and say in the commit who has to do what.",
        if n == 1 { "" } else { "s" }
    ))
}
