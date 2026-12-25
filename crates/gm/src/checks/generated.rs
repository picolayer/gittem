//! The check gittem adds itself: generated files a change edited by hand. It is there when a
//! repository has generators and the change breaks it, and costs a report nothing otherwise.

use std::path::Path;
use std::time::Instant;

use super::{CheckDef, CheckReport, CheckResult, Kind, MAX_VIOLATIONS, Mode, Violation, changed_files, resolve_base};

pub(super) const ID: &str = "generated-files";

pub(super) fn add(root: &Path, r: &mut CheckReport, base: Option<&str>, wanted: bool) {
    if r.mode != Mode::Change {
        return;
    }
    let start = Instant::now();
    // Without a checks file the report has no change of its own.
    let changed = match &r.changed_files {
        Some(c) => c.clone(),
        None => {
            r.base = resolve_base(root, base, None);
            let c = changed_files(root, &r.base).unwrap_or_default();
            r.changed_files = Some(c.clone());
            c
        }
    };
    if !wanted {
        return;
    }
    let edits = match crate::generate::edited::edited(root, &changed) {
        Ok(e) => e,
        Err(e) => return r.notes.push(format!("generated files weren't checked: {e}")),
    };
    let waiting = crate::generate::merges::pending(root);
    if edits.is_empty() && waiting.is_empty() || r.checks.iter().any(|c| c.def.id == ID) {
        return;
    }
    // A recognized generator may be set up in a way gittem misreads: it warns.
    let declared = !waiting.is_empty() || edits.iter().any(|e| e.generator.declared());
    let count = edits.len() + waiting.len();
    let half = waiting.iter().map(|p| Violation {
        path: p.clone(),
        line: None,
        excerpt: None,
        message: "a merge took one side of it: run `gm generate` and commit what it writes".into(),
    });
    let severity = if declared { "error" } else { "warn" };
    let mut from: Vec<String> = edits.iter().map(|e| e.generator.from.clone()).collect();
    from.dedup();
    r.checks.push(CheckResult {
        def: CheckDef {
            id: ID.into(),
            description: "Generated files are changed by their generators, not by hand".into(),
            kind: Kind::Generated,
            severity: severity.into(),
            paths: vec![],
            except: vec![],
            source: from.first().cloned(),
            enabled: true,
            line: None,
            params: serde_json::json!({}),
        },
        status: "fail".into(),
        note: None,
        files_checked: count,
        violation_count: count,
        violations: edits
            .iter()
            .map(|e| Violation { path: e.path.clone(), line: None, excerpt: None, message: e.say() })
            .chain(half)
            .take(MAX_VIOLATIONS)
            .collect(),
        known: None,
        idle: vec![],
        duration_us: start.elapsed().as_micros() as u64,
    });
    r.summary.checks += 1;
    r.summary.failed += 1;
    r.summary.violations += count;
    if declared {
        r.summary.errors += 1;
        r.ok = Some(false);
    } else {
        r.summary.warnings += 1;
    }
}
