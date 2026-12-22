//! `gm ci check`: gaps in CI, found before they let something through. Which files start no job,
//! which filters match nothing, and which workflow steps are unsafe, never run, or pass when they
//! shouldn't. Read from the workflow files and the repository's file list; nothing is run on CI.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value as Y;

use super::expr::{Ctx, scalar};
use super::jobs::{Reach, Workflow, mapping_vars, reach, run_defaults, uses_of};
use super::triggers::{started, strings};
use super::{Vars, filters};
use crate::git;

mod linters;
mod workflow;

/// Something to fix in CI.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Finding {
    pub rule: String,
    /// The workflow or action file, or the folder no job checks.
    pub file: String,
    /// 1-based; 0 when it isn't about one line.
    pub line: usize,
    /// The job, pattern or expression it's about: what an exception names.
    pub about: String,
    pub text: String,
}

/// A finding the project accepts, from `ci: allow:` in .gittem/project.yaml.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Allow {
    rule: String,
    /// A glob over the finding's file or folder.
    path: Option<String>,
    /// The job, pattern or expression, as the finding names it.
    about: Option<String>,
    #[serde(default)]
    reason: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Audit {
    pub workflows: usize,
    /// Source files looked at, and how many of them start a job that checks them.
    pub files: usize,
    pub checked: usize,
    /// Files that no filter leads to a job of their own: only the jobs that run for every change
    /// check them. Often right, and what a new folder looks like when nobody added a filter for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only_general: Option<General>,
    pub findings: Vec<Finding>,
    /// Findings an exception covers, with its reason.
    pub allowed: Vec<(Finding, String)>,
    /// What couldn't be worked out here: not a finding, and not a pass.
    pub not_checked: Vec<String>,
    /// Exceptions that no longer do anything or give no reason, and the linters used.
    pub notes: Vec<String>,
    /// Why there was nothing to check at all.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct General {
    pub files: usize,
    /// The jobs that run for every change: `ci.yml: lint`.
    pub jobs: Vec<String>,
    /// Where those files are, the most files first.
    pub folders: Vec<(String, usize)>,
}

/// A workflow file, read once.
struct File {
    /// `.github/workflows/ci.yml`
    path: String,
    text: String,
    doc: Y,
}

impl File {
    fn on(&self) -> Option<&Y> {
        // YAML 1.1 reads a bare `on` as true.
        self.doc.get("on").or_else(|| self.doc.as_mapping().and_then(|m| m.get(Y::Bool(true))))
    }

    /// The events that start it, by name.
    fn events(&self) -> Vec<String> {
        match self.on() {
            Some(Y::Mapping(m)) => m.keys().filter_map(scalar).collect(),
            x => strings(x).unwrap_or_default(),
        }
    }

    fn jobs(&self) -> Vec<(String, &Y)> {
        let jobs = self.doc.get("jobs").and_then(Y::as_mapping);
        jobs.into_iter().flatten().filter_map(|(k, v)| Some((scalar(k)?, v))).collect()
    }

    /// The first line that holds `what`, comments aside.
    fn line(&self, what: &str) -> usize {
        let first = what.lines().next().unwrap_or("").trim();
        self.text.lines().position(|l| !l.trim_start().starts_with('#') && l.contains(first)).map_or(0, |i| i + 1)
    }

    fn job_line(&self, id: &str) -> usize {
        let is = |l: &str| l.starts_with(' ') && l.trim_start().strip_prefix(id).is_some_and(|r| r.starts_with(':'));
        self.text.lines().position(is).map_or(0, |i| i + 1)
    }

    fn finding(&self, rule: &str, line: usize, about: &str, text: String) -> Finding {
        Finding { rule: rule.into(), file: self.path.clone(), line, about: about.into(), text }
    }
}

fn steps(job: &Y) -> &[Y] {
    job.get("steps").and_then(Y::as_sequence).map(Vec::as_slice).unwrap_or_default()
}

/// Look at the CI of the repository at `root`.
pub fn audit(root: &Path) -> Audit {
    let mut a = Audit::default();
    let tracked: Vec<String> = git::read(root, &["ls-files", "-z"])
        .unwrap_or_default()
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    let yaml = |p: &str| p.ends_with(".yml") || p.ends_with(".yaml");
    let mut files = Vec::new();
    let mut actions = Vec::new();
    for p in tracked.iter().filter(|p| yaml(p)) {
        let is_workflow = p.strip_prefix(".github/workflows/").is_some_and(|r| !r.contains('/'));
        let is_action = p.starts_with(".github/") && (p.ends_with("/action.yml") || p.ends_with("/action.yaml"));
        if !is_workflow && !is_action {
            continue;
        }
        let read = std::fs::read_to_string(root.join(p)).map_err(|e| e.to_string());
        match read.and_then(|t| Ok((serde_yaml_ng::from_str(&t).map_err(|e| e.to_string())?, t))) {
            Ok((doc, text)) => {
                let f = File { path: p.clone(), text, doc };
                if is_workflow { files.push(f) } else { actions.push(f) }
            }
            Err(e) => a.not_checked.push(format!("{p}: it can't be read: {e}")),
        }
    }
    if files.is_empty() {
        a.error = Some(match a.not_checked.first() {
            Some(e) => e.clone(),
            None => "there are no GitHub Actions workflows in .github/workflows".into(),
        });
        return a;
    }
    a.workflows = files.len();
    let base = crate::branches::base(root).map_or_else(|| "main".into(), |b| b.name);
    let base = base.rsplit('/').next().unwrap_or("main").to_string();
    let mut found = Vec::new();
    let patterns = check_filters(root, &files, &tracked, &mut a, &mut found);
    unchecked_files(root, &files, &tracked, &patterns, &base, &mut a, &mut found);
    let mut own = Vec::new();
    for f in &files {
        workflow::injection(f, &mut own);
        workflow::never_runs(f, root, &mut found);
        workflow::weak_gates(f, &mut found);
        workflow::missing_tools(f, &mut found);
    }
    actions.iter().for_each(|f| workflow::injection(f, &mut own));
    linters::add(root, &files, own, &mut a.notes, &mut found);
    found.sort_by(|x, y| (&x.rule, &x.file, x.line).cmp(&(&y.rule, &y.file, y.line)));
    found.dedup();
    allow(root, found, &mut a);
    a
}

fn glob(p: &str) -> Option<globset::GlobMatcher> {
    globset::GlobBuilder::new(p).literal_separator(true).build().ok().map(|g| g.compile_matcher())
}

/// What one filter pattern matches, its `!` aside: GitHub's own syntax in `paths:`, a shell-like
/// glob in the filter actions.
enum Pattern {
    GitHub(regex::Regex),
    Action(globset::GlobMatcher),
}

impl Pattern {
    fn new(p: &str, github: bool) -> Option<Pattern> {
        let p = p.strip_prefix('!').unwrap_or(p);
        if github { super::triggers::glob(p).map(Pattern::GitHub) } else { glob(p).map(Pattern::Action) }
    }

    fn is_match(&self, path: &str) -> bool {
        match self {
            Pattern::GitHub(r) => r.is_match(path),
            Pattern::Action(g) => g.is_match(path),
        }
    }
}

/// Every filter pattern of the workflows, and what's wrong with some: those that match no tracked
/// file, and `!` patterns that add files.
fn check_filters(
    root: &Path,
    files: &[File],
    tracked: &[String],
    a: &mut Audit,
    found: &mut Vec<Finding>,
) -> Vec<Pattern> {
    let submodules: Vec<String> = git::read(root, &["ls-files", "-s", "-z"])
        .unwrap_or_default()
        .split('\0')
        .filter(|l| l.starts_with("160000 "))
        .filter_map(|l| l.split('\t').nth(1).map(|p| format!("{p}/")))
        .collect();
    let mut all: BTreeMap<(String, bool), Pattern> = BTreeMap::new();
    let mut dead_in: BTreeMap<(String, String), usize> = BTreeMap::new();
    for f in files {
        // The pattern, whether its `!` adds files, and whether it is in GitHub's own syntax.
        let mut here: Vec<(String, bool, bool)> = Vec::new();
        for ev in ["pull_request", "pull_request_target", "push"] {
            let cfg = f.on().and_then(|o| o.get(ev));
            for key in ["paths", "paths-ignore"] {
                let ps = strings(cfg.and_then(|c| c.get(key))).unwrap_or_default();
                if key == "paths" && !ps.is_empty() && ps.iter().all(|p| p.starts_with('!')) {
                    found.push(f.finding(
                        "negated-filter",
                        f.line(&ps[0]),
                        &ps[0],
                        format!("`{ev}: paths:` has only `!` patterns, so nothing matches it and the workflow never starts. Put a pattern that includes files first (`**`), or use `paths-ignore`."),
                    ));
                }
                here.extend(ps.into_iter().map(|p| (p, false, true)));
            }
        }
        for (id, job) in f.jobs() {
            for st in steps(job) {
                let uses = uses_of(st);
                if !filters::known_action(&uses) {
                    continue;
                }
                match filters::patterns(&uses, st.get("with").and_then(Y::as_mapping), root) {
                    Ok(ps) => here.extend(ps.into_iter().map(|(p, adds)| (p, adds, false))),
                    Err(why) => a.not_checked.push(format!("{}: the filter in job `{id}`: {why}", f.path)),
                }
            }
        }
        for (p, adds, github) in here {
            if adds {
                let of = &p[1..];
                found.push(f.finding(
                    "negated-filter",
                    f.line(&p),
                    &p,
                    format!("`{p}` adds files instead of leaving them out: a file counts when any pattern matches it, and this one matches everything outside `{of}`. Set `predicate-quantifier: every`, or list what to include."),
                ));
            }
            let Some(g) = Pattern::new(&p, github) else {
                a.not_checked.push(format!("{}: the pattern `{p}` isn't one gittem can read", f.path));
                continue;
            };
            let plain = p.trim_start_matches('!');
            let in_submodule = submodules.iter().any(|s| plain.starts_with(s.as_str()));
            if !in_submodule && !tracked.iter().any(|t| g.is_match(t)) {
                dead_in.entry((f.path.clone(), p.clone())).or_insert_with(|| f.line(&p));
            }
            all.insert((p, github), g);
        }
    }
    for ((file, p), line) in dead_in {
        found.push(Finding {
            rule: "dead-filter".into(),
            file,
            line,
            text: format!("the filter `{p}` matches no tracked file: a folder that was renamed or removed, or a typo."),
            about: p,
        });
    }
    all.into_values().collect()
}

/// Source files whose change starts no job that checks them, by folder. Files that every filter
/// treats alike are looked at once.
fn unchecked_files(
    root: &Path,
    files: &[File],
    tracked: &[String],
    patterns: &[Pattern],
    base: &str,
    a: &mut Audit,
    found: &mut Vec<Finding>,
) {
    let mut alike: HashMap<Vec<bool>, Vec<&str>> = HashMap::new();
    for t in tracked.iter().filter(|t| crate::index::Lang::from_path(Path::new(t)).is_some()) {
        alike.entry(patterns.iter().map(|g| g.is_match(t)).collect()).or_default().push(t);
    }
    a.files = alike.values().map(Vec::len).sum();
    let mut unchecked: BTreeSet<&str> = BTreeSet::new();
    let mut unsure: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut by_jobs: Vec<(BTreeSet<String>, &Vec<&str>)> = Vec::new();
    for of in alike.values() {
        match reach_of(root, files, of[0], base) {
            Reach::Yes(jobs) => {
                a.checked += of.len();
                by_jobs.push((jobs.into_iter().collect(), of));
            }
            Reach::No => unchecked.extend(of),
            Reach::Unknown(what) => unsure.entry(what).or_default().extend(of),
        }
    }
    a.only_general = only_general(tracked, &by_jobs);
    // Generated and minified files aren't anybody's to check.
    let n = unchecked.len();
    let made = |f: &str| {
        f.contains(".min.") || crate::index::is_generated(f, &std::fs::read_to_string(root.join(f)).unwrap_or_default())
    };
    unchecked.retain(|f| !made(f));
    a.files -= n - unchecked.len();
    for (what, mut of) in unsure {
        of.sort_unstable();
        a.not_checked.push(format!(
            "whether a job checks {} ({}): CI decides, from {what}",
            count(of.len(), "source file"),
            examples(&of)
        ));
    }
    if unchecked.len() == a.files && a.files > 0 {
        found.push(Finding {
            rule: "unchecked-files".into(),
            file: ".github/workflows".into(),
            line: 0,
            about: "*".into(),
            text: format!("no job of a pull request checks the code out and runs anything on it: none of the {} is checked before it merges.", count(a.files, "source file")),
        });
        return;
    }
    for (dir, of) in by_folder(tracked, &unchecked) {
        let at = if dir.is_empty() { "the top folder".to_string() } else { format!("`{dir}/`") };
        found.push(Finding {
            rule: "unchecked-files".into(),
            file: if dir.is_empty() { ".".into() } else { dir.clone() },
            line: 0,
            about: if dir.is_empty() { of[0].to_string() } else { format!("{dir}/**") },
            text: format!(
                "a change to {} in {at} starts no job that checks it ({}).",
                count(of.len(), "source file"),
                examples(&of)
            ),
        });
    }
}

/// The files that only jobs which run for every file check, when others get jobs of their own.
fn only_general(tracked: &[String], by_jobs: &[(BTreeSet<String>, &Vec<&str>)]) -> Option<General> {
    let mut sets = by_jobs.iter().map(|(j, _)| j.clone());
    let every = sets.next().map(|first| sets.fold(first, |a, b| &a & &b))?;
    let of: BTreeSet<&str> = by_jobs.iter().filter(|(j, _)| *j == every).flat_map(|(_, f)| f.iter().copied()).collect();
    let all: usize = by_jobs.iter().map(|(_, f)| f.len()).sum();
    // When most files are like that, it's how the repository works, not a gap.
    if every.is_empty() || of.is_empty() || of.len() * 2 > all {
        return None;
    }
    let mut folders: Vec<(String, usize)> = by_folder(tracked, &of).into_iter().map(|(d, f)| (d, f.len())).collect();
    folders.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    folders.truncate(20);
    Some(General { files: of.len(), jobs: every.into_iter().collect(), folders })
}

fn reach_of(root: &Path, files: &[File], path: &str, base: &str) -> Reach {
    let known = Vars::from([
        ("github.head_ref".to_string(), "change".to_string()),
        ("github.base_ref".to_string(), base.to_string()),
    ]);
    let empty = Vars::new();
    let changes = [(path.to_string(), "modified".to_string())];
    let mut unknown = None;
    let mut yes = Vec::new();
    for f in files {
        if started(f.on(), &[path.to_string()], "change", base).is_err() {
            continue;
        }
        let ctx = Ctx { matrix: &empty, env: &empty, inputs: &empty, root, known: &known };
        let env = mapping_vars(f.doc.get("env"), &ctx).0;
        let wf = Workflow {
            doc: &f.doc,
            inputs: &empty,
            env: &env,
            defaults: run_defaults(None),
            prefix: "",
            depth: 0,
            known: &known,
        };
        match reach(root, &changes, &wf) {
            Reach::Yes(jobs) => {
                let file = f.path.rsplit('/').next().unwrap_or(&f.path);
                yes.extend(jobs.iter().map(|j| format!("{file}: {j}")));
            }
            Reach::No => {}
            Reach::Unknown(what) => unknown = Some(what),
        }
    }
    match unknown {
        _ if !yes.is_empty() => Reach::Yes(yes),
        Some(what) => Reach::Unknown(what),
        None => Reach::No,
    }
}

/// The files by the highest folder in which every source file is among them.
fn by_folder<'a>(tracked: &[String], of: &BTreeSet<&'a str>) -> BTreeMap<String, Vec<&'a str>> {
    let mut mixed: BTreeSet<&str> = BTreeSet::from([""]);
    for t in tracked.iter().filter(|t| !of.contains(t.as_str())) {
        if crate::index::Lang::from_path(Path::new(t)).is_some() {
            mixed.extend(t.match_indices('/').map(|(i, _)| &t[..i]));
        }
    }
    let mut out: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for f in of {
        let dirs: Vec<&str> = f.match_indices('/').map(|(i, _)| &f[..i]).collect();
        // Every folder is mixed: the file's own.
        let dir = dirs.iter().find(|d| !mixed.contains(**d)).or(dirs.last()).copied().unwrap_or("");
        out.entry(dir.to_string()).or_default().push(f);
    }
    out
}

fn examples(of: &[&str]) -> String {
    let named: Vec<String> = of.iter().take(3).map(|f| format!("`{f}`")).collect();
    format!("{}{}", named.join(", "), if of.len() > 3 { ", …" } else { "" })
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// Take out the findings the project accepts, and say which exceptions are of no use.
fn allow(root: &Path, found: Vec<Finding>, a: &mut Audit) {
    #[derive(Deserialize, Default)]
    struct Project {
        ci: Option<Ci>,
    }
    #[derive(Deserialize, Default)]
    struct Ci {
        #[serde(default)]
        allow: Vec<Allow>,
    }
    let text = std::fs::read_to_string(root.join(".gittem/project.yaml")).unwrap_or_default();
    let project =
        if text.trim().is_empty() { Ok(Project::default()) } else { serde_yaml_ng::from_str::<Project>(&text) };
    let rules = match project {
        Ok(p) => p.ci.unwrap_or_default().allow,
        Err(e) => {
            a.notes.push(format!("no exception applies: `ci:` in .gittem/project.yaml can't be read: {e}"));
            Vec::new()
        }
    };
    let mut used = vec![false; rules.len()];
    for f in found {
        let covers = |r: &Allow| {
            !r.reason.trim().is_empty()
                && r.rule == f.rule
                && r.about.as_ref().is_none_or(|x| *x == f.about)
                && r.path.as_ref().is_none_or(|p| glob(p).is_some_and(|g| g.is_match(&f.file)))
        };
        match rules.iter().position(covers) {
            Some(i) => {
                used[i] = true;
                a.allowed.push((f, rules[i].reason.trim().to_string()));
            }
            None => a.findings.push(f),
        }
    }
    for (r, used) in rules.iter().zip(used) {
        let what = r.about.as_ref().or(r.path.as_ref()).map(|w| format!(" (`{w}`)")).unwrap_or_default();
        if r.reason.trim().is_empty() {
            a.notes.push(format!("the exception for {}{what} doesn't apply: it gives no `reason:`", r.rule));
        } else if !used {
            a.notes.push(format!("the exception for {}{what} covers nothing now: remove it", r.rule));
        }
    }
}

impl Audit {
    /// 0: nothing found. 1: something to fix. 2: there was nothing it could check.
    pub fn exit(&self) -> i32 {
        match (self.findings.is_empty(), &self.error) {
            (false, _) => 1,
            (true, Some(_)) => 2,
            (true, None) => 0,
        }
    }

    pub fn render(&self) -> String {
        if let Some(e) = &self.error {
            return format!("Not checked: {e}.\n");
        }
        let mut out = format!(
            "{}, {} of {} start a job that checks them: {}.\n",
            count(self.workflows, "workflow"),
            self.checked,
            count(self.files, "source file"),
            if self.findings.is_empty() { "nothing to fix".into() } else { format!("{} to fix", self.findings.len()) },
        );
        if let Some(g) = &self.only_general {
            let folders: Vec<String> = g
                .folders
                .iter()
                .take(5)
                .map(|(d, n)| format!("{} ({n})", if d.is_empty() { "top folder" } else { d }))
                .collect();
            let jobs: Vec<&str> = g.jobs.iter().take(5).map(String::as_str).collect();
            out.push_str(&format!(
                "{} only by the jobs that run for every change ({}{}), since no filter names them: {}{}.\n",
                count(g.files, "file"),
                jobs.join(", "),
                if g.jobs.len() > 5 { ", …" } else { "" },
                folders.join(", "),
                if g.folders.len() > 5 { ", …" } else { "" },
            ));
        }
        let mut rule = "";
        for f in &self.findings {
            if f.rule != rule {
                rule = &f.rule;
                out.push_str(&format!("\n{rule}\n"));
            }
            let at = if f.line > 0 { format!("{}:{}", f.file, f.line) } else { f.file.clone() };
            out.push_str(&format!("  {at}: {}\n", f.text));
        }
        let mut list = |title: &str, of: Vec<String>| {
            if !of.is_empty() {
                out.push_str(&format!("\n{title}\n"));
                of.iter().for_each(|l| out.push_str(&format!("  {l}\n")));
            }
        };
        list("Not checked", self.not_checked.clone());
        let why = |(f, why): &(Finding, String)| format!("{} {} (`{}`): {why}", f.rule, f.file, f.about);
        list("Accepted in .gittem/project.yaml", self.allowed.iter().map(why).collect());
        list("Notes", self.notes.clone());
        out
    }
}

#[cfg(test)]
mod tests;
