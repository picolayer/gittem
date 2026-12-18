//! The agent's change, for an agent: what it touches, the enforced checks, the type and lint
//! errors it introduced, and the lines no test runs.

use serde_json::{Value, json};

/// Impact report for an agent: changed symbols per file, impacted counts, tests and commands.
pub(super) fn changes_view(r: &Value) -> Value {
    let changed: Vec<Value> = r["changed"]
        .as_array()
        .map(|a| {
            a.iter()
                .take(100)
                .map(|c| {
                    let syms: Vec<&str> = c["symbols"]
                        .as_array()
                        .map(|s| s.iter().filter_map(|x| x["name"].as_str()).take(20).collect())
                        .unwrap_or_default();
                    json!({ "path": c["path"], "status": c["status"], "symbols": syms })
                })
                .collect()
        })
        .unwrap_or_default();
    let mut by_depth: std::collections::BTreeMap<u64, usize> = Default::default();
    for i in r["impacted"].as_array().into_iter().flatten() {
        *by_depth.entry(i["depth"].as_u64().unwrap_or(0)).or_default() += 1;
    }
    let direct: Vec<Value> = r["impacted"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|i| i["depth"] == 1 && i["test"] == false)
                .take(30)
                .map(|i| {
                    json!(format!("{} (uses {})", i["path"].as_str().unwrap_or(""), i["via"].as_str().unwrap_or("")))
                })
                .collect()
        })
        .unwrap_or_default();
    let tests: Vec<Value> = r["tests"].as_array().cloned().unwrap_or_default();
    let mut v = json!({
        "base": r["base"], "rev": r["rev"],
        "changed": changed,
        "impacted_files": r["impacted_total"],
        "impacted_by_depth": by_depth,
        "directly_impacted": direct,
        "tests": tests.iter().take(100).collect::<Vec<_>>(),
        "tests_selected": tests.len(),
        "tests_total": r["tests_total"],
        "commands": r["commands"],
        "packages": r["packages"],
        "matching": "by name: a file is impacted when it uses a changed symbol's name; names with many definitions count only in files that depend on the changed file",
    });
    if r["base_note"].is_string() {
        v["note"] = r["base_note"].clone();
    }
    v
}

/// Compact a checks report for an agent: what failed, where, and what to do.
pub(super) fn check_view(r: &Value) -> Value {
    let empty = vec![];
    if r["config_found"] != true {
        return json!({ "ok": true, "note": "No .gittem/checks.yaml in this project: nothing is enforced." });
    }
    let failing: Vec<Value> = r["checks"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|c| c["status"] == "fail")
        .map(|c| {
            let v: Vec<Value> = c["violations"]
                .as_array()
                .unwrap_or(&empty)
                .iter()
                .take(50)
                .map(|v| {
                    let at = match v["line"].as_u64() {
                        Some(l) => format!("{}:{l}", v["path"].as_str().unwrap_or("")),
                        None => v["path"].as_str().unwrap_or("").to_string(),
                    };
                    json!({ "at": at, "message": v["message"], "excerpt": v["excerpt"] })
                })
                .collect();
            json!({ "id": c["id"], "rule": c["description"], "severity": c["severity"], "violations": c["violation_count"], "where": v })
        })
        .collect();
    let skipped: Vec<Value> = r["checks"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|c| matches!(c["status"].as_str(), Some("skipped" | "planned")))
        .map(|c| json!({ "id": c["id"], "status": c["status"], "note": c["note"] }))
        .collect();
    json!({
        "ok": r["ok"],
        "mode": r["mode"],
        "base": r["base"],
        "base_sha": r["base_sha"],
        "note": r["base_note"],
        "changed_files": r["changed_files"].as_array().map(|a| a.len()),
        "summary": r["summary"],
        "config_errors": r["parse_errors"],
        "failing": failing,
        "skipped": skipped,
        "hint": if r["ok"] == true { "All error-severity checks pass." } else { "Fix the `error` violations above (or, for a deliberate exception, add `gittem-allow: <check id>` on or above the line) and run check_changes again." },
    })
}

pub(super) fn coverage_view(s: &Value) -> Value {
    if s["running"] == true {
        return Value::String(
            "Still running the affected tests under coverage; call coverage again in a minute.".into(),
        );
    }
    if let Some(e) = s["error"].as_str() {
        return Value::String(format!("Couldn't measure coverage: {e}"));
    }
    let p = &s["patch"];
    if s["tests"].as_u64() == Some(0) {
        return Value::String("No tests are affected by your change, so none of its lines are run by a test. Add tests next to the code you changed.".into());
    }
    let failed: Vec<&Value> = s["runs"].as_array().into_iter().flatten().filter(|r| r["status"] == "failed").collect();
    if !failed.is_empty() && p["lines"].as_u64().unwrap_or(0) == 0 {
        let mut out = String::from("Couldn't measure coverage: the tests didn't produce a report.");
        for r in failed {
            out.push_str(&format!(
                "\n{}: {}",
                r["tool"].as_str().unwrap_or(""),
                r["detail"].as_str().unwrap_or("").trim_start_matches("no coverage report; ")
            ));
        }
        return Value::String(out);
    }
    let (lines, covered) = (p["lines"].as_u64().unwrap_or(0), p["covered"].as_u64().unwrap_or(0));
    let mut out = format!(
        "{covered} of {lines} changed code lines are run by the {} affected test files ({} s).",
        s["tests"],
        s["ms"].as_u64().unwrap_or(0) / 1000
    );
    for r in s["runs"].as_array().into_iter().flatten().filter(|r| r["status"] != "skipped") {
        if let Some(d) = r["detail"].as_str() {
            out.push_str(&format!(
                "\n{} ({}): {}",
                r["tool"].as_str().unwrap_or(""),
                r["status"].as_str().unwrap_or(""),
                d.lines().next().unwrap_or("")
            ));
        }
    }
    for u in p["uncovered"].as_array().into_iter().flatten() {
        let ranges: Vec<String> = u[1]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                let (a, b) = (r[0].as_u64().unwrap_or(0), r[1].as_u64().unwrap_or(0));
                if a == b { a.to_string() } else { format!("{a}-{b}") }
            })
            .collect();
        out.push_str(&format!("\nnot run by any test: {}:{}", u[0].as_str().unwrap_or(""), ranges.join(",")));
    }
    for f in p["not_measured"].as_array().into_iter().flatten() {
        out.push_str(&format!("\nno test loads {}", f.as_str().unwrap_or("")));
    }
    Value::String(out)
}

/// Compact text: what ran, then each new problem as `path:line:col code message` with its line.
pub(super) fn diagnostics_view(s: &Value, all: bool) -> Value {
    let mut out = String::new();
    if let Some(e) = s["error"].as_str() {
        return Value::String(format!("Couldn't check: {e}"));
    }
    let r = &s["report"];
    if r.is_null() {
        return Value::String("Still checking; call diagnostics again in a moment.".into());
    }
    let empty = vec![];
    let runs = r["runs"].as_array().unwrap_or(&empty);
    let new = r["new"].as_array().unwrap_or(&empty);
    let errors: Vec<&Value> = new.iter().filter(|d| d["severity"] == "error").collect();
    let warnings = new.len() - errors.len();
    let shown: Vec<&Value> = if all { new.iter().collect() } else { errors.clone() };
    let ran: Vec<String> = runs
        .iter()
        .map(|t| {
            let unit = t["unit"].as_str().unwrap_or("");
            let at = if unit.is_empty() { String::new() } else { format!(" in {unit}") };
            match t["status"].as_str().unwrap_or("") {
                "ran" | "warm" => format!("{}{at}", t["tool"].as_str().unwrap_or("")),
                st => format!(
                    "{}{at} ({st}{})",
                    t["tool"].as_str().unwrap_or(""),
                    t["detail"].as_str().map(|d| format!(": {}", d.lines().next().unwrap_or(""))).unwrap_or_default()
                ),
            }
        })
        .collect();
    if runs.is_empty() {
        out.push_str("No changed files in a language with a type checker or linter configured.");
        return Value::String(out);
    }
    out.push_str(&format!(
        "{} new error{}{} from your change ({}; {} already on the base branch, not shown).",
        errors.len(),
        if errors.len() == 1 { "" } else { "s" },
        if warnings > 0 {
            format!(", {warnings} new warning{}", if warnings == 1 { "" } else { "s" })
        } else {
            String::new()
        },
        ran.join(", "),
        r["existing"].as_u64().unwrap_or(0)
    ));
    if s["stale"] == true || s["running"] == true {
        out.push_str(" Files changed during the check; call again for a fresh result.");
    }
    for d in shown.iter().take(60) {
        out.push_str(&format!(
            "\n\n{}:{}:{} {} {}{}",
            d["path"].as_str().unwrap_or(""),
            d["line"],
            d["col"],
            d["tool"].as_str().unwrap_or(""),
            d["code"].as_str().filter(|c| !c.is_empty()).map(|c| format!("{c} ")).unwrap_or_default(),
            d["message"].as_str().unwrap_or("")
        ));
        if let Some(t) = d["text"].as_str().filter(|t| !t.is_empty()) {
            out.push_str(&format!("\n    {}", short(t, 160)));
        }
    }
    if shown.len() > 60 {
        out.push_str(&format!("\n\n…and {} more.", shown.len() - 60));
    }
    Value::String(out)
}

fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n).collect::<String>()) }
}
