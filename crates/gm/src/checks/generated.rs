//! The check gittem adds itself: generated files a change edited by hand. It is there when a
//! repository has generators and the change breaks it, and costs a report nothing otherwise.

use std::path::Path;
use std::time::Instant;

use super::{CheckDef, CheckReport, CheckResult, Kind, MAX_VIOLATIONS, Mode, Violation, changed_files, resolve_base};

const ID: &str = "generated-files";

pub(super) fn add(root: &Path, r: &mut CheckReport, base: Option<&str>) {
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
    let edits = match crate::generate::edited::edited(root, &changed) {
        Ok(e) => e,
        Err(e) => return r.notes.push(format!("generated files weren't checked: {e}")),
    };
    if edits.is_empty() || r.checks.iter().any(|c| c.def.id == ID) {
        return;
    }
    // A recognized generator may be set up in a way gittem misreads: it warns.
    let declared = edits.iter().any(|e| e.generator.declared());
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
        files_checked: edits.len(),
        violation_count: edits.len(),
        violations: edits
            .iter()
            .take(MAX_VIOLATIONS)
            .map(|e| Violation { path: e.path.clone(), line: None, excerpt: None, message: e.say() })
            .collect(),
        known: None,
        idle: vec![],
        duration_us: start.elapsed().as_micros() as u64,
    });
    r.summary.checks += 1;
    r.summary.failed += 1;
    r.summary.violations += edits.len();
    if declared {
        r.summary.errors += 1;
        r.ok = Some(false);
    } else {
        r.summary.warnings += 1;
    }
}
