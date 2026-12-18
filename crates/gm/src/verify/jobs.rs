//! A workflow's jobs and their steps, as steps of the plan: names, environments, working
//! directories, local composite actions and called workflows, and why a step doesn't run here.

use serde_yaml_ng::Value as Y;

use super::classify::{action, classify, compound, localize};
use super::expr::{Ctx, condition, runner_os, scalar, subst};
use super::matrix::combos;
use super::narrow::narrow;
use super::triggers::strings;
use super::{CARRIED, Cx, Plan, Step, Vars, step_key};

pub(super) fn mapping_vars(v: Option<&Y>, c: &Ctx) -> (Vars, Option<String>) {
    let mut out = Vars::new();
    let mut missing = None;
    if let Some(m) = v.and_then(Y::as_mapping) {
        for (k, v) in m {
            let (Some(k), Some(v)) = (scalar(k), scalar(v)) else { continue };
            match subst(&v, c) {
                Ok(v) => {
                    out.insert(k, v);
                }
                Err(e) => {
                    missing.get_or_insert(e);
                }
            }
        }
    }
    (out, missing)
}

pub(super) fn run_defaults(v: Option<&Y>) -> (Option<String>, Option<String>) {
    let r = v.and_then(|d| d.get("run"));
    (r.and_then(|r| r.get("working-directory")).and_then(scalar), r.and_then(|r| r.get("shell")).and_then(scalar))
}

fn norm_dir(d: &str) -> String {
    let d = d.trim().trim_start_matches("./").trim_end_matches('/');
    if d == "." { String::new() } else { d.to_string() }
}

struct JobCx<'a> {
    workflow: &'a str,
    job: String,
    job_id: String,
    env: Vars,
    inputs: Vars,
    matrix: Vars,
    dir: Option<String>,
    shell: Option<String>,
    /// Paths another job's upload lands on, when this job downloads one.
    artifacts: Vec<String>,
}

/// Why a step whose `${{ e }}` can't be known here doesn't run.
fn unknowable(e: &str) -> String {
    if e.contains("secrets.") && !e.contains("GITHUB_TOKEN") {
        format!("needs a secret (${{{{ {e} }}}})")
    } else {
        format!("needs CI to fill in ${{{{ {e} }}}}")
    }
}

/// The paths an artifact step names: `with.path` or `with.directory`, one per line.
pub(super) fn artifact_paths(st: &Y) -> Vec<String> {
    let with = st.get("with");
    ["path", "directory"]
        .iter()
        .filter_map(|k| with.and_then(|w| w.get(*k)).and_then(scalar))
        .flat_map(|v| {
            v.lines().map(|l| l.trim().trim_start_matches("./").trim_end_matches('/').to_string()).collect::<Vec<_>>()
        })
        .filter(|p| !p.is_empty() && p != "." && !p.starts_with('!') && !p.contains("${{"))
        .collect()
}

pub(super) fn uses_of(st: &Y) -> String {
    st.get("uses").and_then(scalar).unwrap_or_default().to_lowercase()
}

fn add_step(cx: &Cx, j: &JobCx, st: &Y, prefix: &str, depth: usize, plan: &mut Plan) {
    let ctx = Ctx { matrix: &j.matrix, env: &j.env, inputs: &j.inputs, root: cx.root };
    let raw_name = st.get("name").and_then(scalar).map(|n| subst(&n, &ctx).unwrap_or(n));
    let uses = st.get("uses").and_then(scalar);
    let run = st.get("run").and_then(scalar);
    let label = raw_name.clone().unwrap_or_else(|| {
        run.as_deref()
            .map(|r| r.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().chars().take(70).collect())
            .or_else(|| uses.clone())
            .unwrap_or_default()
    });
    let mut s = Step {
        workflow: j.workflow.to_string(),
        job: j.job.clone(),
        job_id: j.job_id.clone(),
        matrix: j.matrix.clone(),
        name: format!("{prefix}{label}"),
        kind: "run",
        command: None,
        dir: String::new(),
        skip: None,
        note: None,
        may_fail: st.get("continue-on-error").and_then(scalar).is_some_and(|v| v == "true"),
        env: j.env.clone(),
        shell: "bash".into(),
    };
    let (env, missing) = mapping_vars(st.get("env"), &ctx);
    s.env.extend(env);
    let step_ctx = Ctx { matrix: &j.matrix, env: &s.env, inputs: &j.inputs, root: cx.root };
    if let Some(why) = st.get("if").and_then(|c| condition(c, &step_ctx)) {
        s.skip = Some(why);
    }
    let dir = st.get("working-directory").and_then(scalar).or_else(|| j.dir.clone()).unwrap_or_default();
    s.dir = norm_dir(&subst(&dir, &step_ctx).unwrap_or(dir));
    s.shell = st.get("shell").and_then(scalar).or_else(|| j.shell.clone()).unwrap_or_else(|| "bash".into());
    if let Some(uses) = uses {
        // A local composite action: its steps, with its inputs.
        if let (Some(local), 0) = (uses.strip_prefix("./"), depth) {
            let dir = cx.root.join(local);
            let doc = ["action.yml", "action.yaml"]
                .iter()
                .find_map(|f| std::fs::read_to_string(dir.join(f)).ok())
                .and_then(|t| serde_yaml_ng::from_str::<Y>(&t).ok());
            if let Some(doc) = doc
                .filter(|d| d.get("runs").and_then(|r| r.get("using")).and_then(scalar).as_deref() == Some("composite"))
            {
                let mut inputs = Vars::new();
                if let Some(m) = doc.get("inputs").and_then(Y::as_mapping) {
                    for (k, v) in m {
                        if let (Some(k), Some(d)) = (scalar(k), v.get("default").and_then(scalar)) {
                            inputs.insert(k, d);
                        }
                    }
                }
                let (with, _) = mapping_vars(st.get("with"), &step_ctx);
                inputs.extend(with);
                let sub = JobCx {
                    workflow: j.workflow,
                    job: j.job.clone(),
                    job_id: j.job_id.clone(),
                    env: s.env.clone(),
                    inputs,
                    matrix: j.matrix.clone(),
                    dir: j.dir.clone(),
                    shell: j.shell.clone(),
                    artifacts: j.artifacts.clone(),
                };
                let skip_all = s.skip.clone();
                for st2 in doc.get("runs").and_then(|r| r.get("steps")).and_then(Y::as_sequence).into_iter().flatten() {
                    let before = plan.steps.len();
                    add_step(cx, &sub, st2, &format!("{label} › "), depth + 1, plan);
                    if let Some(why) = &skip_all {
                        for x in &mut plan.steps[before..] {
                            x.skip.get_or_insert_with(|| why.clone());
                        }
                    }
                }
                return;
            }
        }
        let (kind, command, why) = action(&uses, st.get("with").and_then(Y::as_mapping), &step_ctx, cx.changed);
        s.kind = kind;
        s.command = command;
        if s.command.is_none() {
            s.skip.get_or_insert(why);
        }
    } else if let Some(run) = run {
        let script = match subst(&run, &step_ctx) {
            Ok(x) => x,
            Err(e) => {
                s.skip.get_or_insert(unknowable(&e));
                run.clone()
            }
        };
        let (kind, script, dropped) = classify(&localize(&script), cx.opts.setup);
        s.kind = kind;
        s.command = Some(script.clone());
        match kind {
            "setup" if !cx.opts.setup => {
                s.skip.get_or_insert_with(|| "sets up the runner (--setup runs it)".into());
            }
            "ci" => {
                s.skip.get_or_insert_with(|| {
                    "needs CI (it publishes, uploads, uses containers or the CI's own variables)".into()
                });
            }
            _ => {}
        }
        if !dropped.is_empty() {
            if compound(&script) && !cx.opts.setup {
                s.skip.get_or_insert_with(|| format!("installs as it runs ({}); --setup runs it", dropped.join("; ")));
            } else if !cx.opts.setup {
                s.note = Some(format!("without {}", dropped.join("; ")));
            }
        }
        if kind == "test" && s.skip.is_none() {
            // A step that passed in the verified result this builds on runs only what changed since.
            let since = cx.opts.since.as_ref().filter(|x| x.passed.contains(&step_key(&s.workflow, &s.job, &s.name)));
            let (sel, short) = match (since, cx.inc) {
                (Some(x), Some(inc)) => (inc, Some(x.commit[..12.min(x.commit.len())].to_string())),
                _ => (cx.sel, None),
            };
            match narrow(&script, &s.dir, cx.root, sel).map(|(n, note)| {
                (
                    n,
                    match &short {
                        Some(c) => {
                            Some(format!("since the verified {c}: {}", note.unwrap_or_else(|| "as written".into())))
                        }
                        None => note,
                    },
                )
            }) {
                Err(_) if short.is_some() => {
                    s.skip =
                        Some(format!("{CARRIED} {}, and nothing it tests changed since", short.unwrap_or_default()));
                }
                Ok((n, note)) => {
                    s.command = Some(n);
                    if let Some(note) = note {
                        s.note = Some(match s.note.take() {
                            Some(prev) => format!("{note}; {prev}"),
                            None => note,
                        });
                    }
                }
                Err(why) => s.skip = Some(why),
            }
        }
    } else {
        return;
    }
    if let Some(e) = missing {
        // A secret the step is given, other than the token every run has, is one it uses.
        let token = e.contains("GITHUB_TOKEN") || e.contains("github.token");
        if (e.contains("secrets.") && !token) || s.command.as_deref().is_some_and(|c| c.contains('$')) {
            s.skip.get_or_insert(unknowable(&e));
        }
    }
    if let Some(p) = j.artifacts.iter().find(|p| s.command.as_deref().is_some_and(|c| c.contains(p.as_str()))) {
        s.skip.get_or_insert(format!("uses another job's upload ({p})"));
    }
    let names = format!("{} {}", j.job, label).to_lowercase();
    if matches!(s.kind, "run" | "build") && (names.contains("publish") || names.contains("deploy")) {
        s.kind = "ci";
        s.skip.get_or_insert_with(|| "publishes or deploys".into());
    }
    if matches!(s.shell.as_str(), "pwsh" | "powershell" | "cmd") && runner_os() != "Windows" {
        s.skip.get_or_insert_with(|| format!("a {} step", s.shell));
    }
    if !cx.opts.only.is_empty() && s.kind != "env" && !cx.opts.only.iter().any(|k| k == s.kind) {
        s.skip.get_or_insert_with(|| format!("a {} step (--only)", s.kind));
    }
    plan.steps.push(s);
}

/// A workflow whose jobs are being planned: the file's own, or one a job calls.
pub(super) struct Workflow<'a> {
    pub(super) doc: &'a Y,
    pub(super) inputs: &'a Vars,
    pub(super) env: &'a Vars,
    /// Its `defaults.run`: (working-directory, shell).
    pub(super) defaults: (Option<String>, Option<String>),
    /// Put before its jobs' names: the calling job's name, for a called workflow.
    pub(super) prefix: &'a str,
    /// 0 for the file's own; called workflows don't call others.
    pub(super) depth: usize,
}

pub(super) fn add_jobs(cx: &Cx, wf: &Workflow, plan: &mut Plan) {
    let Workflow { doc, inputs, env: wenv, defaults: ref wdef, prefix, depth } = *wf;
    let Some(jobs) = doc.get("jobs").and_then(Y::as_mapping) else { return };
    let empty = Vars::new();
    for (id, job) in jobs {
        let id = scalar(id).unwrap_or_default();
        let ctx = Ctx { matrix: &empty, env: wenv, inputs, root: cx.root };
        let label = format!(
            "{prefix}{}",
            job.get("name").and_then(scalar).filter(|n| !n.contains("${{")).unwrap_or_else(|| id.clone())
        );
        if let Some(why) = job.get("if").and_then(|c| condition(c, &ctx)) {
            plan.jobs_left_out.push((label, why));
            continue;
        }
        if let Some(uses) = job.get("uses").and_then(scalar) {
            let local = uses
                .strip_prefix("./")
                .filter(|_| depth == 0)
                .and_then(|l| std::fs::read_to_string(cx.root.join(l)).ok())
                .and_then(|t| serde_yaml_ng::from_str::<Y>(&t).ok());
            let Some(sub) = local else {
                plan.jobs_left_out.push((label, format!("calls the workflow {uses}")));
                continue;
            };
            let mut inp = Vars::new();
            let on = sub.get("on").or_else(|| sub.as_mapping().and_then(|m| m.get(Y::Bool(true))));
            if let Some(m) =
                on.and_then(|o| o.get("workflow_call")).and_then(|w| w.get("inputs")).and_then(Y::as_mapping)
            {
                for (k, v) in m {
                    if let (Some(k), Some(d)) = (scalar(k), v.get("default").and_then(scalar)) {
                        inp.insert(k, d);
                    }
                }
            }
            inp.extend(mapping_vars(job.get("with"), &ctx).0);
            let (env, _) =
                mapping_vars(sub.get("env"), &Ctx { matrix: &empty, env: &empty, inputs: &inp, root: cx.root });
            let called = Workflow {
                doc: &sub,
                inputs: &inp,
                env: &env,
                defaults: run_defaults(sub.get("defaults")),
                prefix: &format!("{label} / "),
                depth: depth + 1,
            };
            add_jobs(cx, &called, plan);
            continue;
        }
        if let Some(svc) = job.get("services").and_then(Y::as_mapping) {
            let names: Vec<String> = svc.keys().filter_map(scalar).collect();
            plan.jobs_left_out.push((label, format!("needs services ({})", names.join(", "))));
            continue;
        }
        let combos = match job.get("strategy").and_then(|s| s.get("matrix")) {
            Some(m) => match combos(m) {
                Ok(c) => c,
                Err(why) => {
                    plan.jobs_left_out.push((label, why));
                    continue;
                }
            },
            None => vec![Vars::new()],
        };
        let (jdir, jshell) = run_defaults(job.get("defaults"));
        for matrix in combos {
            let mctx = Ctx { matrix: &matrix, env: wenv, inputs, root: cx.root };
            let name = match job.get("name").and_then(scalar) {
                Some(n) => format!("{prefix}{}", subst(&n, &mctx).unwrap_or(n)),
                None if matrix.is_empty() => format!("{prefix}{id}"),
                None => {
                    // GitHub names a job by the values of the matrix's own keys, in their order.
                    let axes: Vec<String> = job
                        .get("strategy")
                        .and_then(|s| s.get("matrix"))
                        .and_then(Y::as_mapping)
                        .map(|m| m.keys().filter_map(scalar).filter(|k| k != "include" && k != "exclude").collect())
                        .unwrap_or_default();
                    let vals: Vec<String> = if axes.is_empty() {
                        matrix.values().cloned().collect()
                    } else {
                        axes.iter()
                            .flat_map(|a| {
                                matrix
                                    .iter()
                                    .filter(move |(k, _)| *k == a || k.starts_with(&format!("{a}.")))
                                    .map(|(_, v)| v.clone())
                            })
                            .collect()
                    };
                    format!("{prefix}{id} ({})", vals.join(", "))
                }
            };
            if cx.opts.job.as_deref().is_some_and(|f| !name.to_lowercase().contains(&f.to_lowercase())) {
                continue;
            }
            let runs_on = job.get("runs-on").map(|r| match r {
                Y::Mapping(m) => m
                    .get("labels")
                    .map(|l| strings(Some(l)).unwrap_or_default().join(" "))
                    .or_else(|| m.get("group").and_then(scalar))
                    .unwrap_or_default(),
                x => strings(Some(x)).unwrap_or_default().join(" "),
            });
            let runs_on = runs_on.map(|r| subst(&r, &mctx).unwrap_or(r)).unwrap_or_default().to_lowercase();
            if runs_on.contains("windows") && runner_os() != "Windows" {
                plan.jobs_left_out.push((name, "runs on Windows".into()));
                continue;
            }
            if runs_on.contains("macos") && runner_os() == "Linux" {
                plan.jobs_left_out.push((name, "runs on macOS".into()));
                continue;
            }
            let mut env = wenv.clone();
            env.extend(mapping_vars(job.get("env"), &mctx).0);
            let steps: Vec<&Y> = job.get("steps").and_then(Y::as_sequence).into_iter().flatten().collect();
            let downloads: Vec<&Y> = steps
                .iter()
                .copied()
                .filter(|st| {
                    let u = uses_of(st);
                    u.contains("download-artifact") || u.contains("artifacts/restore")
                })
                .collect();
            let artifacts: Vec<String> = if downloads.is_empty() {
                Vec::new()
            } else {
                cx.uploaded.iter().cloned().chain(downloads.iter().flat_map(|st| artifact_paths(st))).collect()
            };
            let j = JobCx {
                workflow: &cx.file,
                job: name,
                job_id: id.clone(),
                env,
                inputs: inputs.clone(),
                matrix,
                dir: jdir.clone().or_else(|| wdef.0.clone()),
                shell: jshell.clone().or_else(|| wdef.1.clone()),
                artifacts,
            };
            plan.jobs += 1;
            for st in job.get("steps").and_then(Y::as_sequence).into_iter().flatten() {
                add_step(cx, &j, st, "", 0, plan);
            }
        }
    }
}
