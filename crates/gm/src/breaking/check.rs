//! `contract-breaks`: the check gittem adds itself when a change breaks a contract. It fails when
//! something is sure to use what broke, and warns when no user was found.

use std::path::Path;
use std::time::Instant;

use super::{Change, Found, Level, Side, User};
use crate::checks::{CheckDef, CheckReport, CheckResult, Kind, Mode, Violation};

pub const ID: &str = "contract-breaks";
/// Violations a report carries; the count says how many there are.
const MAX_SHOWN: usize = 100;

fn who(us: &[&User]) -> String {
    let one = |u: &&User| format!("{}:{}", u.path, u.line);
    let shown: Vec<String> = us.iter().take(4).map(one).collect();
    let more = if us.len() > 4 { format!(" and {} more", us.len() - 4) } else { String::new() };
    format!("{}{more}", shown.join(", "))
}

/// Who a break reaches, in a sentence.
pub fn affected(c: &Change) -> String {
    let here: Vec<&User> = c.users.iter().filter(|u| u.worktree.is_none()).collect();
    let mut out = Vec::new();
    let verb = |us: &[&User]| if us.iter().any(|u| u.sure) { "used by" } else { "may be used by" };
    if !here.is_empty() {
        out.push(format!("{} {}", verb(&here), who(&here)));
    }
    let mut trees: Vec<&str> = c.users.iter().filter_map(|u| u.worktree.as_deref()).collect();
    trees.dedup();
    for t in trees {
        let us: Vec<&User> = c.users.iter().filter(|u| u.worktree.as_deref() == Some(t)).collect();
        out.push(format!("{} unmerged work in worktree `{t}` ({})", verb(&us), who(&us)));
    }
    if out.is_empty() {
        out.push(
            match c.breaks {
                Side::Readers => "no reader found in this repository; ones outside it break",
                Side::Writers => "no caller that sends it found in this repository; ones outside it break",
                Side::Both => "no user found in this repository; ones outside it break",
            }
            .into(),
        );
    }
    out.join("; ")
}

/// A break as an agent or a person reads it: what, who, and what to do.
pub fn message(c: &Change) -> String {
    format!("{}: {}. Instead: {}", c.say(), affected(c), c.fix)
}

pub const MEANT: &str = "Meant? Commit it as breaking (`feat!: …` or a `BREAKING CHANGE:` footer), or run `gm check --record contract-breaks`";

/// What a report says about the breaks: for `note`.
fn note(found: &Found, open: usize) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    if open > 0 {
        out.push(MEANT.into());
    }
    let unclear: Vec<String> = found.changes.iter().filter(|c| c.level == Level::Unclear).map(Change::say).collect();
    if !unclear.is_empty() {
        let more = if unclear.len() > 3 {
            format!("; and {} more (`--json` has them)", unclear.len() - 3)
        } else {
            String::new()
        };
        out.push(format!("Not sure these break anyone: {}{more}", unclear[..unclear.len().min(3)].join("; ")));
    }
    let meant = found.changes.iter().filter(|c| c.accepted.is_some()).count();
    if meant > 0 {
        out.push(format!("{meant} accepted as meant"));
    }
    out.extend(found.notes.iter().cloned());
    (!out.is_empty()).then(|| out.join(". "))
}

/// Add the check to a report on a change, unless the checks file switched it off. A check of kind
/// `contract_breaks` in the file sets its severity and leaves paths out.
pub fn add(root: &Path, r: &mut CheckReport, covers: impl Fn(&str) -> bool) {
    let own = r.checks.iter().position(|c| c.def.kind == Kind::ContractBreaks);
    if r.mode != Mode::Change || own.is_some_and(|i| !r.checks[i].def.enabled) {
        return;
    }
    let (Some(sha), Some(changed)) = (r.base.base_sha.clone(), r.changed_files.clone()) else { return };
    let start = Instant::now();
    let changed: Vec<String> = changed.into_iter().filter(|p| covers(p)).collect();
    let found = super::changes(root, &sha, &changed, true);
    if found.changes.is_empty() && found.notes.is_empty() {
        if let Some(i) = own {
            r.checks[i].files_checked = found.files;
        }
        return;
    }
    let open: Vec<&Change> = found.changes.iter().filter(|c| c.open()).collect();
    let used = open.iter().any(|c| c.users.iter().any(|u| u.sure));
    let mut def = own.map(|i| r.checks[i].def.clone()).unwrap_or_else(|| CheckDef {
        id: ID.into(),
        description: "A change keeps the contracts others rely on".into(),
        kind: Kind::ContractBreaks,
        severity: "warn".into(),
        paths: vec![],
        except: vec![],
        source: None,
        enabled: true,
        line: None,
        params: serde_json::json!({}),
    });
    if own.is_none() && used {
        def.severity = "error".into();
    }
    let count = open.len();
    let failed = count > 0;
    let error = failed && def.severity == "error";
    let result = CheckResult {
        def,
        status: if failed { "fail" } else { "pass" }.into(),
        note: note(&found, count),
        files_checked: found.files,
        violation_count: count,
        violations: open
            .iter()
            .take(MAX_SHOWN)
            .map(|c| Violation { path: c.path.clone(), line: c.line, excerpt: None, message: message(c) })
            .collect(),
        known: None,
        idle: vec![],
        duration_us: start.elapsed().as_micros() as u64,
    };
    match own {
        Some(i) => {
            r.checks[i] = result;
            if failed {
                r.summary.passed -= 1;
            }
        }
        None => {
            r.checks.push(result);
            r.summary.checks += 1;
            if !failed {
                r.summary.passed += 1;
            }
        }
    }
    if failed {
        r.summary.failed += 1;
        r.summary.violations += count;
        if error {
            r.summary.errors += 1;
            r.ok = Some(false);
        } else {
            r.summary.warnings += 1;
        }
    }
    r.contracts = found.changes;
}
