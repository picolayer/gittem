//! Hub answers cut down for an agent: the design system's issues, the forge, in-flight conflicts,
//! dead code, comments, services, dependencies, a symbol's references, agent rules and secrets.

use serde_json::{Value, json};

/// Design issues, compact: per app, or only those involving `component` (by name or path).
pub(super) fn design_issues_view(ds: &Value, app: &str, component: &str) -> Value {
    let mut out = Vec::new();
    for a in ds["apps"].as_array().into_iter().flatten() {
        let root = a["root"].as_str().unwrap_or("");
        if !app.is_empty() && root != app {
            continue;
        }
        for i in a["issues"].as_array().into_iter().flatten() {
            let items = i["items"].as_array().cloned().unwrap_or_default();
            if !component.is_empty() {
                let hit = items.iter().any(|it| {
                    it["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(component))
                        || it["path"].as_str().is_some_and(|p| p.contains(component))
                });
                // A bypass names its wrapper in the detail, not among the items.
                let named = i["detail"].as_str().is_some_and(|d| {
                    d.split(|c: char| !c.is_alphanumeric()).any(|w| w.eq_ignore_ascii_case(component))
                });
                if !hit && !named {
                    continue;
                }
            }
            let rows: Vec<String> = items
                .iter()
                .take(10)
                .map(|it| {
                    let mut r =
                        format!("{}/{}", root, it["path"].as_str().unwrap_or("")).trim_start_matches('/').to_string();
                    if let Some(u) = it["used_by"].as_u64() {
                        r.push_str(&format!(" (used by {u})"));
                    }
                    if let Some(n) = it["note"].as_str() {
                        r.push_str(&format!(": {n}"));
                    }
                    r
                })
                .collect();
            out.push(json!({ "app": root, "kind": i["kind"], "severity": i["severity"], "title": i["title"], "recommendation": i["suggestion"], "count": i["count"], "where": rows }));
        }
    }
    Value::Array(out)
}

/// The forge view for an agent: compact rows, filtered by kind and text.
pub(super) fn forge_view(v: &Value, kind: &str, q: &str) -> Value {
    if v["repo"].is_null() || (v["error"].is_string() && v["open_pulls"].as_array().is_none_or(|a| a.is_empty())) {
        return json!({ "error": v["error"] });
    }
    let q = q.to_lowercase();
    let hit = |x: &Value| q.is_empty() || x.to_string().to_lowercase().contains(&q);
    let list = |k: &str, max: usize, f: &dyn Fn(&Value) -> Value| -> Vec<Value> {
        v[k].as_array().map(|a| a.iter().filter(|x| hit(x)).take(max).map(f).collect()).unwrap_or_default()
    };
    let pull = |p: &Value| json!({ "number": p["number"], "title": p["title"], "state": p["state"], "author": p["author"], "branch": p["branch"], "checks": p["checks"], "review": p["review"], "updated": p["updated_at"] });
    let run = |r: &Value| json!({ "workflow": r["workflow"], "title": r["title"], "branch": r["branch"], "status": r["status"], "conclusion": r["conclusion"], "sha": r["sha"], "url": r["url"] });
    let issue = |i: &Value| json!({ "number": i["number"], "title": i["title"], "labels": i["labels"], "assignees": i["assignees"], "updated": i["updated_at"] });
    let boards = || -> Vec<Value> {
        v["boards"].as_array().map(|a| a.iter().map(|b| json!({
            "title": b["title"], "url": b["url"], "open_items": b["items"],
            "columns": b["columns"].as_array().map(|cs| cs.iter().map(|c| json!({ "name": c["name"],
                "items": c["items"].as_array().map(|it| it.iter().filter(|x| hit(x)).take(25).map(|x| json!({ "title": x["title"], "number": x["number"], "kind": x["kind"] })).collect::<Vec<_>>()) })).collect::<Vec<_>>())
        })).collect()).unwrap_or_default()
    };
    let mut out = json!({ "repo": v["repo"]["web_url"] });
    if !v["error"].is_null() {
        out["warning"] = v["error"].clone();
    }
    match kind {
        "pulls" => {
            out["open_pulls_total"] = v["open_pulls_total"].clone();
            out["open_pulls"] = json!(list("open_pulls", 50, &pull));
            out["recent_pulls"] = json!(list("recent_pulls", 20, &pull));
        }
        "runs" => out["runs"] = json!(list("runs", 50, &run)),
        "issues" => {
            out["issues_total"] = v["issues_total"].clone();
            out["issues"] = json!(list("issues", 50, &issue));
        }
        "boards" => out["boards"] = json!(boards()),
        _ => {
            out["open_pulls_total"] = v["open_pulls_total"].clone();
            out["open_pulls"] = json!(list("open_pulls", 15, &pull));
            // Latest run of each workflow: what's green and what's red now.
            let mut seen = std::collections::HashSet::new();
            out["workflows"] = json!(
                v["runs"]
                    .as_array()
                    .map(|a| a.iter().filter(|r| seen.insert(r["workflow"].to_string())).map(run).collect::<Vec<_>>())
                    .unwrap_or_default()
            );
            out["issues_total"] = v["issues_total"].clone();
            out["issues"] = json!(list("issues", 15, &issue));
            out["boards"] = json!(
                v["boards"]
                    .as_array()
                    .map(|a| a
                        .iter()
                        .map(|b| json!({ "title": b["title"], "open_items": b["items"] }))
                        .collect::<Vec<_>>())
                    .unwrap_or_default()
            );
        }
    }
    out
}

pub(super) fn conflicts_view(r: &Value, with_paths: bool) -> Value {
    if r["pending"].as_bool() == Some(true) {
        return json!({ "pending": "gittem is still diffing in-flight work; try again in a few seconds" });
    }
    let labels: std::collections::HashMap<&str, &Value> = r["work"]
        .as_array()
        .map(|a| a.iter().filter_map(|w| Some((w["id"].as_str()?, w))).collect())
        .unwrap_or_default();
    let who = |id: &str| {
        labels.get(id).map(|w| json!({ "label": w["label"], "kind": w["kind"], "agent": w["agent"], "pr": w["pr"], "branch": w["branch"], "active": w["active"], "path": if w["kind"] == "worktree" { w["id"].clone() } else { Value::Null } })).unwrap_or(json!(id))
    };
    let mut out = json!({ "target": r["base"] });
    if let Some(you) = r.get("you") {
        let me = you["work"]["id"].as_str().unwrap_or("");
        let overlaps: Vec<Value> = you["overlaps"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|o| {
                        let other =
                            if o["a"] == me { o["b"].as_str().unwrap_or("") } else { o["a"].as_str().unwrap_or("") };
                        json!({ "with": who(other), "risk": o["risk"], "files": o["files"] })
                    })
                    .collect()
            })
            .unwrap_or_default();
        out["you"] = json!({
            "branch": you["work"]["branch"],
            "target": you["work"]["target"],
            "behind": you["work"]["behind"],
            "rebase_conflicts": you["work"]["base_conflicts"],
            "drops_changes_of_target": you["dropped"],
            "overlaps": overlaps,
            "breaks": r["breaks"].as_array().map(|a| a.iter().filter(|b| b["removes"] == me || b["user"] == me).take(10).map(|b| if b["removes"] == me {
                json!({ "you_remove": b["name"], "used_by": who(b["user"].as_str().unwrap_or("")), "at": b["used_at"] })
            } else {
                json!({ "you_use": b["name"], "removed_by": who(b["removes"].as_str().unwrap_or("")), "at": b["used_at"] })
            }).collect::<Vec<_>>()),
            "both_add": r["twins"].as_array().map(|a| a.iter().filter(|t| t["a"] == me || t["b"] == me).take(10).map(|t| {
                let (mine, other, theirs) = if t["a"] == me { (&t["a_at"], &t["b"], &t["b_at"]) } else { (&t["b_at"], &t["a"], &t["a_at"]) };
                json!({ "name": t["name"], "yours_at": mine, "with": who(other.as_str().unwrap_or("")), "theirs_at": theirs })
            }).collect::<Vec<_>>()),
            "migrations": r["migrations"].as_array().map(|a| a.iter().filter(|c| c["a"] == me || c["b"] == me).take(10).map(|c| {
                let (f, other) = if c["a"] == me { (&c["for_a"], &c["b"]) } else { (&c["for_b"], &c["a"]) };
                json!({ "yours": f["mine"], "theirs": f["theirs"], "in": other.as_str().map_or_else(|| c["target"].clone(), who), "same": f["kind"], "of": f["parent"], "fix_if_you_merge_second": f["fix"] })
            }).collect::<Vec<_>>()),
            "advice": if you["work"]["base_conflicts"].as_array().is_some_and(|a| !a.is_empty()) { "Your target changed the same lines: rebase onto it now, while the conflict is small." } else if r["migrations"].as_array().is_some_and(|a| a.iter().any(|c| c["a"] == me || c["b"] == me)) { "Another migration wants the place of yours: see `migrations`. Agree who merges first; the other makes its fix." } else if overlaps.iter().any(|o| o["risk"] == "high") { "Other work changes the same lines. Coordinate: land the smaller change first, or keep your edits out of those ranges." } else { "No line conflicts with other in-flight work." },
        });
    }
    if with_paths {
        out["paths"] = r["paths"].clone();
    } else {
        let high: Vec<Value> = r["overlaps"].as_array().map(|a| a.iter().filter(|o| o["risk"] == "high").take(15).map(|o| json!({ "a": who(o["a"].as_str().unwrap_or("")), "b": who(o["b"].as_str().unwrap_or("")), "files": o["files"].as_array().map(|f| f.iter().filter(|x| matches!(x["kind"].as_str(), Some("lines" | "added" | "whole"))).cloned().collect::<Vec<_>>()) })).collect()).unwrap_or_default();
        out["likely_conflicts"] = json!(high);
        out["breaks"] = json!(r["breaks"].as_array().map(|a| a.iter().take(15).map(|b| json!({ "removes": who(b["removes"].as_str().unwrap_or("")), "name": b["name"], "defined_in": b["defined_in"], "used_by": who(b["user"].as_str().unwrap_or("")), "at": b["used_at"] })).collect::<Vec<_>>()));
        out["both_add"] = json!(r["twins"].as_array().map(|a| a.iter().take(15).map(|t| json!({ "name": t["name"], "a": who(t["a"].as_str().unwrap_or("")), "a_at": t["a_at"], "b": who(t["b"].as_str().unwrap_or("")), "b_at": t["b_at"] })).collect::<Vec<_>>()));
        out["migrations"] = json!(r["migrations"].as_array().map(|a| a.iter().take(15).map(|c| json!({ "a": who(c["a"].as_str().unwrap_or("")), "a_at": c["for_a"]["mine"], "a_fix": c["for_a"]["fix"], "b": c["b"].as_str().map_or_else(|| c["target"].clone(), who), "b_at": c["for_a"]["theirs"], "b_fix": c["for_b"]["fix"], "same": c["for_a"]["kind"], "of": c["for_a"]["parent"] })).collect::<Vec<_>>()));
        // Said only where there are some: most repositories have none.
        if let Some(a) = r["regenerated"].as_array().filter(|a| !a.is_empty()) {
            let files: Vec<Value> =
                a.iter().take(10).map(|g| json!({ "path": g["path"], "generator": g["generator"] })).collect();
            out["regenerated_on_merge"] = json!(files);
        }
        out["hotspots"] = json!(r["hotspots"].as_array().map(|a| a.iter().take(10).map(|h| json!({ "path": h["path"], "pieces_of_work": h["work"].as_array().map(|w| w.len()), "kind": h["kind"], "advice": h["advice"] })).collect::<Vec<_>>()));
    }
    out
}

pub(super) fn dead_view(r: &Value, path: &str, kind: &str) -> Value {
    let keep = |it: &&Value| path.is_empty() || it["path"].as_str().is_some_and(|p| p.starts_with(path));
    let mut out = json!({ "symbols_total": r["symbols_total"], "symbol_lines": r["symbol_lines"], "files_total": r["files"].as_array().map(|a| a.len()), "file_lines": r["file_lines"] });
    if kind != "files" {
        out["symbols"] = json!(r["symbols"].as_array().map(|a| a.iter().filter(keep).take(80).map(|s| json!({ "name": s["name"], "kind": s["kind"], "path": s["path"], "line": s["line"], "lines": s["lines"], "confidence": s["confidence"] })).collect::<Vec<_>>()));
    }
    if kind != "symbols" {
        out["files"] =
            json!(r["files"].as_array().map(|a| a.iter().filter(keep).take(40).cloned().collect::<Vec<_>>()));
    }
    out
}

/// The comments analysis for an agent: totals, then up to 60 items per kind asked for.
pub(super) fn comments_view(r: &Value, kind: &str, path: &str, tests: bool, args: &Value) -> Value {
    let keep = |it: &Value| {
        (tests || it["test"].as_bool() != Some(true))
            && (path.is_empty() || it["path"].as_str().is_some_and(|p| p.starts_with(path)))
    };
    let list = |key: &str, fields: &[&str]| -> Value {
        let items: Vec<Value> = r[key]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|it| keep(it))
                    .map(|it| {
                        let mut o = serde_json::Map::new();
                        o.insert("at".into(), json!(format!("{}:{}", it["path"].as_str().unwrap_or(""), it["line"])));
                        for f in fields {
                            if !it[*f].is_null() && it[*f] != json!([]) {
                                o.insert((*f).into(), it[*f].clone());
                            }
                        }
                        Value::Object(o)
                    })
                    .collect()
            })
            .unwrap_or_default();
        json!(items)
    };
    let t = if tests { r.clone() } else { r["without_tests"].clone() };
    let mut out = json!({
        "totals": {
            "comment_lines_per_100_code": t["comment_lines"].as_f64().zip(t["code_lines"].as_f64()).map(|(a, b)| if b > 0.0 { (a / b * 1000.0).round() / 10.0 } else { 0.0 }),
            "public_documented": format!("{}/{}", r["documented"], r["public"]),
            "markers": r["marker_counts"],
            "placeholders": t["placeholders"],
            "commented_out_blocks": if tests { r["commented_out_total"].clone() } else { t["commented_out"].clone() },
            "suppressions": r["suppression_counts"].as_array().map(|a| a.iter().map(|k| {
                let mut o = json!({"kind": k["kind"], "count": k["count"], "top_rules": k["rules"]});
                if k["inert"].as_u64().unwrap_or(0) > 0 {
                    o["inert"] = k["inert"].clone();
                }
                o
            }).collect::<Vec<_>>()),
            "stale_refs": t["stale_refs"],
        },
    });
    if !path.is_empty() {
        out["totals"]["path"] = json!(path);
        out["totals"]["files"] = if tests { r["files"].clone() } else { t["files"].clone() };
    }
    if r["checkers"].as_array().is_some_and(|c| !c.is_empty()) {
        out["suppressions_judged_by"] = r["checkers"].clone();
    }
    let inert = r["suppressions_inert"].as_u64().unwrap_or(0);
    if inert > 0 {
        let outside = t["suppressions_inert"].as_u64().unwrap_or(0);
        out["hint"] = json!(format!(
            "{inert} suppression comments ({outside} outside tests) do nothing under the project's own checkers (`inert` says why): fix or remove them. kind: suppressions lists them first."
        ));
    }
    let kinds: Vec<&str> = if kind.is_empty() { vec!["placeholders", "markers"] } else { vec![kind] };
    // Each list gets its share of the answer's budget; `offset`, `limit` and `detail` page them.
    let share = super::budget::BUDGET / kinds.len();
    for k in kinds.iter().copied() {
        let v = match k {
            "markers" => list("markers", &["kind", "text", "owner", "issue"]),
            "placeholders" => list("placeholders", &["text"]),
            "commented_out" => list("commented_out", &["lines", "preview"]),
            "suppressions" => list("suppressions", &["kind", "rules", "inert"]),
            "stale" => list("stale_refs", &["text"]),
            "undocumented" => list("undocumented", &["name", "kind", "used_by"]),
            _ => continue,
        };
        let items = v.as_array().cloned().unwrap_or_default();
        let (shown, page) = super::budget::page(items, args, 500, share, &k.replace('_', " "));
        out[k] = json!(shown);
        out[format!("{k}_page")] = page;
    }
    out
}

/// The system map for an agent: one unit with its callers and callees, or all units with lambdas
/// grouped per folder (a fleet of 200 handlers is one line, not 200).
pub(super) fn services_view(t: &Value, unit: &str) -> Value {
    let units = t["units"].as_array().cloned().unwrap_or_default();
    let links = t["links"].as_array().cloned().unwrap_or_default();
    let name_of = |id: &Value| units.iter().find(|u| u["id"] == *id).map(|u| u["name"].clone()).unwrap_or(id.clone());
    let row = |u: &Value| {
        let mut r = json!({ "name": u["name"], "kind": u["kind"], "root": u["root"] });
        for k in ["runtime", "trigger"] {
            if !u[k].is_null() {
                r[k] = u[k].clone();
            }
        }
        if u["deploy"].as_array().is_some_and(|d| !d.is_empty()) {
            r["deploy"] = u["deploy"].clone();
        }
        if u["provides"].as_u64().unwrap_or(0) > 0 {
            r["provides_apis"] = u["provides"].clone();
        }
        r
    };
    let edge = |l: &Value, other: &Value| json!({ "unit": name_of(other), "kind": l["kind"], "count": l["count"], "via": l["via"] });
    if !unit.is_empty() {
        let lc = unit.to_lowercase();
        let Some(u) = units
            .iter()
            .find(|u| u["name"].as_str().is_some_and(|n| n.to_lowercase() == lc) || u["id"].as_str() == Some(unit))
        else {
            return json!({ "error": format!("no unit named {unit}"), "units": units.iter().filter(|u| u["kind"] != "lambda").map(|u| u["name"].clone()).collect::<Vec<_>>() });
        };
        let calls: Vec<Value> = links.iter().filter(|l| l["from"] == u["id"]).map(|l| edge(l, &l["to"])).collect();
        let callers: Vec<Value> = links.iter().filter(|l| l["to"] == u["id"]).map(|l| edge(l, &l["from"])).collect();
        let lambda_callers =
            callers.iter().filter(|c| units.iter().any(|x| x["name"] == c["unit"] && x["kind"] == "lambda")).count();
        let mut r = row(u);
        r["calls"] = json!(calls);
        r["called_by"] = json!(callers.into_iter().take(40).collect::<Vec<_>>());
        if lambda_callers > 0 {
            r["called_by_lambdas"] = json!(lambda_callers);
        }
        return r;
    }
    let mut fleets: std::collections::BTreeMap<String, (usize, std::collections::BTreeMap<String, usize>)> =
        Default::default();
    let mut rows = Vec::new();
    for u in &units {
        if u["kind"] == "lambda" {
            let f = fleets.entry(u["group"].as_str().unwrap_or("").to_string()).or_default();
            f.0 += 1;
            *f.1.entry(
                u["trigger"].as_str().map(|t| t.split(' ').next().unwrap_or(t)).unwrap_or("unknown").to_string(),
            )
            .or_default() += 1;
        } else {
            rows.push(row(u));
        }
    }
    let non_lambda: Vec<Value> = links
        .iter()
        .filter(|l| !units.iter().any(|u| u["id"] == l["from"] && u["kind"] == "lambda"))
        .map(
            |l| json!({ "from": name_of(&l["from"]), "to": name_of(&l["to"]), "kind": l["kind"], "count": l["count"] }),
        )
        .collect();
    let mut lambda_targets: std::collections::BTreeMap<String, usize> = Default::default();
    for l in links.iter().filter(|l| units.iter().any(|u| u["id"] == l["from"] && u["kind"] == "lambda")) {
        *lambda_targets.entry(name_of(&l["to"]).as_str().unwrap_or("").to_string()).or_default() += 1;
    }
    json!({
        "units": rows,
        "lambda_fleets": fleets.into_iter().map(|(dir, (n, triggers))| json!({ "folder": dir, "lambdas": n, "triggers": triggers })).collect::<Vec<_>>(),
        "links": non_lambda,
        "lambdas_calling": lambda_targets,
        "hint": "Pass unit for one unit's callers and callees.",
    })
}

/// Where a package is pinned and what each pin exposes (runtime, dev, prototype), and who requires it.
fn pins(inv: &Value, c: &Value) -> (Value, Value) {
    let prototype = |l: &str| {
        inv["lockfiles"].as_array().into_iter().flatten().any(|x| x["path"] == l && x["prototype"] == true)
            || c["prototype_in"].as_array().into_iter().flatten().any(|x| x == l)
    };
    let dev_in: Vec<&str> = c["dev_in"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
    let pinned: Vec<Value> = c["lockfiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l.as_str())
        .map(|l| {
            let used = if prototype(l) {
                "prototype"
            } else if c["dev"] == true || dev_in.contains(&l) {
                "dev"
            } else {
                "runtime"
            };
            json!({ "lockfile": l, "used_as": used })
        })
        .collect();
    let by: Vec<Value> = c["required_by"]
        .as_array()
        .into_iter()
        .flatten()
        .take(5)
        .map(|x| if x == "(project)" { json!("(the lockfile's own package)") } else { x.clone() })
        .collect();
    (json!(pinned), json!(by))
}

/// Runtime pins first, then dev, then prototypes; worst severity first within each.
fn exposure_rank(c: &Value) -> (u8, u8) {
    let used = match c["used_as"].as_str() {
        Some("runtime") => 0,
        Some("dev") => 1,
        _ => 2,
    };
    let worst = c["vulns"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| match v["severity"].as_str() {
            Some("critical") => 0,
            Some("high") => 1,
            Some("moderate" | "medium") => 2,
            _ => 3,
        })
        .min()
        .unwrap_or(3);
    (used, worst)
}

/// Dependencies for an agent: compact rows, only what the question needs.
pub(super) fn deps_view(inv: &Value, name: &str, filter: &str) -> Value {
    let mut comps = inv["components"].as_array().cloned().unwrap_or_default();
    let row = |c: &Value| {
        let mut r = json!({ "name": c["name"], "version": c["version"], "ecosystem": c["ecosystem"], "license": c["license"], "direct": c["direct"] });
        if c["dev"] == true {
            r["dev"] = json!(true);
        }
        for k in ["latest", "published_at", "deprecated"] {
            if !c[k].is_null() {
                r[k] = c[k].clone();
            }
        }
        // Without this, no `vulns` would read as "none known".
        if c["advisories_checked"] == false && c["public"] == true {
            r["vulns"] = json!("not looked up");
        }
        if let Some(v) = c["vulns"].as_array() {
            r["vulns"] = json!(v.iter().map(|x| json!({ "id": x["id"], "severity": x["severity"], "fixed": x["fixed"], "summary": x["summary"] })).collect::<Vec<_>>());
            let (pinned, by) = pins(inv, c);
            r["used_as"] = c["used_as"].clone();
            r["pinned_in"] = pinned;
            r["required_by"] = by;
        }
        r
    };
    let enrichment = &inv["enrichment"]["status"];
    if !name.is_empty() {
        let n = name.to_ascii_lowercase();
        let hits: Vec<Value> = comps
            .iter()
            .filter(|c| c["name"].as_str().is_some_and(|x| x.to_ascii_lowercase() == n))
            .map(|c| {
                let mut r = row(c);
                r["required_by"] =
                    json!(c["required_by"].as_array().map(|a| a.iter().take(10).cloned().collect::<Vec<_>>()));
                r["lockfiles"] = c["lockfiles"].clone();
                r["license_class"] = c["license_class"].clone();
                r
            })
            .collect();
        let findings: Vec<&Value> = inv["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|f| f["name"].as_str().is_some_and(|x| x.to_ascii_lowercase() == n))
            .collect();
        if hits.is_empty() {
            return json!({ "found": false, "name": name, "note": "not pinned by any lockfile in this project", "project_license": inv["project"]["spdx"] });
        }
        return json!({ "found": true, "versions": hits, "findings": findings, "project_license": inv["project"]["spdx"], "registry_lookup": enrichment });
    }
    if filter.is_empty() || filter == "vulnerable" {
        comps.sort_by_key(exposure_rank);
    }
    let pick: Box<dyn Fn(&Value) -> bool> = match filter {
        "vulnerable" => Box::new(|c| c["vulns"].as_array().is_some_and(|v| !v.is_empty())),
        "outdated" => Box::new(|c| !c["latest"].is_null() && c["latest"] != c["version"]),
        "deprecated" => Box::new(|c| !c["deprecated"].is_null()),
        "direct" => Box::new(|c| c["direct"] == true),
        _ => Box::new(|_| false),
    };
    let mut out = json!({ "summary": inv["summary"], "project_license": inv["project"]["spdx"], "distribution": inv["distribution"], "registry_lookup": enrichment });
    if filter == "license" {
        out["findings"] = json!(
            inv["findings"].as_array().map(|a| a
                .iter()
                .filter(|f| f["severity"] != "info")
                .take(100)
                .cloned()
                .collect::<Vec<_>>())
        );
        return out;
    }
    if filter.is_empty() {
        out["license_errors"] = json!(
            inv["findings"].as_array().map(|a| a
                .iter()
                .filter(|f| f["severity"] == "error")
                .take(20)
                .cloned()
                .collect::<Vec<_>>())
        );
        out["vulnerable"] = json!(
            comps
                .iter()
                .filter(|c| c["vulns"].as_array().is_some_and(|v| !v.is_empty()))
                .take(20)
                .map(row)
                .collect::<Vec<_>>()
        );
        return out;
    }
    let rows: Vec<Value> = comps.iter().filter(|c| pick(c)).map(row).collect();
    out["total"] = json!(rows.len());
    out["packages"] = json!(rows.into_iter().take(150).collect::<Vec<_>>());
    out
}

pub(super) fn brief_symbol(x: &Value) -> Value {
    let mut b = json!({
        "id": x["id"],
        "kind": x["kind"],
        "at": format!("{}:{}", x["path"].as_str().unwrap_or(""), x["line"]),
    });
    if let Some(c) = x["container"].as_str() {
        b["in"] = json!(c);
    }
    b
}

/// Symbol detail for an agent: references grouped by file (a few lines each) with totals,
/// instead of one object per reference.
pub(super) fn symbol_view(d: &Value, max_files: usize) -> Value {
    const LINES_PER_FILE: usize = 6;
    let sym = &d["symbol"];
    let refs = d["references"].as_array().cloned().unwrap_or_default();
    let mut by_file: Vec<(String, Vec<u64>, String)> = Vec::new();
    for r in &refs {
        let path = r["path"].as_str().unwrap_or("").to_string();
        let line = r["line"].as_u64().unwrap_or(0);
        match by_file.iter_mut().find(|(p, _, _)| *p == path) {
            Some((_, lines, _)) => lines.push(line),
            None => {
                let mut snip = r["snippet"].as_str().unwrap_or("").to_string();
                if snip.len() > 160 {
                    let mut cut = 157;
                    while !snip.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    snip.truncate(cut);
                    snip.push('…');
                }
                by_file.push((path, vec![line], snip));
            }
        }
    }
    let impacted: Vec<String> = d["impacted_files"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let shown: Vec<Value> = by_file
        .iter()
        .take(max_files)
        .map(|(p, lines, first)| {
            let mut o =
                json!({ "path": p, "lines": lines.iter().take(LINES_PER_FILE).collect::<Vec<_>>(), "first": first });
            if lines.len() > LINES_PER_FILE {
                o["more_lines"] = json!(lines.len() - LINES_PER_FILE);
            }
            o
        })
        .collect();
    let shown_paths: std::collections::HashSet<&str> =
        by_file.iter().take(max_files).map(|(p, _, _)| p.as_str()).collect();
    let rest: Vec<&String> = impacted.iter().filter(|p| !shown_paths.contains(p.as_str())).collect();
    let mut out = json!({
        "symbol": {
            "id": sym["id"], "name": sym["name"], "kind": sym["kind"], "container": sym["container"],
            "path": sym["path"], "line": sym["line"], "end_line": sym["end_line"]
        },
        "references": {
            "total": d["total_references"].as_u64().unwrap_or(refs.len() as u64),
            "files": impacted.len() + usize::from(refs.iter().any(|r| r["path"] == sym["path"])),
            "by_file": shown,
        },
        "impacted_files": impacted.len(),
        "matching": "by name: every use of this identifier counts, including same-named symbols elsewhere",
    });
    // Its uses under another language's spelling, and by its route.
    let places = |uses: &Value| -> Vec<String> {
        let all = uses.as_array().into_iter().flatten().take(max_files);
        all.map(|u| format!("{}:{}", u["path"].as_str().unwrap_or(""), u["line"])).collect()
    };
    let e = &d["elsewhere"];
    if let Some(name) = e["spelled"]["name"].as_str() {
        let uses = &e["spelled"]["uses"];
        out["other_languages"] =
            json!({ "name": name, "total": uses.as_array().map_or(0, Vec::len), "at": places(uses) });
    }
    if let Some(routes) = e["routes"].as_array() {
        let view = |r: &Value| json!({ "route": r["route"], "total": r["uses"].as_array().map_or(0, Vec::len), "at": places(&r["uses"]) });
        out["routes"] = routes.iter().map(view).collect();
    }
    if let Some(f) = e["framework"].as_str() {
        out["framework"] = json!(format!("`{f}` may hand it to a framework, which calls it without naming it"));
    }
    if !rest.is_empty() {
        out["references"]["other_files"] = json!(rest.iter().take(30).collect::<Vec<_>>());
        if rest.len() > 30 {
            out["references"]["other_files_not_listed"] = json!(rest.len() - 30);
        }
    }
    out
}

/// Compact the rules report for an agent: unified rules by scope, then findings.
pub(super) fn agent_rules_view(report: &Value, agent: &str, args: &Value) -> Value {
    use super::budget;
    let empty = vec![];
    let rules: Vec<Value> = report["unified"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|r| agent.is_empty() || r["agents"].as_array().map(|a| a.iter().any(|x| x == agent)).unwrap_or(false))
        .map(|r| {
            let sources: Vec<String> = r["sources"]
                .as_array()
                .unwrap_or(&empty)
                .iter()
                .map(|s| format!("{}:{}", s["path"].as_str().unwrap_or(""), s["line"]))
                .collect();
            json!({ "rule": r["text"], "scope": r["scope"], "from": sources, "missing_for": r["missing_for"], "enforced_by": r["enforced_by"] })
        })
        .collect();
    let findings: Vec<Value> = report["findings"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|f| f["severity"] == "warning")
        .map(|f| json!({ "kind": f["kind"], "title": f["title"], "rules": f["rules"].as_array().map(|r| r.iter().map(|x| x["text"].clone()).collect::<Vec<_>>()) }))
        .collect();
    let files: Vec<Value> = report["files"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|f| agent.is_empty() || f["agents"].as_array().map(|a| a.iter().any(|x| x == agent)).unwrap_or(false))
        .map(|f| json!({ "path": f["path"], "agents": f["agents"], "rules": f["rules"].as_array().map(|r| r.len()) }))
        .collect();
    let checks = &report["checks"];
    let enforced: Vec<Value> = checks["defs"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|c| c["enabled"] != false)
        .map(|c| json!({ "id": c["id"], "rule": c["description"], "kind": c["kind"], "severity": c["severity"], "paths": c["paths"] }))
        .collect();
    let note = if checks["found"] == true {
        "These rules are machine-checked on every change: call check_changes before finishing and fix all `error` violations."
    } else {
        "This project has no gittem.toml, so no rule is machine-checked."
    };
    let mut missing: std::collections::BTreeMap<String, usize> = Default::default();
    for r in &rules {
        for a in r["missing_for"].as_array().into_iter().flatten().filter_map(|a| a.as_str()) {
            *missing.entry(a.to_string()).or_default() += 1;
        }
    }
    let summary = json!({
        "files": files.len(),
        "rules": rules.len(),
        "rules_by_scope": budget::counts(&rules, "scope"),
        "rules_missing_for": missing,
        "inconsistencies": findings.len(),
        "inconsistencies_by_kind": budget::counts(&findings, "kind"),
        "enforced_checks": enforced.len(),
    });
    if budget::detail(args) {
        return json!({
            "project": report["project"], "summary": summary, "files": files, "rules": rules,
            "inconsistencies": findings, "enforced_checks": enforced, "enforced_note": note,
        });
    }
    // A page of the rules; a few of the files and inconsistencies (each with its first rules).
    let (rules, page) = budget::page(rules, args, 200, budget::BUDGET / 2, "rules");
    let files_shown: Vec<Value> = files.iter().take(10).cloned().collect();
    let findings_shown: Vec<Value> = findings
        .iter()
        .take(5)
        .map(|f| json!({ "kind": f["kind"], "title": f["title"], "rules": budget::first(&f["rules"], 1) }))
        .collect();
    let mut out = json!({
        "project": report["project"],
        "summary": summary,
        "rules": rules,
        "rules_page": page,
        "files": files_shown,
        "inconsistencies": findings_shown,
        "enforced_checks": budget::first(&json!(enforced), 20),
        "enforced_note": note,
    });
    if files.len() > 10 || findings.len() > 5 || enforced.len() > 20 {
        out["left_out"] = json!(format!(
            "{} more instruction files, {} more inconsistencies and {} more checks; detail: true lists everything",
            files.len().saturating_sub(10),
            findings.len().saturating_sub(5),
            enforced.len().saturating_sub(20)
        ));
    }
    out
}

/// What an agent may use, by name.
pub(super) fn secrets_view(root: &std::path::Path) -> String {
    use crate::secrets as s;
    let (p, from) = match s::load_policy(root, true) {
        Ok(x) => x,
        Err(e) => return format!("No secrets for agents here: {e}"),
    };
    let mut out = format!(
        "Policy: {}. Use them with: gm run [--stage <stage>] -- <command> (values are never shown; output shows [secret:NAME]).\n",
        match from {
            s::PolicyFrom::Reviewed(r) => format!("reviewed, on {r}"),
            s::PolicyFrom::Trusted => "trusted by a person".into(),
            s::PolicyFrom::Working => "working copy".into(),
        }
    );
    if !p.agents.commands.is_empty() {
        out.push_str(&format!("Only these commands may run with secrets: {}\n", p.agents.commands.join(", ")));
    }
    let stages = if p.stages.is_empty() { vec![p.default_stage()] } else { p.stages.clone() };
    for st in stages {
        let allowed = if p.agents.stages.is_empty() { st == p.default_stage() } else { p.agents.stages.contains(&st) };
        if !allowed {
            out.push_str(&format!("\n{st}: not for agents.\n"));
            continue;
        }
        match s::read_meta(root, &st) {
            None => out.push_str(&format!(
                "\n{st}{}: not synced on this machine; a person runs gm secrets sync --stage {st} (or gm up).\n",
                if st == p.default_stage() { " (default)" } else { "" }
            )),
            Some(m) => {
                let (ok, withheld): (Vec<&String>, Vec<&String>) = m.names.keys().partition(|n| !p.withheld(n));
                out.push_str(&format!(
                    "\n{st}{}: {} names: {}\n",
                    if st == p.default_stage() { " (default)" } else { "" },
                    ok.len(),
                    ok.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                ));
                // Plain values from the policy come as they are.
                let secret: Vec<&String> = ok.iter().filter(|n| m.names[**n].is_secret()).copied().collect();
                for n in secret.iter().filter(|n| !p.proxied(n).is_empty()) {
                    out.push_str(&format!(
                        "  {n} is a placeholder in your command: gm puts the value into HTTPS requests to {} only\n",
                        p.proxy_hosts(n).join(", ")
                    ));
                }
                let ask: Vec<&str> = secret.iter().filter(|n| p.approval(n).is_some()).map(|n| n.as_str()).collect();
                if !ask.is_empty() {
                    out.push_str(&format!(
                        "  a person approves first: {}. Only when a command needs one: gm run --ask <NAME> -- <command>; it waits for the answer\n",
                        ask.join(", ")
                    ));
                }
                for n in secret.iter().filter(|n| p.is_database(n)) {
                    out.push_str(&format!(
                        "  {n}: gm logs in to this database for your command. Read host, port and password from the environment; the password is a placeholder that only works there\n"
                    ));
                }
                if !withheld.is_empty() {
                    out.push_str(&format!(
                        "  withheld from agents: {}\n",
                        withheld.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                    ));
                }
            }
        }
    }
    if !p.apps.is_empty() {
        out.push_str(&format!(
            "\nInside {} a command gets that app's own set.\n",
            p.apps.iter().map(|a| a.path.clone()).collect::<Vec<_>>().join(", ")
        ));
    }
    out
}
