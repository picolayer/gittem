//! Stale and inconsistent agent context.
//!
//! Instructions rot quietly: a CLAUDE.md keeps telling agents to run a script that was renamed,
//! to look in a folder that moved, to call a function that was deleted, to use yarn in a repo that
//! switched to pnpm, or that the project runs on Node 18 when .nvmrc says 22. Agents follow these
//! literally. This module checks every instruction file (standing rules, commands and skills)
//! against the repository and against the other instruction files:
//!
//! - `stale`: paths, package scripts, make/just targets and code names that don't exist, and
//!   files that haven't changed while the code around them did;
//! - `inconsistent`: package managers and runtime versions that disagree with the repo's lockfiles
//!   and version files, or with each other;
//! - `silent`: rules that never reach their agent (paths no file has, settings it doesn't read);
//! - `bloat`: more standing instructions than an agent should load into every session.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use crate::index::CodeIndex;
use crate::rules::{AgentCoverage, Finding, Pointer, RuleFile, RuleRef};

mod ages;
mod installed;
mod mentions;
mod repo;
mod silent;

use ages::ages;
pub use mentions::{as_repo_path, path_tokens};
use mentions::{
    check_command, checkable, code_names, command_snippets, commands, ignored, path_exists, version_mentions,
};
use repo::{Repo, Truth, cmp_ver, read, scan_repo};

/// Standing instructions above this many bytes (~10k tokens) cost every session real context.
const BLOAT_BYTES: u64 = 40 * 1024;
/// A file counts as out of date after this many days without a change...
const STALE_DAYS: u64 = 120;
/// ...while at least this many commits landed in what it covers.
const STALE_COMMITS: u64 = 200;
const MAX_REFS: usize = 40;

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("valid regex"))
}

struct Line<'a> {
    path: &'a str,
    no: usize,
    text: &'a str,
}

fn reference(l: &Line, note: Option<String>) -> RuleRef {
    let t = l.text.trim().trim_start_matches(['-', '*', '>', ' ']).trim();
    let mut text: String = t.chars().take(180).collect();
    if t.chars().count() > 180 {
        text.push('…');
    }
    if let Some(n) = note {
        text = format!("{n} · {text}");
    }
    RuleRef { path: l.path.to_string(), line: l.no, text }
}

#[derive(Default)]
struct Mentions<'a> {
    pm: BTreeMap<&'static str, Vec<RuleRef>>,
    versions: BTreeMap<&'static str, Vec<(String, RuleRef, &'a str)>>,
}

// ---------------------------------------------------------------------------------------------

fn finding(
    kind: &str,
    severity: &str,
    scope: &str,
    title: String,
    detail: String,
    present_in: Vec<String>,
    rules: Vec<RuleRef>,
) -> Finding {
    Finding {
        kind: kind.into(),
        severity: severity.into(),
        scope: scope.into(),
        title,
        detail,
        present_in,
        missing_for: vec![],
        missing_files: vec![],
        rules,
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn kb(b: u64) -> String {
    format!("{} KB", (b + 512) / 1024)
}

/// What a text says about the repository that isn't true any more: paths that don't exist,
/// commands that can't run, names no code has.
#[derive(Default)]
pub struct Stale {
    pub paths: Vec<RuleRef>,
    pub commands: Vec<RuleRef>,
    pub names: Vec<RuleRef>,
}

/// Checks texts against one repository, scanning it once.
pub struct Checker<'r> {
    root: &'r Path,
    repo: Repo,
    idx: Option<&'r CodeIndex>,
    /// Third-party packages installed here, read when a name isn't in the code.
    installed: OnceLock<installed::Installed>,
}

impl<'r> Checker<'r> {
    pub fn new(root: &'r Path, idx: Option<&'r CodeIndex>) -> Self {
        Checker { root, repo: scan_repo(root), idx, installed: OnceLock::new() }
    }

    /// What each text says that isn't true. A text's path is its own place in the repository,
    /// which relative references start from. Names are looked up in one pass over the code.
    pub fn stale(&self, texts: &[(&str, &str)]) -> Vec<Stale> {
        let mut out: Vec<Stale> =
            texts.iter().map(|(path, text)| check_lines(self.root, &self.repo, None, path, "", text, None)).collect();
        if let Some(idx) = self.idx {
            for (s, (path, text)) in out.iter_mut().zip(texts) {
                s.names = unknown_names(&self.repo, idx, path, text);
            }
            let all: Vec<String> = out
                .iter()
                .flat_map(|s| s.names.iter().filter_map(|r| r.text.split('`').nth(1).map(String::from)))
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            let t = std::time::Instant::now();
            let found = idx.files_containing(&all);
            tracing::debug!("docs: {} names looked up in the code in {} ms", all.len(), t.elapsed().as_millis());
            for s in &mut out {
                s.names.retain(|r| r.text.split('`').nth(1).is_none_or(|n| !found.contains_key(n)));
            }
            // A name the text's own subject defines: an installed package the text names (the
            // SDK a doc explains) has it in its sources.
            for (s, (_, text)) in out.iter_mut().zip(texts) {
                if s.names.is_empty() {
                    continue;
                }
                let names: Vec<String> =
                    s.names.iter().filter_map(|r| r.text.split('`').nth(1).map(String::from)).collect();
                let installed = self.installed.get_or_init(|| installed::Installed::scan(self.root));
                let mut theirs: HashSet<String> = HashSet::new();
                for dir in installed.named_in(text) {
                    theirs.extend(installed::defined_in(dir, &names));
                }
                s.names.retain(|r| r.text.split('`').nth(1).is_none_or(|n| !theirs.contains(n)));
            }
        }
        out
    }

    /// Whether a project-relative path exists (or is ignored, so its absence says nothing).
    pub fn exists(&self, p: &str) -> bool {
        self.repo.paths.contains(p) || self.root.join(p).exists() || ignored(&self.repo, p)
    }

    /// Whether `p`, written in a file in `dir`, names something that exists: relative to the file,
    /// to the root, as a module and member, or as the end of some path.
    pub fn resolves(&self, dir: &str, p: &str) -> bool {
        path_exists(self.root, &self.repo, dir, "", p)
    }
}

/// `../src/a.py` from `docs/arch` → `docs/src/a.py`; None when it leaves the repository.
pub fn resolve_up(dir: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|c| !c.is_empty()).collect();
    for c in rel.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            c => parts.push(c),
        }
    }
    Some(parts.join("/")).filter(|p| !p.is_empty())
}

static UP_LINK: OnceLock<Regex> = OnceLock::new();

/// Names in backticks that no identifier in the index has (before looking for them as text).
fn unknown_names(repo: &Repo, idx: &CodeIndex, path: &str, text: &str) -> Vec<RuleRef> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut in_fence = false;
    for (i, raw) in text.lines().enumerate() {
        let tt = raw.trim_start();
        if tt.starts_with("```") || tt.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        let l = Line { path, no: i + 1, text: raw };
        for name in code_names(raw, in_fence) {
            if seen.insert(name.clone())
                && !idx.knows_identifier(&name)
                && !repo.js_deps.iter().any(|d| d.eq_ignore_ascii_case(&name))
            {
                out.push(reference(&l, Some(format!("`{name}` isn't in the code"))));
            }
        }
    }
    out
}

fn check_lines<'a>(
    root: &Path,
    repo: &Repo,
    idx: Option<&CodeIndex>,
    path: &'a str,
    scope: &str,
    text: &str,
    mut mentions: Option<&mut Mentions<'a>>,
) -> Stale {
    let file_dir = path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let mut missing_paths: Vec<RuleRef> = Vec::new();
    let mut broken_cmds: Vec<RuleRef> = Vec::new();
    let mut gone_names: Vec<RuleRef> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut in_fence = false;
    for (i, raw) in text.lines().enumerate() {
        let l = Line { path, no: i + 1, text: raw };
        let tt = raw.trim_start();
        if tt.starts_with("```") || tt.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        for tok in path_tokens(raw) {
            let Some(p) = as_repo_path(&tok) else { continue };
            if !seen.insert(format!("p:{p}")) || !checkable(root, repo, file_dir, &p) {
                continue;
            }
            if !path_exists(root, repo, file_dir, scope, &p) {
                missing_paths.push(reference(&l, Some(format!("`{p}` doesn't exist"))));
            }
        }
        // Links up and out of the file's folder: `[x](../src/a.py)`.
        for c in re(&UP_LINK, r"\]\((\.\./[^)\s#?%]+)").captures_iter(raw) {
            let Some(p) = resolve_up(file_dir, &c[1]) else { continue };
            if seen.insert(format!("p:{p}"))
                && !(repo.paths.contains(&p) || root.join(&p).exists() || ignored(repo, &p))
            {
                missing_paths.push(reference(&l, Some(format!("`{}` doesn't exist", &c[1]))));
            }
        }
        let global = raw.contains(" -g ") || raw.contains("--global") || raw.contains("npm i -g");
        let mut pm_here: HashSet<&str> = HashSet::new();
        for (tool, toks) in command_snippets(raw, in_fence).into_iter().flat_map(commands) {
            if let Some(m) = mentions.as_deref_mut().filter(|_| {
                matches!(tool, "npm" | "pnpm" | "yarn" | "bun" | "uv" | "poetry" | "pipenv")
                    && !global
                    && pm_here.insert(tool)
            }) {
                m.pm.entry(tool).or_default().push(reference(&l, None));
            }
            if let Some(why) = check_command(repo, root, tool, &toks)
                && seen.insert(format!("c:{why}"))
            {
                broken_cmds.push(reference(&l, Some(why)));
            }
        }
        if let Some(m) = mentions.as_deref_mut() {
            for (runtime, v) in version_mentions(raw) {
                m.versions.entry(runtime).or_default().push((v, reference(&l, None), path));
            }
        }
        if let Some(idx) = idx {
            for name in code_names(raw, in_fence) {
                if !seen.insert(format!("n:{name}")) {
                    continue;
                }
                if !idx.knows_identifier(&name) && !repo.js_deps.iter().any(|d| d.eq_ignore_ascii_case(&name)) {
                    gone_names.push(reference(&l, Some(format!("`{name}` isn't in the code"))));
                }
            }
        }
    }
    // Names that are no identifier may still be in the code as text (a metric name, a GraphQL
    // field, a config key): only those found nowhere are gone.
    if let (Some(idx), false) = (idx, gone_names.is_empty()) {
        let names: Vec<String> = gone_names.iter().filter_map(|r| r.text.split('`').nth(1).map(String::from)).collect();
        let found = idx.files_containing(&names);
        gone_names.retain(|r| r.text.split('`').nth(1).is_none_or(|n| !found.contains_key(n)));
    }
    Stale { paths: missing_paths, commands: broken_cmds, names: gone_names }
}

pub fn analyze(
    root: &Path,
    files: &[RuleFile],
    pointers: &[Pointer],
    agents: &[AgentCoverage],
    idx: Option<&CodeIndex>,
) -> Vec<Finding> {
    let repo = scan_repo(root);
    let mut out = Vec::new();
    let mut mentions = Mentions::default();
    let mut texts: Vec<(&RuleFile, String)> = Vec::new();
    for f in files.iter().filter(|f| f.symlink_to.is_none()) {
        let text = f.content.clone().unwrap_or_else(|| read(&root.join(&f.path)));
        texts.push((f, text));
    }

    for (f, text) in &texts {
        let Stale { paths: mut missing_paths, commands: mut broken_cmds, names: mut gone_names } =
            check_lines(root, &repo, idx, &f.path, &f.scope, text, Some(&mut mentions));
        let what = if f.on_demand {
            format!("the {}", f.kind_label.replace("Claude ", ""))
        } else {
            "these instructions".to_string()
        };
        if !missing_paths.is_empty() {
            let n = missing_paths.len();
            missing_paths.truncate(MAX_REFS);
            out.push(finding(
                "stale",
                "warning",
                &f.scope,
                format!("{} points to {} that {} exist", f.path, plural(n, "path", "paths"), if n == 1 { "doesn't" } else { "don't" }),
                format!("Agents reading {what} will look for files and folders that were moved or removed. Update or delete the references."),
                vec![f.path.clone()],
                missing_paths,
            ));
        }
        if !broken_cmds.is_empty() {
            let n = broken_cmds.len();
            broken_cmds.truncate(MAX_REFS);
            out.push(finding(
                "stale",
                "warning",
                &f.scope,
                format!("{} tells agents to run {} that can't run here", f.path, plural(n, "command", "commands")),
                "The scripts, targets or tools these commands name aren't defined in package.json, the Makefile, the justfile or the Python project. An agent will run them, fail, and improvise.".into(),
                vec![f.path.clone()],
                broken_cmds,
            ));
        }
        if !gone_names.is_empty() {
            let n = gone_names.len();
            gone_names.truncate(MAX_REFS);
            out.push(finding(
                "stale",
                if n >= 3 { "warning" } else { "info" },
                &f.scope,
                format!("{} names {} no longer in the code", f.path, plural(n, "function or type", "functions or types")),
                "Nothing in the indexed code defines or uses these names any more: they were probably renamed or removed.".into(),
                vec![f.path.clone()],
                gone_names,
            ));
        }
    }

    out.extend(silent::check(root, &repo, &texts, files, pointers));

    // Package managers the instructions use that the repo doesn't.
    let js_locks: Vec<&str> = ["npm", "pnpm", "yarn", "bun"].into_iter().filter(|p| repo.locks.contains(p)).collect();
    for (pm, refs) in &mentions.pm {
        let (family_locks, present) = match *pm {
            "npm" | "pnpm" | "yarn" | "bun" => (js_locks.clone(), repo.locks.contains(pm)),
            "poetry" => (vec![], repo.locks.contains("poetry") || repo.poetry_project),
            "pipenv" => (vec![], repo.locks.contains("pipenv")),
            "uv" => {
                (vec![], repo.locks.contains("uv") || !(repo.locks.contains("poetry") || repo.locks.contains("pipenv")))
            }
            _ => continue,
        };
        if present {
            continue;
        }
        if matches!(*pm, "npm" | "pnpm" | "yarn" | "bun") && family_locks.is_empty() {
            continue;
        }
        let uses = match *pm {
            "npm" | "pnpm" | "yarn" | "bun" => family_locks.join(" and "),
            _ => ["uv", "poetry", "pipenv"]
                .into_iter()
                .filter(|p| repo.locks.contains(p) || (*p == "poetry" && repo.poetry_project))
                .collect::<Vec<_>>()
                .join(" and "),
        };
        let mut rs = refs.clone();
        let paths: Vec<String> =
            rs.iter().map(|r| r.path.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        rs.truncate(MAX_REFS);
        out.push(finding(
            "inconsistent",
            "warning",
            "",
            format!("Instructions use {pm}{}", if uses.is_empty() { format!(", but the repo has no {pm} lockfile") } else { format!(", the repo uses {uses}") }),
            format!("{} in {} run {pm}. Following them creates a second lockfile or installs different versions than CI does.", plural(refs.len(), "line", "lines"), plural(paths.len(), "file", "files")),
            paths,
            rs,
        ));
    }

    // Runtime versions: against the repo's version files, and between instruction files.
    for (runtime, ms) in &mentions.versions {
        let truths: Vec<&Truth> = repo.versions.iter().filter(|t| t.runtime == *runtime).collect();
        let mut wrong: Vec<RuleRef> = Vec::new();
        let mut why = String::new();
        for (v, r, _) in ms {
            for t in &truths {
                let bad = if t.exact {
                    // Compare at the precision the instruction gives (Python 3 vs 3.12 is fine).
                    let prec = v.split('.').count();
                    let tv: Vec<&str> = t.version.split('.').collect();
                    tv[..prec.min(tv.len())].join(".") != *v
                } else {
                    cmp_ver(v, &t.version) == std::cmp::Ordering::Less
                };
                if bad {
                    let mut r = r.clone();
                    r.text = format!("{runtime} {v} · {}", r.text);
                    wrong.push(r);
                    why = format!("{} {} {}", t.source, if t.exact { "pins" } else { "requires at least" }, t.version);
                    break;
                }
            }
        }
        if !wrong.is_empty() {
            let paths: Vec<String> =
                wrong.iter().map(|r| r.path.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
            out.push(finding(
                "inconsistent",
                "warning",
                "",
                format!("Instructions say {runtime} {}, but {why}", wrong.iter().map(|r| r.text.split(' ').nth(1).unwrap_or("").to_string()).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(" / ")),
                format!("The {runtime} version in the instructions disagrees with the repo. Agents will write code for the wrong version and pick incompatible dependencies."),
                paths,
                wrong,
            ));
            continue;
        }
        // No repo truth (or it agrees): do the files agree with each other?
        // Only files that apply to the same folder: a package may run its own version.
        let scope_of: HashMap<&str, &str> = files.iter().map(|f| (f.path.as_str(), f.scope.as_str())).collect();
        let mut by_scope: BTreeMap<&str, Vec<&(String, RuleRef, &str)>> = BTreeMap::new();
        for m in ms {
            by_scope.entry(scope_of.get(m.2).copied().unwrap_or("")).or_default().push(m);
        }
        for (_, ms) in by_scope {
            let distinct: std::collections::BTreeSet<&str> = ms.iter().map(|(v, _, _)| v.as_str()).collect();
            let files_with: std::collections::BTreeSet<&str> = ms.iter().map(|(_, _, p)| *p).collect();
            if distinct.len() > 1 && files_with.len() > 1 {
                let refs: Vec<RuleRef> = ms
                    .iter()
                    .map(|(v, r, _)| RuleRef { text: format!("{runtime} {v} · {}", r.text), ..r.clone() })
                    .take(MAX_REFS)
                    .collect();
                out.push(finding(
                "inconsistent",
                "warning",
                "",
                format!("Instruction files disagree on the {runtime} version: {}", distinct.iter().copied().collect::<Vec<_>>().join(" vs ")),
                format!("Different agents are told different {runtime} versions. Pin it once (a version file) and refer to that."),
                files_with.iter().map(|s| s.to_string()).collect(),
                refs,
            ));
            }
        }
    }

    // Standing files that haven't kept up with the code they describe.
    let standing: Vec<(&str, &str)> = files
        .iter()
        .filter(|f| !f.on_demand && !f.personal && !f.is_pointer)
        .take(30)
        .map(|f| (f.path.as_str(), f.scope.as_str()))
        .collect();
    if !standing.is_empty() {
        let now = crate::sysdetect::now_ms() / 1000;
        let ages = ages(root, &standing);
        for (path, scope) in &standing {
            let Some(Some((ts, commits))) = ages.get(*path) else { continue };
            let days = now.saturating_sub(*ts) / 86_400;
            if days >= STALE_DAYS && *commits >= STALE_COMMITS {
                let months = days / 30;
                out.push(finding(
                    "stale",
                    "info",
                    scope,
                    format!(
                        "{path} hasn't changed in {} while {} landed",
                        if months >= 2 { format!("{months} months") } else { format!("{days} days") },
                        plural(*commits as usize, "commit", "commits")
                    ),
                    format!(
                        "The code {} kept moving; the instructions didn't. Worth a read-through for outdated advice.",
                        if scope.is_empty() { "in this repo".to_string() } else { format!("under {scope}/") }
                    ),
                    vec![path.to_string()],
                    vec![],
                ));
            }
        }
    }

    // Too much standing context. Rules limited to some paths aren't in every session.
    let size: HashMap<&str, u64> = files.iter().filter(|f| !f.path_scoped).map(|f| (f.path.as_str(), f.size)).collect();
    let mut by_set: BTreeMap<Vec<String>, (u64, Vec<String>)> = BTreeMap::new();
    for a in agents.iter().filter(|a| a.has_instructions) {
        let set: Vec<String> = crate::rules::effective(files, pointers, &a.id, "")
            .iter()
            .filter(|f| !f.path_scoped)
            .map(|f| f.path.clone())
            .collect();
        let total: u64 = set.iter().filter_map(|p| size.get(p.as_str())).sum();
        if total > BLOAT_BYTES {
            let mut fs = set;
            fs.sort();
            let e = by_set.entry(fs).or_insert((total, vec![]));
            e.1.push(a.name.clone());
        }
    }
    for (fs, (total, names)) in by_set {
        out.push(finding(
            "bloat",
            "info",
            "",
            format!("{} {} {} (~{}k tokens) of instructions into every session", names.join(", "), if names.len() == 1 { "loads" } else { "load" }, kb(total), total / 4 / 1000),
            "Long standing instructions crowd out the task and get followed less reliably. Move detail into scoped files (a CLAUDE.md or AGENTS.md per package, rules limited to paths), skills or docs the agent opens on demand.".into(),
            fs,
            vec![],
        ));
    }
    out
}
