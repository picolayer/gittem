//! Files a generator writes, among those several pieces of work change. Where the repository has
//! gittem's merge driver, git doesn't stop on them and they are written again after the merge:
//! they are no conflict, and listed apart.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::Serialize;

use crate::generate::{Files, edited, load, merges};

#[derive(Debug, Clone, Serialize)]
pub struct Regenerated {
    pub path: String,
    pub generator: String,
    pub work: Vec<String>,
}

pub(super) struct Outputs {
    /// Path to the generator that writes it.
    by: HashMap<String, String>,
    on: bool,
}

impl Outputs {
    /// The generators of the shared files; nothing is read when no file is shared.
    pub(super) fn of(root: &Path, shared: &[&str]) -> Outputs {
        let none = Outputs { by: HashMap::new(), on: false };
        if shared.is_empty() {
            return none;
        }
        let Ok(found) = load(root, &Files::read(root), false) else { return none };
        let writer = |p: &str| found.generators.iter().find(|r| r.g.cannot.is_none() && edited::owns(root, r, p));
        let by: HashMap<String, String> =
            shared.iter().filter_map(|p| Some((p.to_string(), writer(p)?.g.name.clone()))).collect();
        Outputs { on: !by.is_empty() && merges::installed(root), by }
    }

    /// Whether a conflict in it resolves itself.
    pub(super) fn settles(&self, path: &str) -> bool {
        self.on && self.by.contains_key(path)
    }

    pub(super) fn advice(&self, path: &str) -> Option<String> {
        let g = self.by.get(path)?;
        Some(format!(
            "The generator `{g}` writes it: don't merge it by hand, take either side and run `gm generate`. `gm generate --merges on` has git and gittem do that by themselves."
        ))
    }

    pub(super) fn list(&self, in_flight: &BTreeMap<String, Vec<String>>) -> Vec<Regenerated> {
        let mut out: Vec<Regenerated> = in_flight
            .iter()
            .filter(|(p, ids)| ids.len() > 1 && self.settles(p))
            .map(|(p, ids)| Regenerated { path: p.clone(), generator: self.by[p].clone(), work: ids.clone() })
            .collect();
        out.sort_by_key(|r| std::cmp::Reverse(r.work.len()));
        out.truncate(100);
        out
    }
}
