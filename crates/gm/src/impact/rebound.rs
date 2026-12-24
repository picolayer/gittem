//! Imports that changed. `from vat_v1 import vat` → `from vat_v2 import vat` changes no function's
//! lines, but every function that calls `vat`; and in a barrel, every file that gets `vat` there.

use std::collections::{BTreeMap, BTreeSet};

use super::statements::{Statement, is_js, is_module, statements};
use crate::index::CodeIndex;

/// What changed between two versions of a file's imports.
#[derive(Debug, Default)]
pub(super) struct Rebound {
    /// Names of the file that come from elsewhere now, or from nowhere.
    pub names: BTreeSet<String>,
    /// Names others get from this file that do; `*` when they can't be listed.
    pub handed: BTreeSet<String>,
    /// An import that is run, not used (`import "./setup"`), or whose names aren't known.
    pub module_line: Option<usize>,
}

/// Where one name comes from: the module, and its name there.
type Source = (String, String);

/// Styles and pictures: no test sees them change through an import.
const LOOKS: &[&str] = &[".css", ".scss", ".sass", ".less", ".svg", ".png", ".jpg", ".gif", ".webp", ".woff2"];

impl Rebound {
    pub(super) fn between(idx: &CodeIndex, path: &str, old: &str, new: &[&str]) -> Rebound {
        let old: Vec<&str> = old.lines().collect();
        let (was, is) = (statements(path, &old), statements(path, new));
        let mut out = Rebound::default();
        let python = path.ends_with(".py");
        for export in [false, true] {
            let (a, b) = (sources(&was, export), sources(&is, export));
            let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            for local in keys.into_iter().filter(|k| a.get(*k) != b.get(*k)) {
                let mut names = BTreeSet::from([local.clone()]);
                if local == "*" {
                    // Every name of the modules that came or went.
                    let none = BTreeSet::new();
                    let (a, b) = (a.get(local).unwrap_or(&none), b.get(local).unwrap_or(&none));
                    names = a.symmetric_difference(b).flat_map(|(module, _)| all_of(idx, path, module)).collect();
                    if names.contains("*") && !export {
                        out.module_line.get_or_insert(line_of(&is, "*"));
                    }
                }
                // In Python every import can be imported from here.
                if export || python {
                    out.handed.extend(names.iter().cloned());
                }
                if !export {
                    out.names.extend(names.into_iter().filter(|n| n != "*"));
                }
            }
        }
        let run = |all: &[Statement]| -> BTreeSet<String> {
            let bare = all.iter().filter(|s| s.binds.is_empty() && !s.export && !s.types && !s.module.is_empty());
            bare.map(|s| s.module.clone()).filter(|m| !LOOKS.iter().any(|e| m.ends_with(e))).collect()
        };
        if is_js(path) && run(&was) != run(&is) {
            out.module_line.get_or_insert(is.first().map_or(1, |s| s.lines.0));
        }
        out
    }
}

fn line_of(all: &[Statement], local: &str) -> usize {
    all.iter().find(|s| s.binds.iter().any(|b| b.local == local)).map_or(1, |s| s.lines.0)
}

/// Each name the statements bind (or, with `export`, hand on), with where it comes from.
fn sources(all: &[Statement], export: bool) -> BTreeMap<String, BTreeSet<Source>> {
    let mut out: BTreeMap<String, BTreeSet<Source>> = BTreeMap::new();
    for s in all.iter().filter(|s| s.export == export && !s.types && !s.code) {
        for b in &s.binds {
            out.entry(b.local.clone()).or_default().insert((s.module.clone(), b.name.clone()));
        }
    }
    out
}

/// The names a file gives others: what it defines at its top level, and what it hands on.
/// `*` when the module isn't a file here, or hands on names of its own `export *`.
fn all_of(idx: &CodeIndex, from: &str, module: &str) -> Vec<String> {
    let Some(f) = idx.files.iter().find(|f| f.path != from && is_module(from, module, &f.path, None)) else {
        return vec!["*".into()];
    };
    let text = f.text();
    let lines: Vec<&str> = text.lines().collect();
    let own = idx.symbols_in(&f.path).into_iter().filter(|s| s.container.is_none()).map(|s| s.name.to_string());
    let handed = statements(&f.path, &lines).into_iter().filter(|s| s.export).flat_map(|s| s.binds).map(|b| b.local);
    own.chain(handed).collect()
}
