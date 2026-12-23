//! Outputs edited by hand: changed when nothing that decides them did. The next run of the
//! generator would undo the edit, so the check names the generator and what to change instead.

use std::collections::HashSet;
use std::path::Path;

use super::files::{inputs_hash, outputs_hash};
use super::run::some_of;
use super::{Files, Generator, Ready, load, state};

pub struct Edit {
    pub path: String,
    pub generator: Generator,
}

impl Edit {
    pub fn say(&self) -> String {
        let g = &self.generator;
        let from = if g.inputs.is_empty() { String::new() } else { format!(" from {}", some_of(&g.inputs)) };
        format!(
            "written by the generator `{}`{from}, none of which changed: change those, then run `gm generate {}`",
            g.name,
            quoted(&g.name)
        )
    }
}

/// A name as an argument: most need no quotes.
pub(super) fn quoted(name: &str) -> String {
    if name.contains(|c: char| !c.is_ascii_alphanumeric() && !"-_./".contains(c)) {
        crate::impact::shell_quote(name)
    } else {
        name.to_string()
    }
}

/// A new version of a generator, or of the language it runs on, writes something new too.
const VERSIONS: &[&str] = &[
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
    "uv.lock",
    "poetry.lock",
    "Cargo.lock",
    "Gemfile.lock",
    "composer.lock",
    "go.sum",
    "go.mod",
    "requirements.txt",
    "mise.toml",
    ".tool-versions",
];

/// A recognized generator can write into a folder that holds other files (`out: .`): there only
/// those that say they are generated are its own.
pub fn owns(root: &Path, r: &Ready, path: &str) -> bool {
    r.outputs.is_match(path) && (r.g.declared() || says_generated(root, path))
}

fn says_generated(root: &Path, path: &str) -> bool {
    std::fs::read_to_string(root.join(path)).is_ok_and(|t| crate::index::is_generated(path, &t))
}

/// Which of the files a change touches are outputs edited by hand, or why that can't be told.
pub fn edited(root: &Path, changed: &[String]) -> Result<Vec<Edit>, String> {
    let bumped = |p: &String| VERSIONS.contains(&p.rsplit('/').next().unwrap_or(p));
    if changed.is_empty() || changed.iter().any(bumped) {
        return Ok(vec![]);
    }
    let read = Files::read(root);
    let found = load(root, &read, false)?;
    let declared = super::redeclared(root, changed);
    let suspects: Vec<&Ready> = found
        .generators
        .iter()
        .filter(|r| changed.iter().any(|p| r.outputs.is_match(p)))
        .filter(|r| !(r.g.declared() && declared || changed.iter().any(|p| r.reads(p))))
        .collect();
    if suspects.is_empty() {
        return Ok(vec![]);
    }
    let files = Files::with_outputs(root, &found.generators);
    let ran = state(root);
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for r in suspects {
        // What it wrote here, as it wrote it.
        if ran
            .get(&r.g.name)
            .is_some_and(|d| d.inputs == inputs_hash(&files, r) && d.outputs == outputs_hash(&files, r))
        {
            continue;
        }
        for p in changed.iter().filter(|p| root.join(p).is_file() && owns(root, r, p)) {
            if seen.insert(p) {
                out.push(Edit { path: p.clone(), generator: r.g.clone() });
            }
        }
    }
    Ok(out)
}

/// Runnable generators the change reaches, for `gm verify` to check.
pub fn touched(root: &Path, changed: &[String]) -> Vec<String> {
    // The check fails with the mistake: nothing to run is no pass.
    let Ok(found) = load(root, &Files::read(root), false) else {
        return vec![format!("{}, which has a mistake", super::CONFIG)];
    };
    let declared = super::redeclared(root, changed);
    let hit = |r: &Ready, p: &String| r.reads(p) || r.outputs.is_match(p) || r.g.declared() && declared;
    let hits = found.generators.iter().filter(|r| r.g.cannot.is_none() && changed.iter().any(|p| hit(r, p)));
    hits.map(|r| r.g.name.clone()).collect()
}

/// What writes a file, for whoever is about to edit it.
pub fn writer(root: &Path, path: &str) -> Option<String> {
    let found = load(root, &Files::read(root), false).ok()?;
    let r = found.generators.iter().find(|r| r.outputs.is_match(path))?;
    let from = if r.g.inputs.is_empty() { String::new() } else { format!(", from {}", some_of(&r.g.inputs)) };
    Some(format!("the generator `{}` writes it{from}; `gm generate` runs it", r.g.name))
}
