//! `credentials`: the check gittem adds itself when a change adds a credential. It fails for one
//! known by its format or from the secrets store, and warns for one guessed from a name.

use std::path::Path;
use std::time::Instant;

use super::Found;
use crate::checks::{CheckDef, CheckReport, CheckResult, Kind, Mode, Violation};

pub const ID: &str = "credentials";
/// Violations a report carries; the count says how many there are.
const MAX_SHOWN: usize = 100;
/// The tree without files, which every repository has.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

pub const FIX: &str = "Take the value out of the file: a person stores it with `gm secrets set NAME`, and `gm run -- <command>` gives it to the program that needs it. A made-up value: `gittem-allow: credentials <why>` on the line or above it";

fn short(commit: &str) -> &str {
    &commit[..commit.len().min(10)]
}

/// What was found and what to do about it, without where and never with the value.
pub fn message(f: &Found) -> String {
    let starts = f.starts.as_ref().map(|s| format!(", starting `{s}`")).unwrap_or_default();
    let what = format!("{}{starts}", f.what);
    match (&f.pushed, &f.commit, f.line) {
        (Some(on), Some(c), at) => format!(
            "{what}. It is already on `{on}` (commit {}{}): revoke it where it was made, taking it out of the code isn't enough",
            short(c),
            if at.is_none() { ", taken out since" } else { "" }
        ),
        (None, Some(c), Some(_)) => {
            format!("{what}. Commit {} has it too: take it out of that commit before you push", short(c))
        }
        (_, Some(c), None) => {
            format!("{what}. A later commit took it out, but {} still has it: squash them before you push", short(c))
        }
        _ => what,
    }
}

/// Nothing in the repository can still undo it: it is gone from the files, and others have it.
fn only_to_revoke(f: &Found) -> bool {
    f.pushed.is_some() && f.line.is_none()
}

/// The id of the check, when it would fail (and not only warn) on the change since `base`.
pub fn fails(root: &Path, base: &str) -> Option<String> {
    let info = crate::checks::BaseInfo { git: true, base_sha: Some(base.into()), ..Default::default() };
    let own = crate::checks::load(root).checks.into_iter().find(|c| c.kind == Kind::Credentials);
    if own.as_ref().is_some_and(|c| !c.enabled || c.severity != "error") {
        return None;
    }
    crate::checks::changed_files(root, &info).filter(|c| !c.is_empty())?;
    let (found, _) = super::of_change(root, base, true);
    let bad = found.iter().any(|f| !only_to_revoke(f) && (own.is_some() || f.sure));
    bad.then(|| own.map_or(ID.to_string(), |c| c.id))
}

/// Add the check to a report on a change, unless the checks file switched it off.
pub fn add(root: &Path, r: &mut CheckReport, store: bool) {
    let own = r.checks.iter().position(|c| c.def.kind == Kind::Credentials);
    if r.mode != Mode::Change || own.is_some_and(|i| !r.checks[i].def.enabled) {
        return;
    }
    // Before the first commit, everything is new.
    let first = || r.base.note.as_deref().is_some_and(|n| n.starts_with("no commits")).then(|| EMPTY_TREE.to_string());
    let Some(sha) = r.base.base_sha.clone().or_else(first) else { return };
    let start = Instant::now();
    let (found, notes) = super::of_change(root, &sha, store);
    let (revoke, open): (Vec<Found>, Vec<Found>) = found.into_iter().partition(only_to_revoke);
    let mut said: Vec<String> = Vec::new();
    if !open.is_empty() {
        said.push(FIX.into());
    }
    said.extend(revoke.iter().take(5).map(|f| format!("{}: {}", f.path, message(f))));
    said.extend(notes);
    if own.is_none() && said.is_empty() {
        return;
    }
    let mut def = own.map(|i| r.checks[i].def.clone()).unwrap_or_else(|| CheckDef {
        id: ID.into(),
        description: "A change adds no credentials".into(),
        kind: Kind::Credentials,
        severity: "warn".into(),
        paths: vec![],
        except: vec![],
        source: None,
        enabled: true,
        line: None,
        params: serde_json::json!({}),
    });
    if own.is_none() && open.iter().any(|f| f.sure) {
        def.severity = "error".into();
    }
    let count = open.len();
    let error = def.severity == "error";
    let result = CheckResult {
        def,
        status: if count > 0 { "fail" } else { "pass" }.into(),
        note: (!said.is_empty()).then(|| said.join(". ")),
        files_checked: r.changed_files.as_ref().map_or(0, Vec::len),
        violation_count: count,
        violations: open
            .iter()
            .take(MAX_SHOWN)
            // No excerpt: the line has the value.
            .map(|f| Violation { path: f.path.clone(), line: f.line, excerpt: None, message: message(f) })
            .collect(),
        known: None,
        idle: vec![],
        duration_us: start.elapsed().as_micros() as u64,
    };
    match own {
        Some(i) => {
            r.checks[i] = result;
            if count > 0 {
                r.summary.passed -= 1;
            }
        }
        None => {
            r.checks.push(result);
            r.summary.checks += 1;
            if count == 0 {
                r.summary.passed += 1;
            }
        }
    }
    if count > 0 {
        r.summary.failed += 1;
        r.summary.violations += count;
        if error {
            r.summary.errors += 1;
            r.ok = Some(false);
        } else {
            r.summary.warnings += 1;
        }
    }
}
