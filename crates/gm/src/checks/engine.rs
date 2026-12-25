//! Running checks: the tree's files, each read once, and every check over the whole tree or only
//! the files a change touched.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use globset::GlobBuilder;

use super::change::{first_changed_line, modified_since};
use super::files::truncate;
use super::{
    BaseInfo, Check, CheckReport, CheckResult, Config, Kind, MAX_FILE_BYTES, MAX_VIOLATIONS, Mode, Spec, Summary,
    Violation, changed_files, code, files, known, resolve_base, together,
};
use crate::index::skip_dir;

// ---------------------------------------------------------------------------------------------
// Tree

struct Tree {
    root: PathBuf,
    files: Vec<String>,
    dirs: Vec<String>,
}

impl Tree {
    fn walk(root: &Path) -> Tree {
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        let walker = ignore::WalkBuilder::new(root)
            .hidden(false)
            .filter_entry(|e| !e.file_name().to_str().map(skip_dir).unwrap_or(false))
            .build();
        for e in walker.flatten() {
            let Ok(rel) = e.path().strip_prefix(root) else { continue };
            let rel = rel.to_string_lossy().replace('\\', "/");
            if rel.is_empty() {
                continue;
            }
            match e.file_type() {
                Some(t) if t.is_dir() => dirs.push(rel),
                Some(t) if t.is_file() => files.push(rel),
                _ => {}
            }
        }
        files.sort();
        dirs.sort();
        Tree { root: root.to_path_buf(), files, dirs }
    }

    /// Text content, or None for missing, binary and very large files. Read each time: the text
    /// of a large repository's files is hundreds of megabytes.
    fn text(&self, rel: &str) -> Option<String> {
        let p = self.root.join(rel);
        let m = std::fs::metadata(&p).ok()?;
        if !m.is_file() || m.len() > MAX_FILE_BYTES {
            return None;
        }
        let b = std::fs::read(&p).ok()?;
        (!b[..b.len().min(8192)].contains(&0)).then(|| String::from_utf8_lossy(&b).into_owned())
    }
}

// ---------------------------------------------------------------------------------------------
// Running

pub fn run_config(root: &Path, cfg: &Config, mode: Mode, base: Option<&str>, body: Option<&str>) -> CheckReport {
    let start = Instant::now();
    // No checks, nothing to read: a repository without `gittem.toml` costs no walk.
    let tree = if cfg.checks.is_empty() {
        Tree { root: root.to_path_buf(), files: vec![], dirs: vec![] }
    } else {
        Tree::walk(root)
    };
    let needs_git = mode == Mode::Change || cfg.checks.iter().any(|c| c.kind == Kind::Immutable && c.enabled);
    let base_info = if needs_git && cfg.found {
        resolve_base(root, base, cfg.base.as_deref())
    } else {
        BaseInfo { git: super::change::in_git(root), ..Default::default() }
    };
    let mut mode = mode;
    let mut base_info = base_info;
    let changed = if mode == Mode::Change && cfg.found {
        let c = changed_files(root, &base_info);
        if c.is_none() {
            mode = Mode::Tree;
            let why = base_info.note.clone().unwrap_or_else(|| "no base revision".into());
            base_info.note = Some(format!("{why}; checked the whole tree instead"));
        }
        c
    } else {
        None
    };
    let file_set: BTreeSet<String> = tree.files.iter().cloned().collect();
    // Candidate files: every file, or the changed files that still exist.
    // The definition file itself is full of the patterns it forbids, so it is never checked.
    let candidates: Vec<String> = match &changed {
        Some(ch) => ch.iter().filter(|f| file_set.contains(f.as_str())).cloned().collect(),
        None => tree.files.clone(),
    }
    .into_iter()
    .filter(|f| !crate::config::is_file(f) && !f.starts_with(known::DIR))
    .collect();
    let modified = match (&base_info.base_sha, cfg.checks.iter().any(|c| c.kind == Kind::Immutable)) {
        (Some(sha), true) => modified_since(root, sha),
        _ => vec![],
    };

    let touched = match (&base_info.base_sha, &changed) {
        (Some(sha), Some(ch)) if cfg.checks.iter().any(|c| c.kind == Kind::ChangeTogether && c.enabled) => {
            let tracked = crate::git::read(root, &["ls-files", "-z"]).unwrap_or_default();
            let tracked: HashSet<&str> = tracked.split('\0').collect();
            let new: Vec<String> =
                ch.iter().filter(|f| !tracked.contains(f.as_str()) && file_set.contains(*f)).cloned().collect();
            Some(together::changes(root, sha, &new))
        }
        _ => None,
    };
    let ids: HashSet<&str> = cfg.checks.iter().map(|c| c.id.as_str()).collect();
    let mut code = scan_code(&tree, cfg, &candidates, &ids);
    // With known violations every one is kept until it is compared with its file's count.
    let mut recorded: Vec<_> = cfg
        .checks
        .iter()
        .map(|c| if c.enabled && c.counts_per_file() { known::load(root, &c.id) } else { None })
        .collect();
    let keep: Vec<usize> = recorded.iter().map(|r| if r.is_some() { usize::MAX } else { MAX_VIOLATIONS }).collect();
    let mut lines = scan_lines(&tree, cfg, &candidates, &ids, &keep);
    let mut results = Vec::new();
    for (at, check) in cfg.checks.iter().enumerate() {
        let t0 = Instant::now();
        let mut res = CheckResult {
            def: check.def(),
            status: "pass".into(),
            note: None,
            files_checked: 0,
            violation_count: 0,
            violations: vec![],
            known: None,
            idle: vec![],
            duration_us: 0,
        };
        let mut scanning = Duration::ZERO;
        let add = |res: &mut CheckResult, v: Violation| {
            res.violation_count += 1;
            if res.violations.len() < keep[at] {
                res.violations.push(v);
            }
        };
        let in_scope = |f: &str| check.include.is_match(f) && !check.exclude.is_match(f);
        let msg = |default: String| check.message.clone().unwrap_or(default);
        if !check.enabled {
            res.status = "disabled".into();
        } else {
            match &check.spec {
                Spec::ForbidPattern { .. }
                | Spec::RequirePattern { .. }
                | Spec::ForbidImport { .. }
                | Spec::MaxLines { .. } => {
                    let found = lines.remove(&at).unwrap_or_default();
                    res.files_checked = found.files;
                    res.violation_count = found.count;
                    res.violations = found.violations;
                    res.idle = found.idle;
                    scanning = found.took;
                }
                Spec::Code(_) => {
                    for (f, found) in code.remove(&at).unwrap_or_default() {
                        res.files_checked += 1;
                        found.violations.into_iter().for_each(|v| add(&mut res, v));
                        res.idle.extend(found.idle.into_iter().map(|l| {
                            format!("{f}:{l}: `gittem-allow: {}` isn't needed, nothing here breaks the rule", check.id)
                        }));
                    }
                }
                Spec::RequireFile { dirs, root: at_root, files } => {
                    let touched = |d: &str| match &changed {
                        None => true,
                        Some(ch) => d.is_empty() || ch.iter().any(|f| f.starts_with(&format!("{d}/"))),
                    };
                    let mut targets: Vec<&str> = if *at_root { vec![""] } else { vec![] };
                    targets.extend(
                        tree.dirs.iter().map(String::as_str).filter(|d| dirs.is_match(d) && !check.exclude.is_match(d)),
                    );
                    for d in targets.into_iter().filter(|d| touched(d)) {
                        res.files_checked += 1;
                        let join = |name: &str| if d.is_empty() { name.to_string() } else { format!("{d}/{name}") };
                        let ok = files.iter().any(|name| {
                            if name.contains(['*', '?', '[', '{']) {
                                let g = GlobBuilder::new(&join(name))
                                    .literal_separator(true)
                                    .build()
                                    .map(|g| g.compile_matcher());
                                g.map(|g| tree.files.iter().any(|f| g.is_match(f))).unwrap_or(false)
                            } else {
                                file_set.contains(join(name).as_str()) || root.join(join(name)).exists()
                            }
                        });
                        if !ok {
                            let shown = if d.is_empty() { "./".to_string() } else { format!("{d}/") };
                            add(
                                &mut res,
                                Violation {
                                    path: shown,
                                    line: None,
                                    excerpt: None,
                                    message: msg(format!("missing {}", files.join(" or "))),
                                },
                            );
                        }
                    }
                }
                Spec::ForbidFile => {
                    for f in candidates.iter().filter(|f| in_scope(f)) {
                        res.files_checked += 1;
                        add(
                            &mut res,
                            Violation {
                                path: f.clone(),
                                line: None,
                                excerpt: None,
                                message: msg("this file must not be in the repository".into()),
                            },
                        );
                    }
                }
                Spec::Immutable => match &base_info.base_sha {
                    None => {
                        let why = base_info.note.clone().unwrap_or_else(|| "needs a git base revision".into());
                        // Nothing to compare with yet is no fault; a base that can't be found is.
                        let expected = !base_info.git || why.starts_with("no commits");
                        res.status = if expected { "skipped" } else { "fail" }.into();
                        res.note = Some(if expected { why } else { format!("couldn't run: {why}") });
                    }
                    Some(sha) => {
                        for (f, st) in modified.iter().filter(|(f, _)| in_scope(f)) {
                            res.files_checked += 1;
                            let line = if *st == 'M' { first_changed_line(root, sha, f) } else { None };
                            let what = if *st == 'D' { "deleted" } else { "modified" };
                            add(
                                &mut res,
                                Violation {
                                    path: f.clone(),
                                    line,
                                    excerpt: None,
                                    message: msg(format!(
                                        "{what} since {}; files matching this rule are immutable once they exist",
                                        &sha[..sha.len().min(10)]
                                    )),
                                },
                            );
                        }
                    }
                },
                Spec::Command => {
                    res.status = "planned".into();
                    res.note = Some(
                        "`gm verify` runs command checks, with CI's steps; `gm check` doesn't run commands".into(),
                    );
                }
                // `breaking::check` and `credentials::check` fill them in for a change.
                Spec::ContractBreaks | Spec::Credentials => {
                    if mode == Mode::Tree {
                        res.status = "skipped".into();
                        res.note = Some("looks at a change, against a base".into());
                    }
                }
                Spec::ChangeTogether(_) => match &touched {
                    Some(t) => {
                        let read = |p: &str| std::fs::read_to_string(root.join(p)).ok();
                        let j = together::judge(check, t, read, body);
                        res.files_checked = j.triggered;
                        j.missing.into_iter().for_each(|v| add(&mut res, v));
                        if let Some(o) = j.open {
                            res.status = "open".into();
                            res.note = Some(o);
                        }
                    }
                    None => {
                        res.status = "skipped".into();
                        let why = base_info.note.clone().filter(|_| mode == Mode::Change);
                        res.note = Some(why.unwrap_or_else(|| "looks at a change, against a base".into()));
                    }
                },
                Spec::CommitMessage(rules) => match (&base_info.base_sha, mode) {
                    (Some(sha), Mode::Change) => match crate::commits::log(root, &format!("{sha}..HEAD"), rules) {
                        Ok(commits) => {
                            res.note = Some(format!(
                                "{} commit{} since {}",
                                commits.len(),
                                if commits.len() == 1 { "" } else { "s" },
                                &sha[..sha.len().min(10)]
                            ));
                            for c in commits {
                                res.files_checked += 1;
                                if let Some(p) = c.problem {
                                    add(
                                        &mut res,
                                        Violation {
                                            path: format!("commit {}", &c.sha[..c.sha.len().min(10)]),
                                            line: None,
                                            excerpt: Some(truncate(&c.header, 200)),
                                            message: msg(p),
                                        },
                                    );
                                }
                            }
                        }
                        Err(e) => {
                            res.status = "skipped".into();
                            res.note = Some(e.to_string());
                        }
                    },
                    _ => {
                        res.status = "skipped".into();
                        res.note = Some(
                            base_info
                                .note
                                .clone()
                                .filter(|_| mode == Mode::Change)
                                .unwrap_or_else(|| "checks the commits of a change, against a base".into()),
                        );
                    }
                },
            }
            match recorded[at].take() {
                None => {}
                Some(Ok(k)) => {
                    let looked_at = |p: &str| changed.as_ref().is_none_or(|ch| ch.iter().any(|f| f == p));
                    let (found, left) =
                        known::compare(root, &check.id, std::mem::take(&mut res.violations), &k, looked_at);
                    res.violation_count = found.len();
                    res.violations = found;
                    res.violations.truncate(MAX_VIOLATIONS);
                    // A change sees only its own files, so what is left everywhere is the record.
                    res.known = Some(if changed.is_some() { k.values().sum() } else { left });
                }
                Some(Err(line)) => add(
                    &mut res,
                    Violation {
                        path: known::path(&check.id),
                        line: Some(line),
                        excerpt: None,
                        message: "can't be read: each line is `count path`".into(),
                    },
                ),
            }
            for v in files::wrong_examples(check, &ids, cfg.path) {
                add(&mut res, v);
            }
            // About the rule, not the change: said where the rules are looked at.
            if changed.as_ref().is_none_or(|ch| ch.iter().any(|f| crate::config::is_file(f))) {
                res.idle.extend(idle_paths(check, &tree));
            }
            if matches!(res.status.as_str(), "pass" | "open") && res.violation_count > 0 {
                res.status = "fail".into();
            }
        }
        res.duration_us = (scanning + t0.elapsed()).as_micros() as u64;
        results.push(res);
    }

    let mut s = Summary { checks: results.len(), ..Default::default() };
    for r in &results {
        match r.status.as_str() {
            "pass" => s.passed += 1,
            "fail" => {
                s.failed += 1;
                s.violations += r.violation_count;
                if r.def.severity == "error" { s.errors += 1 } else { s.warnings += 1 }
            }
            _ => s.skipped += 1,
        }
    }
    let mut report = CheckReport {
        root: root.display().to_string(),
        config_path: cfg.path.into(),
        config_found: cfg.found,
        mode,
        base: base_info,
        changed_files: changed,
        files_scanned: tree.files.len(),
        checked_at: crate::sysdetect::now_ms(),
        duration_ms: (start.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0,
        ok: cfg.found.then_some(cfg.errors.is_empty() && s.errors == 0),
        parse_errors: cfg.errors.clone(),
        checks: results,
        summary: s,
        existing: if cfg.found { vec![] } else { super::existing(root) },
        notes: vec![],
        contracts: vec![],
    };
    report.notes = known::orphans(root, &report);
    report.notes.extend(cfg.notes.iter().cloned());
    report
}

/// What the rules about the shape of code find in these files.
fn scan_code(
    tree: &Tree,
    cfg: &Config,
    files: &[String],
    ids: &HashSet<&str>,
) -> BTreeMap<usize, Vec<(String, files::Found)>> {
    let rules: Vec<&Check> = cfg.checks.iter().filter(|c| matches!(c.spec, Spec::Code(_))).collect();
    let covered: Vec<&str> =
        files.iter().map(String::as_str).filter(|f| rules.iter().any(|c| c.applies_to(f))).collect();
    code::scan_all(&cfg.checks, &covered, |f| tree.text(f), ids)
}

/// What one check of the lines of files found.
#[derive(Default)]
struct Scan {
    files: usize,
    count: usize,
    violations: Vec<Violation>,
    idle: Vec<String>,
    took: Duration,
}

/// What the checks that read lines find in these files, by the check's position: up to its `keep`
/// violations. One file at a time, through every check, so only one is in memory.
fn scan_lines(
    tree: &Tree,
    cfg: &Config,
    files: &[String],
    ids: &HashSet<&str>,
    keep: &[usize],
) -> BTreeMap<usize, Scan> {
    let checks: Vec<(usize, &Check)> = cfg.checks.iter().enumerate().filter(|(_, c)| reads_lines(c)).collect();
    let mut out: BTreeMap<usize, Scan> = BTreeMap::new();
    for f in files {
        let mut text = None;
        for &(at, check) in checks.iter().filter(|(_, c)| c.applies_to(f)) {
            let Some(text) = text.get_or_insert_with(|| tree.text(f)) else { break };
            let t0 = Instant::now();
            let Some(found) = files::check(check, f, text, ids) else { continue };
            let scan = out.entry(at).or_default();
            scan.files += 1;
            scan.count += found.violations.len();
            let room = keep[at] - scan.violations.len();
            scan.violations.extend(found.violations.into_iter().take(room));
            scan.idle.extend(
                found.idle.into_iter().map(|l| {
                    format!("{f}:{l}: `gittem-allow: {}` isn't needed, nothing here breaks the rule", check.id)
                }),
            );
            scan.took += t0.elapsed();
        }
    }
    out
}

fn reads_lines(c: &Check) -> bool {
    matches!(
        c.spec,
        Spec::ForbidPattern { .. } | Spec::RequirePattern { .. } | Spec::ForbidImport { .. } | Spec::MaxLines { .. }
    )
}

/// How often each file breaks the checks of `cfg`, what is already known included.
pub(super) fn counts(root: &Path, cfg: &Config) -> known::Counts {
    let tree = Tree::walk(root);
    let ids: HashSet<&str> = cfg.checks.iter().map(|c| c.id.as_str()).collect();
    let mut out = known::Counts::new();
    for f in tree.files.iter().filter(|f| !crate::config::is_file(f) && !f.starts_with(known::DIR)) {
        let mut text = None;
        for c in cfg.checks.iter().filter(|c| c.applies_to(f)) {
            let n = match &c.spec {
                Spec::ForbidFile => 1,
                _ => match text.get_or_insert_with(|| tree.text(f)) {
                    Some(t) => files::check(c, f, t, &ids).map_or(0, |x| x.violations.len()),
                    None => 0,
                },
            };
            if n > 0 {
                *out.entry(f.clone()).or_default() += n;
            }
        }
    }
    out
}

/// Paths of a check that cover nothing: with a typo in one (`srcs/**`), a rule passes for ever.
fn idle_paths(c: &Check, tree: &Tree) -> Vec<String> {
    let one = |p: &String| super::parse::glob_set(std::slice::from_ref(p)).ok();
    match &c.spec {
        // Matching no file is what a forbidden file does, and a message has no paths.
        Spec::ForbidFile | Spec::CommitMessage(_) => return vec![],
        // Written for ast-grep, whose globs differ.
        Spec::Code(c) if c.sg => return vec![],
        // A rule about new files can come before the first one.
        Spec::ChangeTogether(t) if t.when.iter().all(|(w, _)| *w == together::When::Added) => return vec![],
        Spec::RequireFile { dirs, root, .. } => {
            let none = !root && !tree.dirs.iter().any(|d| dirs.is_match(d));
            return if none { vec!["no folder matches its `dirs`: it checks nothing".into()] } else { vec![] };
        }
        _ => {}
    }
    let dead: Vec<&String> =
        c.paths.iter().filter(|p| one(p).is_some_and(|g| !tree.files.iter().any(|f| g.is_match(f)))).collect();
    if dead.len() == c.paths.len() {
        return vec!["no file matches its `paths`: it checks nothing".into()];
    }
    let unused = c
        .except
        .iter()
        .filter(|p| one(p).is_some_and(|g| !tree.files.iter().any(|f| g.is_match(f) && c.include.is_match(f))));
    let dead = dead.into_iter().map(|p| format!("no file matches `{p}` in its `paths`"));
    dead.chain(unused.map(|p| format!("`{p}` in its `except` isn't needed: it covers no such file"))).collect()
}

/// The problems of one commit message (for the `commit-msg` hook): (check id, severity, problem)
/// for each `commit_message` check it fails. Messages git writes itself pass.
pub fn check_message(cfg: &Config, text: &str) -> Vec<(String, String, String)> {
    let text = crate::commits::clean(text);
    if crate::commits::generated(&text) {
        return vec![];
    }
    cfg.checks
        .iter()
        .filter(|c| c.enabled)
        .filter_map(|c| match &c.spec {
            Spec::CommitMessage(rules) => crate::commits::parse(&text, rules)
                .err()
                .map(|e| (c.id.clone(), c.severity.clone(), c.message.clone().unwrap_or(e))),
            _ => None,
        })
        .collect()
}
