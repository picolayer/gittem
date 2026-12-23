//! The human-readable report `gm check` prints.

use super::{CONFIG_PATH, CheckReport, Mode};

/// Human-readable report for `gm check`.
pub fn render(r: &CheckReport) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    if !r.config_found {
        let ran = if r.checks.is_empty() {
            "nothing was checked, so this is not a pass"
        } else {
            "only gittem's own checks ran, so this is not a pass"
        };
        let _ = writeln!(o, "gm check: no {CONFIG_PATH} in {}: {ran}", r.root);
        if !r.existing.is_empty() {
            let _ = writeln!(o, "This repository's own checks, to run yourself:");
            for e in &r.existing {
                let _ = writeln!(o, "  {:<28} {}   ({})", e.name, e.run, e.from);
            }
            let _ = writeln!(o, "\nAs checks `gm verify` runs, to paste into {CONFIG_PATH}:\n\nchecks:");
            for e in &r.existing {
                for l in e.yaml.lines() {
                    let _ = writeln!(o, "  {l}");
                }
            }
        }
        if r.checks.is_empty() {
            for n in &r.notes {
                let _ = writeln!(o, "note: {n}");
            }
            return o;
        }
    }
    let scope = match (r.mode, &r.changed_files) {
        (Mode::Change, Some(ch)) => {
            let base = match (&r.base.base, &r.base.base_sha) {
                (Some(b), Some(s)) => match &r.base.reason {
                    Some(why) => format!("{b} @ {} ({why})", &s[..s.len().min(10)]),
                    None => format!("{b} @ {}", &s[..s.len().min(10)]),
                },
                _ => "(no commits yet: every file counts)".into(),
            };
            format!("change vs {base} · {} changed file{}", ch.len(), if ch.len() == 1 { "" } else { "s" })
        }
        _ => format!("whole tree · {} files", r.files_scanned),
    };
    let _ = writeln!(
        o,
        "gm check · {} check{} · {scope} · {} ms",
        r.checks.len(),
        if r.checks.len() == 1 { "" } else { "s" },
        r.duration_ms
    );
    if let Some(n) = &r.base.note {
        let _ = writeln!(o, "  note: {n}");
    }
    for e in &r.parse_errors {
        let at = e.line.map(|l| format!(":{l}")).unwrap_or_default();
        let _ = writeln!(o, "  config error  {CONFIG_PATH}{at}  {}", e.message);
    }
    let w = r.checks.iter().map(|c| c.def.id.len()).max().unwrap_or(0);
    for c in &r.checks {
        let tag = match (c.status.as_str(), c.def.severity.as_str()) {
            ("pass", _) => "ok  ",
            ("fail", "error") => "FAIL",
            ("fail", _) => "warn",
            ("disabled", _) => "off ",
            ("planned", _) => "plan",
            ("open", _) => "open",
            _ => "skip",
        };
        let count = if c.violation_count > 0 {
            format!("  ({} violation{})", c.violation_count, if c.violation_count == 1 { "" } else { "s" })
        } else {
            String::new()
        };
        let count = match c.known {
            Some(n) if n > 0 => format!("{count}  ({n} known left)"),
            _ => count,
        };
        let _ = writeln!(o, "  {tag}  {:<w$}  {}{count}", c.def.id, c.def.description);
        if let Some(n) = &c.note {
            let _ = writeln!(o, "        {:<w$}  {n}", "");
        }
        for n in c.idle.iter().take(5) {
            let _ = writeln!(o, "        {:<w$}  {n}", "");
        }
        if c.idle.len() > 5 {
            let _ = writeln!(o, "        {:<w$}  … {} more like these", "", c.idle.len() - 5);
        }
        for v in c.violations.iter().take(20) {
            let at = v.line.map(|l| format!(":{l}")).unwrap_or_default();
            let ex = v.excerpt.as_ref().map(|e| format!("  | {e}")).unwrap_or_default();
            let _ = writeln!(o, "        {}{at}  {}{ex}", v.path, v.message);
        }
        if c.violation_count > 20 {
            let _ = writeln!(o, "        … {} more", c.violation_count - 20);
        }
    }
    for n in &r.notes {
        let _ = writeln!(o, "  note: {n}");
    }
    let s = &r.summary;
    let _ = writeln!(
        o,
        "{}: {} passed, {} failed ({} error, {} warn), {} skipped{}",
        match r.ok {
            Some(true) => "ok",
            None if s.errors == 0 => "no error",
            _ => "failed",
        },
        s.passed,
        s.failed,
        s.errors,
        s.warnings,
        s.skipped,
        if r.parse_errors.is_empty() { String::new() } else { format!(", {} config error(s)", r.parse_errors.len()) }
    );
    o
}
