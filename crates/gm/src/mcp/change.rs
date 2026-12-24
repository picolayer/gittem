//! The agent's change, for an agent: what it touches, the enforced checks, the type and lint
//! errors it introduced, and the lines no test runs.

use serde_json::{Value, json};

/// How the impact view is cut: the default fits an agent's context; `detail` shows more; `offset`
/// pages through the selected tests.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ChangesPage {
    pub detail: bool,
    pub offset: usize,
    pub limit: Option<usize>,
}

/// The default view's size, in bytes of JSON: about 2,000 tokens.
const BUDGET: usize = 8_000;
const DETAIL_BUDGET: usize = 40_000;

fn cut(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_string();
    }
    format!("{}… ({} more characters)", &s[..s.floor_char_boundary(n)], s.len() - n)
}

/// Impact report for an agent: counts first, then the changed symbols, the most relevant tests
/// with a command for them, each command with why it runs, and one page of the selected tests
/// with their reason chains, within a size budget that says what it left out.
pub(super) fn changes_view(r: &Value, page: ChangesPage) -> Value {
    let arr = |k: &str| r[k].as_array().cloned().unwrap_or_default();
    let changed = arr("changed");
    let impacted = arr("impacted");
    let tests: Vec<String> = arr("tests").iter().filter_map(|t| t.as_str().map(String::from)).collect();
    let mut by_depth: std::collections::BTreeMap<u64, usize> = Default::default();
    for i in &impacted {
        *by_depth.entry(i["depth"].as_u64().unwrap_or(0)).or_default() += 1;
    }
    let symbols: usize = changed.iter().map(|c| c["symbols"].as_array().map_or(0, |s| s.len())).sum();
    let e = &r["estimate"];
    let summary = format!(
        "{} changed file(s), {symbols} changed symbol(s); {} file(s) use them ({} directly); {} of {} test files selected{}{}; {} command(s)",
        changed.len(),
        r["impacted_total"].as_u64().unwrap_or(0),
        by_depth.get(&1).copied().unwrap_or(0),
        tests.len(),
        r["tests_total"].as_u64().unwrap_or(0),
        match (e["tests"].as_u64(), e["percent"].as_f64()) {
            (Some(n), Some(p)) if n > 0 => format!(
                " (about {n} tests, {p}% of the suite's{})",
                e["seconds"].as_f64().map(|s| format!(", about {} to run", crate::text::secs(s))).unwrap_or_default()
            ),
            _ => String::new(),
        },
        r["full_suite"].as_str().map(|w| format!("; run the full suite: {w}")).unwrap_or_default(),
        r["commands"].as_array().map_or(0, |c| c.len()),
    );
    // Sizes to try, largest first, until the view fits the budget.
    let steps: &[(usize, usize, usize, usize, usize)] = if page.detail {
        &[(100, 20, 50, 100, 2000), (60, 12, 30, 60, 800), (30, 8, 20, 30, 400)]
    } else {
        &[(20, 8, 10, 20, 300), (10, 5, 8, 10, 200), (5, 3, 5, 5, 160), (3, 2, 3, 3, 120)]
    };
    let budget = if page.detail { DETAIL_BUDGET } else { BUDGET };
    let reasons = &r["reasons"];
    let mut v = json!({});
    for &(files, syms, direct, ntests, cmd_chars) in steps {
        let limit = page.limit.unwrap_or(ntests);
        let changed_v: Vec<Value> = changed
            .iter()
            .take(files)
            .map(|c| {
                let all: Vec<&str> =
                    c["symbols"].as_array().map(|s| s.iter().filter_map(|x| x["name"].as_str()).collect()).unwrap_or_default();
                let mut o = json!({ "path": c["path"], "status": c["status"], "symbols": all.iter().take(syms).collect::<Vec<_>>() });
                if all.len() > syms {
                    o["more_symbols"] = json!(all.len() - syms);
                }
                o
            })
            .collect();
        let direct_v: Vec<Value> = impacted
            .iter()
            .filter(|i| i["depth"] == 1 && i["test"] == false)
            .take(direct)
            .map(|i| json!(format!("{} (uses {})", i["path"].as_str().unwrap_or(""), i["via"].as_str().unwrap_or(""))))
            .collect();
        let tests_v: Vec<Value> = tests
            .iter()
            .skip(page.offset)
            .take(limit)
            .map(|t| json!({ "path": t, "why": cut(reasons[t.as_str()].as_str().unwrap_or(""), cmd_chars) }))
            .collect();
        let plan_v: Vec<Value> = r["plan"]
            .as_array()
            .into_iter()
            .flatten()
            .take(10)
            .map(|p| {
                json!({
                    "command": cut(p["command"].as_str().unwrap_or(""), cmd_chars),
                    "why": cut(p["why"].as_str().unwrap_or(""), cmd_chars),
                })
            })
            .collect();
        let sl = &r["shortlist"];
        let shortlist = json!({
            "tests": sl["tests"].as_array().into_iter().flatten().map(|t| json!({
                "path": t["path"], "ids": t["ids"], "why": cut(t["why"].as_str().unwrap_or(""), cmd_chars),
            })).collect::<Vec<_>>(),
            "commands": sl["commands"].as_array().into_iter().flatten().map(|c| json!(cut(c.as_str().unwrap_or(""), cmd_chars * 2))).collect::<Vec<_>>(),
            "more": sl["more"],
        });
        let shown = page.offset + tests_v.len();
        let mut omitted: Vec<String> = Vec::new();
        if changed.len() > files {
            omitted.push(format!("{} more changed files", changed.len() - files));
        }
        let direct_total = by_depth.get(&1).copied().unwrap_or(0);
        if direct_total > direct_v.len() {
            omitted.push(format!("{} more directly impacted files", direct_total - direct_v.len()));
        }
        if tests.len() > shown {
            omitted.push(format!("selected tests {}–{} (pass offset: {shown})", shown + 1, tests.len()));
        }
        v = json!({
            "summary": summary,
            "base": r["base"], "rev": r["rev"], "graph": r["graph"],
            "changed": changed_v,
            "impacted_by_depth": by_depth,
            "directly_impacted": direct_v,
            "shortlist": shortlist,
            "commands": plan_v,
            "tests": tests_v,
            "tests_selected": tests.len(),
            "tests_total": r["tests_total"],
            "matching": "by symbol: each changed line belongs to the innermost function, method or class around it, and a file is impacted when it uses one of those names (module-level code: every name the file defines)",
        });
        if !r["further"].is_null() {
            v["further"] = r["further"].clone();
        } else if let Some(n) = r["loaded"].as_u64().filter(|&n| n > 0 && r["full_suite"].is_null()) {
            v["loaded"] = json!(format!(
                "{n} more test files load the changed code, and none was seen to use what changed: the full suite tells for sure"
            ));
        }
        for k in ["full_suite", "uncovered", "unfollowed", "vendored", "contract_links", "infrastructure"] {
            match &r[k] {
                Value::Array(a) if !a.is_empty() => {
                    v[k] = json!(a.iter().take(direct).collect::<Vec<_>>());
                    if a.len() > direct {
                        omitted.push(format!("{} more {k}", a.len() - direct));
                    }
                }
                Value::String(_) => v[k] = r[k].clone(),
                _ => {}
            }
        }
        if r["base_note"].is_string() {
            v["note"] = r["base_note"].clone();
        }
        if let Ok(d) = serde_json::from_value::<Vec<crate::impact::deploys::Deploy>>(r["deploys"].clone()) {
            v["deploys"] = json!(crate::impact::deploys::render(&d));
        }
        if !omitted.is_empty() {
            v["omitted"] = json!(format!(
                "Left out to stay within {} KB: {}. {}",
                budget / 1000,
                omitted.join("; "),
                if page.detail {
                    "Page with offset and limit."
                } else {
                    "Pass detail: true for more, or offset and limit to page the tests."
                }
            ));
        }
        if serde_json::to_string(&v).map_or(0, |s| s.len()) <= budget {
            break;
        }
    }
    v
}

/// Compact a checks report for an agent: what failed, where, and what to do.
pub(super) fn check_view(r: &Value) -> Value {
    let empty = vec![];
    // gittem's own checks fail without a checks file too.
    let own =
        r["contracts"].is_array() || r["checks"].as_array().is_some_and(|c| c.iter().any(|c| c["status"] == "fail"));
    if r["config_found"] != true && !own {
        // Not `ok: true`: nothing was checked, which isn't a pass.
        let mut v = json!({
            "ok": null,
            "checked": 0,
            "note": "Not a pass: this project has no gittem.toml, so nothing was checked.",
        });
        if let Some(e) = r["existing"].as_array().filter(|e| !e.is_empty()) {
            const SHOWN: usize = 5;
            let brief = |c: &Value| {
                let mut b = json!({ "name": c["name"], "run": c["run"], "from": c["from"] });
                if c["ci"] == true {
                    b["ci"] = json!(true);
                }
                b
            };
            v["repository_checks"] = e.iter().take(SHOWN).map(brief).collect();
            if e.len() > SHOWN {
                v["more_repository_checks"] = json!(e.len() - SHOWN);
            }
            v["hint"] = json!(
                "Run these yourself before finishing: check_changes doesn't run commands. `gm check` lists them all, each with a `kind = \"command\"` check to paste into gittem.toml, which `gm verify` then runs."
            );
        }
        return v;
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
        .filter(|c| matches!(c["status"].as_str(), Some("skipped" | "planned" | "open")))
        .map(|c| json!({ "id": c["id"], "status": c["status"], "note": c["note"] }))
        .collect();
    // Rules that check nothing, exemptions nothing needs.
    let idle: Vec<Value> = r["checks"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|c| c["idle"].is_array())
        .map(|c| json!({ "id": c["id"], "notes": c["idle"] }))
        .collect();
    let failing_contracts = r["checks"]
        .as_array()
        .is_some_and(|c| c.iter().any(|c| c["kind"] == "contract_breaks" && c["status"] == "fail"));
    let mut v = json!({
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
        "hint": if r["ok"] == true { "All error-severity checks pass." } else if r["ok"].is_null() { "No error: read the warnings before you finish." } else { "Fix the `error` violations above (or, for a deliberate exception, add `gittem-allow: <check id>` on or above the line) and run check_changes again." },
    });
    if !idle.is_empty() {
        v["idle"] = json!(idle);
    }
    if r["config_found"] != true {
        v["note"] = json!("This project has no gittem.toml: only gittem's own checks ran.");
    }
    let contracts = |keep: &dyn Fn(&Value) -> bool| -> Vec<Value> {
        let all = r["contracts"].as_array().unwrap_or(&empty).iter().filter(|c| keep(c));
        all.take(20).map(|c| json!({ "at": c["path"], "name": c["name"], "what": c["what"] })).collect()
    };
    let unclear = contracts(&|c| c["level"] == "unclear");
    if !unclear.is_empty() {
        v["contracts_unclear"] = json!(unclear);
    }
    if failing_contracts {
        v["contracts_hint"] = json!(crate::breaking::check::MEANT);
    }
    v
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_repositorys_own_checks_are_five_without_their_drafts() {
        let all: Vec<Value> = (0..8)
            .map(|i| json!({ "name": format!("c{i}"), "run": "make lint", "from": "Makefile", "ci": i == 0, "toml": "[[checks]]" }))
            .collect();
        let v = check_view(&json!({ "config_found": false, "checks": [], "existing": all }));
        assert_eq!(v["repository_checks"].as_array().map(Vec::len), Some(5));
        assert_eq!(
            v["repository_checks"][0],
            json!({ "name": "c0", "run": "make lint", "from": "Makefile", "ci": true })
        );
        assert_eq!(v["more_repository_checks"], 3);
    }

    #[test]
    fn impact_view_fits_its_budget_and_says_what_it_left_out() {
        let tests: Vec<String> = (0..3000).map(|i| format!("tests/area_{}/test_case_{i}.py", i % 40)).collect();
        let reasons: serde_json::Map<String, Value> = tests
            .iter()
            .map(|t| (t.clone(), json!(format!("src/schema.py:resolve_status → tests/ops.py:STATUS_QUERY → {t}"))))
            .collect();
        let r = json!({
            "changed": (0..400).map(|i| json!({ "path": format!("src/m{i}.py"), "status": "modified",
                "symbols": (0..30).map(|k| json!({ "name": format!("fn_{k}") })).collect::<Vec<_>>() })).collect::<Vec<_>>(),
            "impacted": (0..2000).map(|i| json!({ "path": format!("src/u{i}.py"), "depth": 1, "via": "fn_1", "test": false })).collect::<Vec<_>>(),
            "impacted_total": 2000,
            "tests": tests, "tests_total": 3300, "reasons": reasons,
            "commands": [format!("pytest {}", "tests/x.py ".repeat(3000))],
            "plan": [{ "command": format!("pytest {}", "tests/x.py ".repeat(3000)), "why": "3000 test files" }],
            "shortlist": { "tests": [{ "path": "tests/test_status.py", "why": "src/schema.py:resolve_status → tests/test_status.py" }],
                           "commands": ["pytest tests/test_status.py"], "more": 2999 },
            "estimate": { "tests": 9000, "percent": 40.0 },
            "uncovered": (0..100).map(|i| format!("ios/F{i}.swift")).collect::<Vec<_>>(),
        });
        let v = changes_view(&r, ChangesPage::default());
        let size = serde_json::to_string(&v).unwrap().len();
        assert!(size <= BUDGET, "{size} bytes");
        assert!(v["summary"].as_str().unwrap().starts_with("400 changed file(s), 12000 changed symbol(s)"));
        assert_eq!(v["shortlist"]["commands"][0], "pytest tests/test_status.py");
        let omitted = v["omitted"].as_str().unwrap();
        assert!(omitted.contains("more changed files") && omitted.contains("pass offset"), "{omitted}");

        // The next page.
        let n = v["tests"].as_array().unwrap().len();
        let p = changes_view(&r, ChangesPage { offset: n, limit: Some(5), ..Default::default() });
        assert_eq!(p["tests"][0]["path"], format!("tests/area_{}/test_case_{n}.py", n % 40));
        let d = changes_view(&r, ChangesPage { detail: true, ..Default::default() });
        let size = serde_json::to_string(&d).unwrap().len();
        assert!(size <= DETAIL_BUDGET && size > BUDGET, "{size} bytes");
    }
}
