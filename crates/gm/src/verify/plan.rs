//! The plan: the tests the change reaches, the workflows a pull request with it starts and their
//! steps, with copies of one command merged.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use regex::Regex;
use serde_yaml_ng::Value as Y;

use super::expr::Ctx;
use super::filters;
use super::jobs::{Workflow, add_jobs, artifact_paths, mapping_vars, run_defaults, uses_of};
use super::matrix::os_here;
use super::triggers::started;
use super::{CARRIED, Cx, Options, Plan, Sel, Vars, step_key};

/// What `gm verify` would run for the change against `opts.base`.
pub fn plan(root: &Path, opts: &Options) -> anyhow::Result<Plan> {
    // They say what must not run here: with a mistake in them nobody knows what that is.
    let wrong = crate::config::problems_of(root, "verify");
    if !wrong.is_empty() {
        anyhow::bail!(
            "nothing was run, because the `verify` settings can't be used as written:\n  {}",
            wrong.join("\n  ")
        );
    }
    let idx = crate::index::CodeIndex::build(root)?;
    let req = crate::impact::Request {
        base: opts.base.as_deref(),
        configured_base: None,
        rev: None,
        depth: 2,
        sources_only: false,
        mentions: true,
        exact_base: false,
        tree_index: false,
    };
    let report = crate::impact::analyze(root, &idx, &req)?;
    let files = report.runnable_tests(root);
    let sel = Sel {
        all: opts.all,
        full: report.full_suite.clone(),
        nothing: files.is_empty() && report.full_suite.is_none() && report.uncovered.is_empty(),
        total: report.tests_total,
        crates: report
            .packages
            .iter()
            .filter(|p| p.kind == "cargo" && p.changed + p.impacted > 0)
            .filter_map(|p| p.name.clone())
            .collect(),
        files,
    };
    // The diff since a verified commit, for the test steps that passed there.
    let inc = match &opts.since {
        Some(x) => {
            // Against that commit itself: after a rebase it isn't an ancestor, and everything that
            // differs from it (the base's changes too) has to be reached by nothing a step tests.
            let r = crate::impact::analyze(
                root,
                &idx,
                &crate::impact::Request {
                    base: Some(&x.commit),
                    configured_base: None,
                    rev: None,
                    depth: 2,
                    sources_only: false,
                    mentions: true,
                    exact_base: true,
                    tree_index: false,
                },
            )?;
            let files = r.runnable_tests(root);
            Some(Sel {
                all: false,
                full: r.full_suite.clone(),
                nothing: files.is_empty() && r.full_suite.is_none() && r.uncovered.is_empty(),
                total: r.tests_total,
                crates: r
                    .packages
                    .iter()
                    .filter(|p| p.kind == "cargo" && p.changed + p.impacted > 0)
                    .filter_map(|p| p.name.clone())
                    .collect(),
                files,
            })
        }
        None => None,
    };
    let mut plan = Plan {
        since: opts.since.as_ref().map(|x| x.commit.clone()),
        base: report.base.base.clone(),
        base_sha: report.base.base_sha.clone(),
        base_reason: report.base.reason.clone(),
        changed: report.changed.iter().map(|c| c.path.clone()).collect(),
        selection: match (&sel.full, sel.all) {
            (_, true) => "every test (--all)".into(),
            (Some(why), _) => format!("the full suite: {why}"),
            (None, _) => format!("{} of {} test files", sel.files.len(), sel.total),
        },
        side_effects_allowed: opts.allow_side_effects,
        ..Default::default()
    };
    // No change: a pull request with nothing in it gives CI nothing to check, so nothing runs here.
    if plan.changed.is_empty() {
        return Ok(plan);
    }
    let mut wf: Vec<PathBuf> = std::fs::read_dir(root.join(".github/workflows"))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "yml" || e == "yaml"))
                .collect()
        })
        .unwrap_or_default();
    wf.sort();
    let changed = plan.changed.clone();
    // The branch pushed (a stand-in name without `/` when detached) and the branch it merges into.
    let branch = crate::git::read_command(root)
        .args(["symbolic-ref", "--quiet", "--short", "HEAD"])
        .stderr(Stdio::null())
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| "change".into());
    let base_name = plan
        .base
        .clone()
        .map(|b| b.rsplit('/').next().unwrap_or(&b).to_string())
        .filter(|b| !b.is_empty() && b.chars().any(|c| !c.is_ascii_hexdigit()))
        .unwrap_or_else(|| "main".into());
    // On the base branch itself, the change goes up from a branch of its own: a push to the
    // base doesn't happen, and neither do the workflows that only run on one.
    let branch = if branch == base_name { "change".to_string() } else { branch };
    let changes: Vec<filters::Change> = report.changed.iter().map(|c| (c.path.clone(), c.status.clone())).collect();
    let settings = super::settings(root);
    let effects = super::effects::Patterns::new(&settings.side_effects);
    let refs = Vars::from([
        ("github.head_ref".to_string(), branch.clone()),
        ("github.base_ref".to_string(), base_name.clone()),
        ("github.event.pull_request.head.ref".to_string(), branch.clone()),
        ("github.event.pull_request.base.ref".to_string(), base_name.clone()),
    ]);
    for path in wf {
        let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let doc: Y = match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_yaml_ng::from_str(&t).map_err(|e| e.to_string()))
        {
            Ok(d) => d,
            Err(e) => {
                plan.not_started.push((file, format!("can't read it: {e}")));
                continue;
            }
        };
        let on = doc.get("on").or_else(|| doc.as_mapping().and_then(|m| m.get(Y::Bool(true))));
        if let Err(why) = started(on, &changed, &branch, &base_name) {
            plan.not_started.push((file, why));
            continue;
        }
        plan.workflows.push(file.clone());
        let empty = Vars::new();
        let (wenv, _) =
            mapping_vars(doc.get("env"), &Ctx { matrix: &empty, env: &empty, inputs: &empty, root, known: &refs });
        let uploaded: Vec<String> = doc
            .get("jobs")
            .and_then(Y::as_mapping)
            .into_iter()
            .flat_map(|m| m.values())
            .flat_map(|j| j.get("steps").and_then(Y::as_sequence).cloned().unwrap_or_default())
            .filter(|st| {
                let u = uses_of(st);
                u.contains("upload-artifact") || u.contains("artifacts/save")
            })
            .flat_map(|st| artifact_paths(&st))
            .collect();
        let (jobs0, left0) = (plan.jobs, plan.jobs_left_out.len());
        let cx = Cx {
            root,
            file: file.clone(),
            sel: &sel,
            inc: inc.as_ref(),
            opts,
            changed: &changed,
            uploaded,
            changes: &changes,
            settings: &settings,
            effects: &effects,
        };
        let wf = Workflow {
            doc: &doc,
            inputs: &empty,
            env: &wenv,
            defaults: run_defaults(doc.get("defaults")),
            prefix: "",
            depth: 0,
            known: &refs,
        };
        add_jobs(&cx, &wf, &mut plan);
        // Every job's `if:` is false for a pull request: GitHub shows the run as skipped.
        let left = &plan.jobs_left_out[left0..];
        if plan.jobs == jobs0
            && !left.is_empty()
            && left.iter().all(|(_, w)| w.starts_with("its condition is false") || w.starts_with("runs only"))
        {
            plan.workflows.pop();
            plan.not_started.push((
                file,
                format!(
                    "no job's condition holds for a pull request ({})",
                    left.iter().map(|(j, _)| j.as_str()).collect::<Vec<_>>().join(", ")
                ),
            ));
        }
    }
    super::repo_checks::add(root, &changes, &mut plan);
    plan.carried = plan
        .steps
        .iter()
        .filter(|s| s.skip.as_deref().is_some_and(|w| w.starts_with(CARRIED)))
        .map(|s| step_key(&s.workflow, &s.job, &s.name))
        .collect();
    // The same command in the same place runs once; copies that differ only in a Python version
    // run on one that's installed here, the newest.
    let pythons = local_pythons();
    let mut groups: BTreeMap<(String, String, String, String), Vec<usize>> = BTreeMap::new();
    for (i, s) in plan.steps.iter().enumerate().filter(|(_, s)| s.skip.is_none()) {
        let env: Vec<String> = s.env.iter().map(|(a, b)| format!("{a}={b}")).collect();
        groups
            .entry((
                s.dir.clone(),
                s.shell.clone(),
                unversioned(s.command.as_deref().unwrap_or("")),
                unversioned(&env.join(" ")),
            ))
            .or_default()
            .push(i);
    }
    for idx in groups.into_values().filter(|g| g.len() > 1) {
        let score = |i: usize| -> (bool, bool, bool, Vec<u64>) {
            let s = &plan.steps[i];
            let text = format!(
                "{} {}",
                s.command.as_deref().unwrap_or(""),
                s.env.values().cloned().collect::<Vec<_>>().join(" ")
            );
            let v = py_versions(&text);
            (
                pythons.is_empty() || v.iter().all(|x| pythons.contains(x)),
                os_here(&s.job),
                !s.may_fail,
                v.iter().map(|x| x.1).collect(),
            )
        };
        let keep = *idx.iter().max_by_key(|&&i| (score(i), std::cmp::Reverse(i))).unwrap();
        let kept = plan.steps[keep].job.to_string();
        // It stands for the others: when one of them must pass, so must it.
        plan.steps[keep].may_fail = idx.iter().all(|&i| plan.steps[i].may_fail);
        for i in idx.into_iter().filter(|&i| i != keep) {
            plan.steps[i].skip = Some(format!("the same as in {kept}"));
        }
    }
    // PyPy, when it isn't here.
    let path = std::env::var_os("PATH").unwrap_or_default();
    if !std::env::split_paths(&path).any(|d| d.join("pypy3").is_file()) {
        for s in plan
            .steps
            .iter_mut()
            .filter(|s| s.skip.is_none() && s.command.as_deref().is_some_and(|c| c.contains("pypy")))
        {
            s.skip = Some("needs PyPy, not installed here".into());
        }
    }
    // A Python the command names that isn't installed here (when any `python3.N` is).
    if !pythons.is_empty() {
        for s in plan.steps.iter_mut().filter(|s| s.skip.is_none()) {
            let named: Vec<(u64, u64)> = PYNAMED
                .captures_iter(s.command.as_deref().unwrap_or(""))
                .filter_map(|c| Some((3, c.get(1)?.as_str().parse().ok()?)))
                .collect();
            if let Some(v) = named.iter().find(|v| !pythons.contains(v)) {
                s.skip = Some(format!("needs Python {}.{}, not installed here", v.0, v.1));
            }
        }
    }
    Ok(plan)
}

static PYVER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(py|python|cp)(3)\.?(\d{1,2})\b|\b(3)\.(\d{1,2})\b").unwrap());

static PYNAMED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:py|python)3\.?(\d{1,2})\b").unwrap());

/// Python versions named in a command or its environment: `py313`, `python3.12`, `3.11`.
pub(super) fn py_versions(s: &str) -> Vec<(u64, u64)> {
    PYVER
        .captures_iter(s)
        .filter_map(|c| match (c.get(2).or(c.get(4)), c.get(3).or(c.get(5))) {
            (Some(a), Some(b)) => Some((a.as_str().parse().ok()?, b.as_str().parse().ok()?)),
            _ => None,
        })
        .collect()
}

pub(super) fn unversioned(s: &str) -> String {
    PYVER.replace_all(s, "py3X").into_owned()
}

/// The Pythons on PATH: each `python3.N`, and what `python3` is.
fn local_pythons() -> Vec<(u64, u64)> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut out: Vec<(u64, u64)> = (6..=20)
        .filter(|n| std::env::split_paths(&path).any(|d| d.join(format!("python3.{n}")).is_file()))
        .map(|n| (3, n))
        .collect();
    if let Ok(o) = Command::new("python3")
        .args(["-c", "import sys; print(sys.version_info[1])"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        && let Ok(n) = String::from_utf8_lossy(&o.stdout).trim().parse::<u64>()
    {
        out.push((3, n));
    }
    out.sort();
    out.dedup();
    out
}
