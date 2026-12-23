//! Which generators have to run, running them in order, and the check that puts everything back.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::files::{inputs_hash, outputs_hash};
use super::{Edge, Files, Ready, Record, State, order, save, state};
use crate::git;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Say what each one's state is; run nothing.
    List,
    /// Run what is needed and keep what it writes.
    Write,
    /// Run what is needed, compare, and put the files back.
    Check,
}

pub struct Ask<'a> {
    pub mode: Mode,
    /// Run these whatever their state; with none, those that need it.
    pub names: &'a [String],
    pub all: bool,
    pub base: Option<&'a str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub name: String,
    pub run: String,
    pub dir: String,
    pub from: String,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    /// Generators that write what it reads.
    pub after: Vec<String>,
    /// current | needed | generated | stale | failed | skipped | cannot
    pub status: &'static str,
    /// Why it ran or has to, or why it couldn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Outputs that are now different (or, for a check, that aren't what it writes).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<String>,
    /// Files it wrote that aren't among its outputs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub undeclared: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// Nothing is stale and nothing failed.
    pub ok: bool,
    /// In the order they run.
    pub generators: Vec<Outcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A command on one line: a longer script by its first.
pub(super) fn brief(run: &str) -> String {
    let mut lines = run.trim().lines();
    let first = lines.next().unwrap_or_default().trim_end();
    if lines.next().is_some() { format!("{first} …") } else { first.to_string() }
}

/// Up to three files, then how many more.
pub(super) fn some_of(files: &[String]) -> String {
    let shown: Vec<String> = files.iter().take(3).map(|f| format!("`{f}`")).collect();
    match files.len() - shown.len() {
        0 => shown.join(", "),
        n => format!("{} and {n} more", shown.join(", ")),
    }
}

/// What the branch changed since it started, for a generator that has never run here.
struct Since {
    changed: Option<HashSet<String>>,
    /// The declared generators themselves.
    declared: bool,
}

impl Since {
    fn read(root: &Path, base: Option<&str>) -> Since {
        let b = crate::checks::resolve_base(root, base, None);
        let changed = b.base_sha.is_some().then(|| crate::checks::changed_files(root, &b)).flatten();
        let declared = changed.as_ref().is_some_and(|c| super::redeclared(root, c));
        Since { changed: changed.map(|c| c.into_iter().collect()), declared }
    }
}

/// Why a generator has to run; none when its outputs are as it would write them, as far as can
/// be told without running it.
fn needs(r: &Ready, files: &Files, done: Option<&Record>, since: &Since, merged: &BTreeSet<String>) -> Option<String> {
    if files.matching(&r.outputs).next().is_none() {
        return Some("its outputs aren't there".into());
    }
    if merged.iter().any(|p| r.outputs.is_match(p)) {
        return Some("a merge took one side of its output".into());
    }
    if let Some(d) = done {
        if d.inputs != inputs_hash(files, r) {
            return Some("its inputs changed since it ran here".into());
        }
        return (d.outputs != outputs_hash(files, r)).then(|| "its outputs changed since it ran here".into());
    }
    let Some(changed) = &since.changed else {
        return Some("it hasn't run here, and there is no base to compare with".into());
    };
    let mut read: Vec<String> = changed.iter().filter(|p| r.reads(p)).cloned().collect();
    read.sort();
    if !read.is_empty() {
        return Some(format!("the branch changes {}", some_of(&read)));
    }
    let mut wrote: Vec<String> = changed.iter().filter(|p| r.outputs.is_match(p)).cloned().collect();
    wrote.sort();
    if !wrote.is_empty() {
        return Some(format!("the branch changes its output {}", some_of(&wrote)));
    }
    (r.g.declared() && since.declared).then(|| format!("the branch changes {}", super::CONFIG))
}

/// The files a check puts back: what a generator may overwrite and git doesn't have.
struct Before {
    files: Files,
    /// Content of what differs from the index, and of the ignored outputs.
    kept: BTreeMap<String, Vec<u8>>,
}

impl Before {
    fn read(root: &Path, files: &Files) -> Before {
        let dirty = git::read(root, &["ls-files", "-m", "-o", "--exclude-standard", "-z"]).unwrap_or_default();
        let keep: BTreeSet<&str> =
            dirty.split('\0').filter(|p| !p.is_empty()).chain(files.ignored.iter().map(String::as_str)).collect();
        let kept = keep.into_iter().filter_map(|p| Some((p.to_string(), std::fs::read(root.join(p)).ok()?))).collect();
        Before { files: files.clone(), kept }
    }

    /// Put back every file that differs from how it was.
    fn restore(&self, root: &Path, all: &[Ready]) -> Result<(), String> {
        let now = Files::with_outputs(root, all);
        let mut from_index: Vec<String> = Vec::new();
        for p in self.files.differing(&now) {
            let at = root.join(&p);
            let put = match self.kept.get(&p) {
                Some(b) => at.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&at, b)),
                None if self.files.ids.contains_key(&p) => {
                    from_index.push(p.clone());
                    Ok(())
                }
                None => std::fs::remove_file(&at),
            };
            put.map_err(|e| format!("couldn't put `{p}` back: {e}"))?;
        }
        for some in from_index.chunks(500) {
            let mut args = vec!["checkout-index", "-f", "-q", "--"];
            args.extend(some.iter().map(String::as_str));
            git::run(root, &args).map_err(|e| format!("couldn't put files back: {e}"))?;
        }
        Ok(())
    }
}

fn step(r: &Ready) -> crate::worktree::steps::Step {
    crate::worktree::steps::Step {
        name: r.g.name.clone(),
        run: r.g.run.clone(),
        dir: r.g.dir.clone(),
        stage: r.g.stage.clone(),
        ..Default::default()
    }
}

/// PATH with the programs of the generator's own packages first, as its package manager has it.
fn env(root: &Path, r: &Ready) -> BTreeMap<String, String> {
    let mut at: Vec<PathBuf> = Vec::new();
    let mut dir = Some(root.join(&r.g.dir));
    while let Some(d) = dir.filter(|d| d.starts_with(root)) {
        at.extend([d.join("node_modules/.bin"), d.join(".venv/bin")].into_iter().filter(|p| p.is_dir()));
        dir = d.parent().map(Path::to_path_buf);
    }
    let rest = crate::toolchain::path_env();
    let path = std::env::join_paths(at.into_iter().chain(std::env::split_paths(&rest))).unwrap_or(rest);
    BTreeMap::from([("PATH".to_string(), path.to_string_lossy().into_owned())])
}

/// Run what `ask` says over the generators `all`, telling `log` before each one starts.
pub fn run(root: &Path, all: &[Ready], ask: &Ask, log: &dyn Fn(&str)) -> Result<Report, String> {
    if all.is_empty() && ask.names.is_empty() {
        return Ok(Report { ok: true, generators: vec![], note: None });
    }
    let mut files = Files::with_outputs(root, all);
    let (seq, edges) = order::order(&files, all)?;
    if let Some(n) = ask.names.iter().find(|n| !all.iter().any(|r| r.g.name == **n)) {
        let known: Vec<String> = all.iter().map(|r| r.g.name.clone()).collect();
        return Err(match known.len() {
            0 => format!("no generator `{n}`: there are none here"),
            _ => format!("no generator `{n}`; there are {}", some_of(&known)),
        });
    }
    let wanted = wanted(all, &edges, ask.names);
    let mut since = Since::read(root, ask.base);
    let merged = super::merges::pending(root);
    let before = (ask.mode == Mode::Check).then(|| Before::read(root, &files));
    let mut done: State = state(root);
    let mut fresh: Vec<(usize, Record)> = Vec::new();
    let mut out: Vec<Outcome> = Vec::new();
    let mut failed: HashSet<usize> = HashSet::new();
    let mut restarted: HashSet<usize> = HashSet::new();
    for &i in seq.iter().filter(|i| wanted.contains(i)) {
        let r = &all[i];
        let before_it: Vec<&Edge> = edges.iter().filter(|e| e.to == i).collect();
        let mut o = Outcome {
            name: r.g.name.clone(),
            run: r.g.run.clone(),
            dir: r.g.dir.clone(),
            from: r.g.from.clone(),
            inputs: r.g.inputs.clone(),
            outputs: r.g.outputs.clone(),
            after: before_it.iter().map(|e| all[e.from].g.name.clone()).collect(),
            status: "current",
            why: None,
            changed: vec![],
            undeclared: vec![],
            ms: None,
        };
        let named = ask.names.contains(&r.g.name);
        let why = match needs(r, &files, done.get(&r.g.name), &since, &merged) {
            None if named || ask.all => Some("asked for".into()),
            // Nothing has run yet when listing: what an earlier one will write isn't there.
            None if ask.mode == Mode::List => before_it
                .iter()
                .find(|e| restarted.contains(&e.from))
                .map(|e| format!("it reads what `{}` writes", all[e.from].g.name)),
            w => w,
        };
        if let Some(why) = why {
            restarted.insert(i);
            o.why = Some(why.clone());
            if let Some(c) = &r.g.cannot {
                (o.status, o.why) = ("cannot", Some(c.clone()));
            } else if ask.mode == Mode::List {
                o.status = "needed";
            } else if let Some(e) = before_it.iter().find(|e| failed.contains(&e.from)) {
                failed.insert(i);
                (o.status, o.why) = ("skipped", Some(format!("it reads what `{}` writes", all[e.from].g.name)));
            } else {
                log(&format!("{}: {} ({why})", r.g.name, brief(&r.g.run)));
                let ran = crate::worktree::steps::run(root, &step(r), &why, &env(root, r));
                let now = Files::with_outputs(root, all);
                let touched = files.differing(&now);
                // What it wrote is a change to the ones that read it.
                if let Some(c) = &mut since.changed {
                    c.extend(touched.iter().cloned());
                }
                let writes = |p: &String| all.iter().any(|x| x.outputs.is_match(p));
                o.ms = Some(ran.ms);
                o.undeclared = touched.iter().filter(|p| !writes(p)).cloned().collect();
                let missing = !ran.ok && (ran.tail.contains("command not found") || ran.tail.contains(": not found"));
                if missing && !r.g.declared() {
                    failed.insert(i);
                    (o.status, o.why) = ("skipped", Some(format!("couldn't run: {}", last_line(&ran.tail))));
                } else if !ran.ok {
                    failed.insert(i);
                    (o.status, o.why) = ("failed", Some(ran.tail));
                } else {
                    let was = before.as_ref().map_or(&files, |b| &b.files);
                    o.changed = was.differing(&now).into_iter().filter(|p| r.outputs.is_match(p)).collect();
                    if ask.mode == Mode::Check {
                        // Git doesn't have the ignored ones: they can't be out of date in it.
                        o.changed.retain(|p| !now.ignored.contains(p) && !files.ignored.contains(p));
                    }
                    o.status = match ask.mode {
                        Mode::Check if o.changed.is_empty() => "current",
                        Mode::Check => "stale",
                        _ => "generated",
                    };
                    let rec = Record { inputs: inputs_hash(&now, r), outputs: outputs_hash(&now, r) };
                    if ask.mode == Mode::Write {
                        // At once: a later one that fails doesn't make this one run again.
                        done.insert(r.g.name.clone(), rec);
                        save(root, &done);
                        super::merges::settled(root, r);
                    } else {
                        fresh.push((i, rec));
                    }
                }
                files = now;
            }
        }
        out.push(o);
    }
    if let Some(b) = before {
        b.restore(root, all)?;
        // What was right as it stood needn't be checked again.
        for (i, rec) in fresh {
            if outputs_hash(&b.files, &all[i]) == rec.outputs && inputs_hash(&b.files, &all[i]) == rec.inputs {
                done.insert(all[i].g.name.clone(), rec);
            }
        }
        save(root, &done);
    }
    let bad = |o: &Outcome| match o.status {
        "stale" | "failed" => true,
        "skipped" | "cannot" => ask.mode == Mode::Write && ask.names.contains(&o.name),
        _ => false,
    };
    Ok(Report { ok: !out.iter().any(bad), generators: out, note: None })
}

/// The named generators and those that write what they read; with no names, all of them.
fn wanted(all: &[Ready], edges: &[Edge], names: &[String]) -> HashSet<usize> {
    let mut want: HashSet<usize> =
        (0..all.len()).filter(|&i| names.is_empty() || names.contains(&all[i].g.name)).collect();
    loop {
        let more: Vec<usize> =
            edges.iter().filter(|e| want.contains(&e.to) && !want.contains(&e.from)).map(|e| e.from).collect();
        if more.is_empty() {
            return want;
        }
        want.extend(more);
    }
}

fn last_line(s: &str) -> &str {
    s.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(s).trim()
}
