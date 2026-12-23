//! Generated code: the generators a repository has (`.gittem/generate.yaml`, and the common ones
//! it can recognize), which of them a change needs, and running those in order.
//!
//! A generator is a command with inputs and outputs. One whose inputs changed runs, after the
//! generators that write them. What it read and wrote is recorded per worktree, so the next run
//! knows without a base to compare with. `docs/reference/config.md` has the file format.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};

pub mod cli;
mod detect;
pub mod edited;
mod files;
pub mod merges;
mod order;
mod run;
#[cfg(test)]
mod tests;

pub use files::Files;
pub use order::{Edge, order};
pub use run::{Ask, Mode, Outcome, Report, run};

pub const CONFIG_FILE: &str = ".gittem/generate.yaml";

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    #[serde(default)]
    generators: Vec<Entry>,
    /// Recognize common generators from their own configuration files (default true).
    #[serde(default)]
    detect: Option<bool>,
    /// Recognized generators to leave out, by name.
    #[serde(default)]
    skip: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    run: String,
    /// The folder it runs in; `inputs` and `outputs` are relative to it.
    #[serde(default)]
    dir: String,
    inputs: Vec<String>,
    outputs: Vec<String>,
    #[serde(default)]
    stage: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Generator {
    pub name: String,
    pub run: String,
    pub dir: String,
    /// Files, folders and globs from the repository's root; `!` leaves some out.
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// The file that says so: `.gittem/generate.yaml`, or the tool's own.
    pub from: String,
    /// Recognized, but gittem can't run it as it stands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cannot: Option<String>,
}

impl Generator {
    pub fn declared(&self) -> bool {
        self.from == CONFIG_FILE
    }
}

/// Which files a list of patterns names.
pub struct Matcher {
    yes: GlobSet,
    no: GlobSet,
}

impl Matcher {
    pub fn new(patterns: &[String]) -> Result<Matcher, String> {
        let (mut yes, mut no) = (GlobSetBuilder::new(), GlobSetBuilder::new());
        for p in patterns {
            let (set, p) = match p.strip_prefix('!') {
                Some(p) => (&mut no, p),
                None => (&mut yes, p.as_str()),
            };
            // A name can be a file or a folder: both.
            let below = if p.is_empty() { "**".to_string() } else { format!("{p}/**") };
            for g in [p, below.as_str()].into_iter().filter(|g| !g.is_empty()) {
                let g =
                    GlobBuilder::new(g).literal_separator(true).build().map_err(|e| format!("`{p}`: {}", e.kind()))?;
                set.add(g);
            }
        }
        let built = |b: GlobSetBuilder| b.build().map_err(|e| e.to_string());
        Ok(Matcher { yes: built(yes)?, no: built(no)? })
    }

    pub fn is_match(&self, path: &str) -> bool {
        self.yes.is_match(path) && !self.no.is_match(path)
    }
}

/// A generator with its patterns compiled.
pub struct Ready {
    pub g: Generator,
    pub outputs: Matcher,
    inputs: Matcher,
    /// Files its command names (`python3 scripts/gen.py`): they decide the result too.
    script: HashSet<String>,
}

impl Ready {
    pub fn new(g: Generator) -> Result<Ready, String> {
        let bad = |e: String| format!("{}: generator `{}`: {e}", g.from, g.name);
        let (inputs, outputs) = (Matcher::new(&g.inputs).map_err(bad)?, Matcher::new(&g.outputs).map_err(bad)?);
        let script = g
            .run
            .split(|c: char| c.is_whitespace() || "\"'`;|&()<>=".contains(c))
            .filter(|w| w.contains(['/', '.']) && !w.starts_with('-'))
            .filter_map(|w| join(&g.dir, w))
            .collect();
        Ok(Ready { g, inputs, outputs, script })
    }

    /// Whether the file decides what it writes. Its own outputs never do.
    pub fn reads(&self, path: &str) -> bool {
        (self.inputs.is_match(path) || self.script.contains(path) || path == self.g.from && !self.g.declared())
            && !self.outputs.is_match(path)
    }
}

/// `rel` from the folder `dir`, as a path from the root; none when it leaves the repository.
fn join(dir: &str, rel: &str) -> Option<String> {
    let mut out: Vec<&str> = Vec::new();
    for part in dir.split('/').chain(rel.split('/')) {
        match part {
            "" | "." => {}
            ".." => drop(out.pop()?),
            p => out.push(p),
        }
    }
    Some(out.join("/"))
}

/// The same for a pattern, keeping its `!`.
fn join_pattern(dir: &str, p: &str) -> Option<String> {
    match p.strip_prefix('!') {
        Some(p) => join(dir, p).map(|p| format!("!{p}")),
        None => join(dir, p),
    }
}

fn parse(text: &str) -> Result<Config, String> {
    let cfg: Config = serde_yaml_ng::from_str(text).map_err(|e| format!("{CONFIG_FILE}: {e}"))?;
    let mut seen = HashSet::new();
    for e in &cfg.generators {
        let bad = |why: &str| Err(format!("{CONFIG_FILE}: generator `{}`: {why}", e.name));
        if !seen.insert(e.name.as_str()) {
            return bad("two have this name");
        }
        if e.run.trim().is_empty() || e.outputs.is_empty() || e.inputs.is_empty() {
            return bad("needs `run`, `inputs` and `outputs`");
        }
        if let Some(p) = e.inputs.iter().chain(&e.outputs).find(|p| join_pattern(&e.dir, p).is_none()) {
            return bad(&format!("`{p}` is outside the repository"));
        }
    }
    Ok(cfg)
}

/// The generators of a checkout, and where their configuration was read.
pub struct Found {
    pub generators: Vec<Ready>,
    /// What a person should know about where they come from.
    pub note: Option<String>,
}

/// The generators of the checkout at `root`. Agents get the ones the default branch declares, as
/// with worktree steps: a branch can't give itself a command to run.
pub fn load(root: &Path, files: &Files, agent: bool) -> Result<Found, String> {
    let here = std::fs::read_to_string(root.join(CONFIG_FILE)).ok();
    let (text, note) = if agent {
        let branch = crate::hub::worktrees::default_branch(root).unwrap_or_else(|| "main".into());
        let branch = branch.trim_start_matches("origin/").to_string();
        let show = |r: &str| crate::git::read(root, &["show", &format!("{r}:{CONFIG_FILE}")]);
        let has = |r: &str| crate::git::read(root, &["rev-parse", "--verify", "-q", r]).is_some();
        let from = format!("origin/{branch}");
        let from = if has(&from) { from } else { branch };
        let theirs = show(&from);
        let differs = theirs != here;
        let note = format!("agents use `{CONFIG_FILE}` as it is on `{from}`; this checkout's differs");
        (theirs, differs.then_some(note))
    } else {
        (here, None)
    };
    let cfg = text.as_deref().map(parse).transpose()?.unwrap_or_default();
    let mut all: Vec<Generator> = if cfg.detect.unwrap_or(true) { detect::detect(root, files) } else { vec![] };
    all.retain(|g| !cfg.skip.contains(&g.name));
    for e in cfg.generators {
        let at = |ps: &[String]| ps.iter().filter_map(|p| join_pattern(&e.dir, p)).collect();
        let g = Generator {
            inputs: at(&e.inputs),
            outputs: at(&e.outputs),
            dir: join("", &e.dir).unwrap_or_default(),
            name: e.name,
            run: e.run,
            stage: e.stage,
            from: CONFIG_FILE.into(),
            cannot: None,
        };
        // A declared one takes the place of the recognized one that writes the same files.
        all.retain(|d| d.name != g.name && !d.outputs.iter().any(|o| g.outputs.contains(o)));
        all.push(g);
    }
    let generators = all.into_iter().map(Ready::new).collect::<Result<_, _>>()?;
    Ok(Found { generators, note })
}

/// What a generator read and wrote the last time it ran here, by name.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Record {
    inputs: String,
    outputs: String,
}

type State = BTreeMap<String, Record>;

/// Kept in the worktree's own git folder: never committed, gone with the worktree.
fn state_file(root: &Path) -> Option<std::path::PathBuf> {
    crate::git::read_trimmed(root, &["rev-parse", "--absolute-git-dir"])
        .map(|d| Path::new(&d).join("gittem-generated.json"))
}

fn state(root: &Path) -> State {
    state_file(root)
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save(root: &Path, s: &State) {
    if let (Some(f), Ok(b)) = (state_file(root), serde_json::to_vec_pretty(s)) {
        let _ = std::fs::write(f, b);
    }
}
