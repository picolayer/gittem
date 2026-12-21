//! Running checks: the tree's files, each read once, and every check over the whole tree or only
//! the files a change touched.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::Instant;

use globset::GlobBuilder;

use super::change::{first_changed_line, modified_since};
use super::comments::strip_comments;
use super::{
    ALLOW_MARKER, BaseInfo, CONFIG_PATH, CheckReport, CheckResult, Config, Kind, MAX_FILE_BYTES, MAX_VIOLATIONS, Mode,
    Spec, Summary, Violation, changed_files, imports, join_norm, resolve_base,
};
use crate::index::skip_dir;

// ---------------------------------------------------------------------------------------------
// Tree

struct Tree {
    root: PathBuf,
    files: Vec<String>,
    dirs: Vec<String>,
    content: HashMap<String, Option<String>>,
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
        Tree { root: root.to_path_buf(), files, dirs, content: HashMap::new() }
    }

    /// Text content, or None for missing, binary and very large files.
    fn text(&mut self, rel: &str) -> Option<&str> {
        if !self.content.contains_key(rel) {
            let p = self.root.join(rel);
            let t = std::fs::metadata(&p)
                .ok()
                .filter(|m| m.is_file() && m.len() <= MAX_FILE_BYTES)
                .and_then(|_| std::fs::read(&p).ok())
                .filter(|b| !b[..b.len().min(8192)].contains(&0))
                .map(|b| String::from_utf8_lossy(&b).into_owned());
            self.content.insert(rel.to_string(), t);
        }
        self.content.get(rel).and_then(|o| o.as_deref())
    }
}

// ---------------------------------------------------------------------------------------------
// Running

fn truncate(s: &str, n: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= n { t.to_string() } else { format!("{}…", t.chars().take(n).collect::<String>()) }
}

fn allowed(lines: &[&str], i: usize, id: &str) -> bool {
    let has = |l: &str| {
        l.split(ALLOW_MARKER).skip(1).any(|r| {
            r.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()).any(|s| s == id || s == "all")
        })
    };
    has(lines[i]) || (i > 0 && has(lines[i - 1]))
}

pub fn run_config(root: &Path, cfg: &Config, mode: Mode, base: Option<&str>) -> CheckReport {
    let start = Instant::now();
    // No checks, nothing to read: a repository without `.gittem/checks.yaml` costs no walk.
    let mut tree = if cfg.checks.is_empty() {
        Tree { root: root.to_path_buf(), files: vec![], dirs: vec![], content: HashMap::new() }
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
    .filter(|f| f != CONFIG_PATH)
    .collect();
    let modified = match (&base_info.base_sha, cfg.checks.iter().any(|c| c.kind == Kind::Immutable)) {
        (Some(sha), true) => modified_since(root, sha),
        _ => vec![],
    };

    let mut results = Vec::new();
    for check in &cfg.checks {
        let t0 = Instant::now();
        let mut res = CheckResult {
            def: check.def(),
            status: "pass".into(),
            note: None,
            files_checked: 0,
            violation_count: 0,
            violations: vec![],
            duration_us: 0,
        };
        let add = |res: &mut CheckResult, v: Violation| {
            res.violation_count += 1;
            if res.violations.len() < MAX_VIOLATIONS {
                res.violations.push(v);
            }
        };
        let in_scope = |f: &str| check.include.is_match(f) && !check.exclude.is_match(f);
        let msg = |default: String| check.message.clone().unwrap_or(default);
        if !check.enabled {
            res.status = "disabled".into();
        } else {
            match &check.spec {
                Spec::ForbidPattern { re, code_only } => {
                    for f in candidates.iter().filter(|f| in_scope(f)) {
                        let Some(text) = tree.text(f) else { continue };
                        res.files_checked += 1;
                        if !re.is_match(text) {
                            continue;
                        }
                        let lines: Vec<&str> = text.lines().collect();
                        let code: Option<Vec<String>> = code_only.then(|| strip_comments(&lines, f));
                        let mut hits = Vec::new();
                        for (i, l) in lines.iter().enumerate() {
                            let hay: &str = code.as_ref().map(|c| c[i].as_str()).unwrap_or(l);
                            if let Some(m) = re.find(hay)
                                && !allowed(&lines, i, &check.id)
                            {
                                hits.push(Violation {
                                    path: f.clone(),
                                    line: Some(i + 1),
                                    excerpt: Some(truncate(l, 200)),
                                    message: msg(format!("`{}` is not allowed here", truncate(m.as_str(), 60))),
                                });
                            }
                        }
                        for h in hits {
                            add(&mut res, h);
                        }
                    }
                }
                Spec::RequirePattern { re, within } => {
                    for f in candidates.iter().filter(|f| in_scope(f)) {
                        let Some(text) = tree.text(f) else { continue };
                        res.files_checked += 1;
                        let hay: String = match within {
                            Some(n) => text.lines().take(*n).collect::<Vec<_>>().join("\n"),
                            None => text.to_string(),
                        };
                        if !re.is_match(&hay) {
                            let where_ = within.map(|n| format!(" in the first {n} lines")).unwrap_or_default();
                            add(
                                &mut res,
                                Violation {
                                    path: f.clone(),
                                    line: Some(1),
                                    excerpt: text.lines().next().map(|l| truncate(l, 200)),
                                    message: msg(format!("missing `{}`{where_}", re.as_str())),
                                },
                            );
                        }
                    }
                }
                Spec::ForbidImport { modules, aliases } => {
                    for f in candidates.iter().filter(|f| in_scope(f)) {
                        let Some(text) = tree.text(f) else { continue };
                        res.files_checked += 1;
                        let imps = imports(f, text);
                        if imps.is_empty() {
                            continue;
                        }
                        let lines: Vec<&str> = text.lines().collect();
                        let places = |imp: &super::imports::Import| {
                            let mut cands = vec![imp.spec.clone()];
                            cands.extend(imp.resolved.clone());
                            for (from, to) in aliases {
                                if let Some(rest) = imp.spec.strip_prefix(from.as_str()) {
                                    cands.push(join_norm("", &format!("{}/{rest}", to.trim_end_matches('/'))));
                                }
                            }
                            cands
                        };
                        for whole in imps {
                            // A statement is one violation, at the first name of it that is one.
                            let found = std::iter::once(&whole)
                                .chain(&whole.names)
                                .map(|imp| (imp, places(imp)))
                                .find(|(_, cands)| modules.iter().any(|m| cands.iter().any(|c| m.matches(c))));
                            if let Some((imp, cands)) = found {
                                let i = imp.line - 1;
                                let ok = |i: usize| lines.get(i).is_some() && allowed(&lines, i, &check.id);
                                if ok(i) || ok(whole.line - 1) {
                                    continue;
                                }
                                let target = cands.last().cloned().unwrap_or_default();
                                add(
                                    &mut res,
                                    Violation {
                                        path: f.clone(),
                                        line: Some(imp.line),
                                        excerpt: lines.get(i).map(|l| truncate(l, 200)),
                                        message: msg(if target != imp.spec {
                                            format!("imports `{}` ({target})", imp.spec)
                                        } else {
                                            format!("imports `{}`", imp.spec)
                                        }),
                                    },
                                );
                            }
                        }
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
                Spec::MaxLines { max } => {
                    for f in candidates.iter().filter(|f| in_scope(f)) {
                        let Some(text) = tree.text(f) else { continue };
                        res.files_checked += 1;
                        let n = text.lines().count();
                        if n > *max {
                            add(
                                &mut res,
                                Violation {
                                    path: f.clone(),
                                    line: Some(max + 1),
                                    excerpt: None,
                                    message: msg(format!("{n} lines (max {max})")),
                                },
                            );
                        }
                    }
                }
                Spec::Immutable => match &base_info.base_sha {
                    None => {
                        res.status = "skipped".into();
                        res.note = Some(base_info.note.clone().unwrap_or_else(|| "needs a git base revision".into()));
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
            if res.status == "pass" && res.violation_count > 0 {
                res.status = "fail".into();
            }
        }
        res.duration_us = t0.elapsed().as_micros() as u64;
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
    CheckReport {
        root: root.display().to_string(),
        config_path: CONFIG_PATH.into(),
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
    }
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
