//! A workflow's jobs and their steps, as steps of the plan: names, environments, working
//! directories, local composite actions and called workflows, and why a step doesn't run here.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde_yaml_ng::{Mapping, Value as Y};

use super::classify::{action, classify, compound, localize};
use super::expr::{Ctx, Decision, condition, decide, runner_os, scalar, subst, uses_status};
use super::filters;
use super::matrix::combos;
use super::narrow::narrow;
use super::triggers::strings;
use super::{CARRIED, Cx, Plan, SIDE_EFFECTS, SideEffect, Step, Vars, host, step_key};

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
    /// `continue-on-error` of the job, or of the step that runs a composite action.
    may_fail: bool,
    /// Paths another job's upload lands on, when this job downloads one.
    artifacts: Vec<String>,
    /// What's worked out for the job's expressions: its needs, its steps' outcomes and outputs.
    known: Vars,
    /// Variables of the workflow's or the job's `env:` that CI fills from secrets, with the
    /// expression: a step that reads one needs the secret.
    secret_env: Vec<(String, String)>,
}

/// The `env:` variables set from secrets other than the token every run has.
fn secret_env(v: Option<&Y>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (k, v) in v.and_then(Y::as_mapping).into_iter().flatten() {
        if let (Some(k), Some(v)) = (scalar(k), scalar(v))
            && v.contains("secrets.")
            && !v.contains("GITHUB_TOKEN")
        {
            let e = v.trim().trim_start_matches("${{").trim_end_matches("}}").trim().to_string();
            out.push((k, e));
        }
    }
    out
}

/// Whether a script reads the variable `$name` or `${name}`.
fn reads_var(script: &str, name: &str) -> bool {
    script.match_indices(name).any(|(i, _)| {
        let before = &script[..i];
        let after = script[i + name.len()..].chars().next();
        let ends = !after.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        (before.ends_with('$') && ends) || (before.ends_with("${") && matches!(after, Some('}' | ':' | '-' | '?')))
    })
}

/// Whether a job's or a step's `continue-on-error` is true, which can depend on the matrix. One
/// that can't be worked out here counts as false.
fn continues_on_error(v: &Y, ctx: &Ctx) -> bool {
    v.get("continue-on-error").and_then(scalar).and_then(|v| subst(&v, ctx).ok()).is_some_and(|v| v.trim() == "true")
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
    let ctx = Ctx { matrix: &j.matrix, env: &j.env, inputs: &j.inputs, root: cx.root, known: &j.known };
    let raw_name = st.get("name").and_then(scalar).map(|n| subst(&n, &ctx).unwrap_or(n));
    let uses = st.get("uses").and_then(scalar);
    let run = st.get("run").and_then(scalar);
    let label = raw_name.unwrap_or_else(|| {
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
        may_fail: j.may_fail || continues_on_error(st, &ctx),
        env: j.env.clone(),
        shell: String::new(),
    };
    let (env, missing) = mapping_vars(st.get("env"), &ctx);
    s.env.extend(env);
    let step_ctx = Ctx { matrix: &j.matrix, env: &s.env, inputs: &j.inputs, root: cx.root, known: &j.known };
    if let Some(why) = st.get("if").and_then(|c| condition(c, &step_ctx)) {
        s.skip = Some(why);
    }
    let dir = st.get("working-directory").and_then(scalar).or_else(|| j.dir.clone()).unwrap_or_default();
    s.dir = norm_dir(&subst(&dir, &step_ctx).unwrap_or(dir));
    let shell = st.get("shell").and_then(scalar).or_else(|| j.shell.clone()).unwrap_or_default();
    s.shell = subst(&shell, &step_ctx).unwrap_or(shell);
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
                    may_fail: s.may_fail,
                    artifacts: j.artifacts.clone(),
                    known: j.known.clone(),
                    secret_env: j.secret_env.clone(),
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
    if st.get("run").is_some()
        && let Some((_, e)) = j
            .secret_env
            .iter()
            .find(|(k, _)| !s.env.contains_key(k) && s.command.as_deref().is_some_and(|c| reads_var(c, k)))
    {
        s.skip.get_or_insert(unknowable(e));
    }
    if s.skip.is_none()
        && let Some(cmd) = s.command.clone()
    {
        let names = format!("{} {}", j.job, label).to_lowercase();
        let (found, unread) = cx.effects.find(&cmd, cx.root, &s.dir);
        let effect = found.map(|e| e.describe()).or_else(|| {
            (matches!(s.kind, "run" | "build") && (names.contains("publish") || names.contains("deploy")))
                .then(|| "publishes or deploys, by its name".to_string())
        });
        // A check or a test with a runner of its own (`nx lint`) is what it says; anything else
        // could be a deploy.
        let mut unread_why = unread.tasks;
        if s.kind == "run" {
            unread_why.extend(unread.runners);
        }
        if effect.is_none() && !unread_why.is_empty() {
            let why = format!("not checked for side effects: {}", unread_why.join("; "));
            s.note = Some(match s.note.take() {
                Some(prev) => format!("{prev}; {why}"),
                None => why,
            });
        }
        if let Some(what) = effect {
            plan.side_effects.push(SideEffect {
                workflow: s.workflow.clone(),
                job: s.job.clone(),
                step: s.name.clone(),
                what,
            });
            if !cx.opts.allow_side_effects {
                s.skip = Some(format!("{SIDE_EFFECTS} (--allow-side-effects runs it)"));
            }
        }
        if s.skip.is_none()
            && let Some(why) = host::mismatch(&cmd, &host::Here)
        {
            s.skip = Some(why);
        }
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
    /// What's worked out for every job: the pull request's branches.
    pub(super) known: &'a Vars,
}

/// What CI does with a job for a pull request, as far as can be told here.
#[derive(Debug, Clone)]
enum Fate {
    Runs,
    /// CI skips it: its condition is false, or a job it needs doesn't run.
    Skipped(String),
    /// CI runs it, but it needs CI's secrets.
    LeftOut(String),
    /// Its condition depends on what only CI works out.
    Undecided(Vec<String>),
}

/// A job as the jobs that need it see it.
struct JobState {
    fate: Fate,
    /// What its steps' expressions can know: its needs, and its steps' outcomes and outputs.
    known: Vars,
    /// Its outputs that are known here.
    outputs: Vars,
}

/// The jobs in an order where each comes after the jobs it needs (file order otherwise).
fn by_needs(jobs: &Mapping) -> Vec<(String, &Y)> {
    let all: Vec<(String, &Y)> = jobs.iter().filter_map(|(k, v)| Some((scalar(k)?, v))).collect();
    let ids: HashSet<&str> = all.iter().map(|(i, _)| i.as_str()).collect();
    let mut out: Vec<(String, &Y)> = Vec::new();
    let mut placed: HashSet<String> = HashSet::new();
    while out.len() < all.len() {
        let before = out.len();
        for (id, j) in &all {
            if placed.contains(id) {
                continue;
            }
            let needs = strings(j.get("needs")).unwrap_or_default();
            if needs.iter().all(|n| placed.contains(n) || !ids.contains(n.as_str())) {
                placed.insert(id.clone());
                out.push((id.clone(), *j));
            }
        }
        if out.len() == before {
            // A cycle: the rest in file order.
            for (id, j) in &all {
                if placed.insert(id.clone()) {
                    out.push((id.clone(), *j));
                }
            }
        }
    }
    out
}

/// The steps' outcomes and the outputs of the path filters among them, added to `known`.
fn steps_known(root: &Path, changes: &[filters::Change], job: &Y, env: &Vars, inputs: &Vars, known: &mut Vars) {
    let empty = Vars::new();
    for st in job.get("steps").and_then(Y::as_sequence).into_iter().flatten() {
        let Some(id) = st.get("id").and_then(scalar).map(|i| i.to_lowercase()) else { continue };
        let ctx = Ctx { matrix: &empty, env, inputs, root, known };
        let runs = match st.get("if").map(|c| decide(c, &ctx)) {
            None | Some(Decision::Runs) => Some(true),
            Some(Decision::Skipped(_)) => Some(false),
            Some(_) => None,
        };
        if runs == Some(false) {
            known.insert(format!("steps.{id}.outcome"), "skipped".into());
            known.insert(format!("steps.{id}.conclusion"), "skipped".into());
            known.insert(format!("steps.{id}.outputs.*"), String::new());
            continue;
        }
        let uses = st.get("uses").and_then(scalar).unwrap_or_default();
        let outs = filters::outputs(&uses, st.get("with").and_then(Y::as_mapping), &ctx, root, changes);
        if let (Some(outs), Some(true)) = (outs, runs) {
            for (k, v) in outs {
                known.insert(format!("steps.{id}.outputs.{k}"), v);
            }
            known.insert(format!("steps.{id}.outputs.*"), String::new());
        }
    }
}

/// What CI does with each job of a workflow, and what the jobs after it can know of it.
fn job_states(root: &Path, changes: &[filters::Change], wf: &Workflow, jobs: &Mapping) -> BTreeMap<String, JobState> {
    let empty = Vars::new();
    let mut states: BTreeMap<String, JobState> = BTreeMap::new();
    for (id, job) in by_needs(jobs) {
        let needs = strings(job.get("needs")).unwrap_or_default();
        let mut known = wf.known.clone();
        for n in &needs {
            let key = n.to_lowercase();
            match states.get(n).map(|s| &s.fate) {
                Some(Fate::Skipped(_)) => {
                    known.insert(format!("needs.{key}.result"), "skipped".into());
                    known.insert(format!("needs.{key}.outputs.*"), String::new());
                }
                Some(Fate::Undecided(_)) | None => {}
                Some(_) => {
                    known.insert(format!("needs.{key}.result"), "success".into());
                    for (k, v) in &states[n].outputs {
                        known.insert(format!("needs.{key}.outputs.{k}"), v.clone());
                    }
                }
            }
        }
        let ctx = Ctx { matrix: &empty, env: wf.env, inputs: wf.inputs, root, known: &known };
        let skipped_need = needs.iter().find(|n| matches!(states.get(*n).map(|s| &s.fate), Some(Fate::Skipped(_))));
        let fate = match (skipped_need, job.get("if")) {
            // A job whose need is skipped is skipped too, unless its condition asks for any outcome.
            (Some(n), c) if !uses_status(c) => {
                Fate::Skipped(format!("runs only when the jobs it needs run ({n} doesn't)"))
            }
            (_, None) => Fate::Runs,
            (_, Some(c)) => match decide(c, &ctx) {
                Decision::Runs => Fate::Runs,
                Decision::Skipped(why) => Fate::Skipped(why),
                Decision::LeftOut(why) => Fate::LeftOut(why),
                Decision::Undecided(what) => Fate::Undecided(what),
            },
        };
        let mut outputs = Vars::new();
        if !matches!(fate, Fate::Skipped(_)) {
            let mut env = wf.env.clone();
            env.extend(mapping_vars(job.get("env"), &ctx).0);
            steps_known(root, changes, job, &env, wf.inputs, &mut known);
            let octx = Ctx { matrix: &empty, env: &env, inputs: wf.inputs, root, known: &known };
            for (k, v) in job.get("outputs").and_then(Y::as_mapping).into_iter().flatten() {
                if let (Some(k), Some(v)) = (scalar(k), scalar(v))
                    && let Ok(v) = subst(&v, &octx)
                {
                    outputs.insert(k.to_lowercase(), v);
                }
            }
        }
        states.insert(id, JobState { fate, known, outputs });
    }
    states
}

/// Whether a job does anything about a change, as [`reach`] sees it.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Reach {
    No,
    /// These jobs do.
    Yes(Vec<String>),
    /// It depends on what only CI works out.
    Unknown(String),
}

/// Actions that prepare a job, or say what changed, and check nothing themselves.
fn prepares(uses: &str) -> bool {
    let u = uses.split('@').next().unwrap_or(uses).to_lowercase();
    filters::known_action(uses)
        || ["checkout", "setup", "cache", "artifact", "toolchain", "harden-runner", "install", "app-token"]
            .iter()
            .any(|w| u.contains(w))
}

/// What a pull request with these changes makes a workflow's jobs check: Yes when some job reads
/// the code and has a step that runs on it. A job that only works out which others run doesn't
/// count, and neither does one that never checks the code out (labels, a gate).
pub(super) fn reach(root: &Path, changes: &[filters::Change], wf: &Workflow) -> Reach {
    let Some(jobs) = wf.doc.get("jobs").and_then(Y::as_mapping) else { return Reach::No };
    let conditions: Vec<String> =
        jobs.values().filter_map(|j| j.get("if").and_then(scalar)).map(|c| c.to_lowercase()).collect();
    let states = job_states(root, changes, wf, jobs);
    let mut unknown = None;
    let mut yes = Vec::new();
    for (id, job) in jobs {
        let id = scalar(id).unwrap_or_default();
        let Some(state) = states.get(&id) else { continue };
        let mut unsure = match &state.fate {
            Fate::Skipped(_) => continue,
            Fate::Undecided(what) => Some(what.join(", ")),
            Fate::Runs | Fate::LeftOut(_) => None,
        };
        let steps = job.get("steps").and_then(Y::as_sequence).map(Vec::as_slice).unwrap_or_default();
        if job.get("uses").is_none() {
            let out = format!("needs.{}.outputs.", id.to_lowercase());
            let run_of = |st: &Y| st.get("run").and_then(scalar).unwrap_or_default();
            let reads = steps.iter().any(|st| {
                uses_of(st).contains("checkout") || run_of(st).contains("git clone") || uses_of(st).starts_with("./")
            });
            if !reads || conditions.iter().any(|c| c.contains(&out)) {
                continue;
            }
            let empty = Vars::new();
            let mut env = wf.env.clone();
            env.extend(
                mapping_vars(
                    job.get("env"),
                    &Ctx { matrix: &empty, env: wf.env, inputs: wf.inputs, root, known: &state.known },
                )
                .0,
            );
            let ctx = Ctx { matrix: &empty, env: &env, inputs: wf.inputs, root, known: &state.known };
            let mut works = false;
            let mut step_unsure = None;
            for st in steps {
                let uses = uses_of(st);
                if (uses.is_empty() && classify(&run_of(st), false).0 == "setup")
                    || (!uses.is_empty() && prepares(&uses))
                {
                    continue;
                }
                match st.get("if").map(|c| decide(c, &ctx)) {
                    Some(Decision::Skipped(_)) => {}
                    Some(Decision::Undecided(what)) => step_unsure = Some(what.join(", ")),
                    _ => works = true,
                }
            }
            if !works {
                if step_unsure.is_none() {
                    continue;
                }
                unsure = unsure.or(step_unsure);
            }
        }
        match unsure {
            None => yes.push(id),
            Some(what) => unknown = Some(what),
        }
    }
    match unknown {
        _ if !yes.is_empty() => Reach::Yes(yes),
        Some(what) => Reach::Unknown(what),
        None => Reach::No,
    }
}

/// Whether a job's `services:` can be used here: only when the project asks for it
/// (`verify: services: true`), and each service's port is open on this machine.
fn services_here(svc: &Mapping, allowed: bool) -> Result<(), String> {
    let names: Vec<String> = svc.keys().filter_map(scalar).collect();
    let needs = format!("needs services ({})", names.join(", "));
    if !allowed {
        return Err(format!("{needs}; `services = true` under `[verify]` in gittem.toml runs it when they're up here"));
    }
    for (name, s) in svc {
        let name = scalar(name).unwrap_or_default();
        let ports: Vec<String> =
            s.get("ports").and_then(Y::as_sequence).into_iter().flatten().filter_map(scalar).collect();
        if ports.is_empty() {
            return Err(format!("{needs}; {name} maps no port to check here"));
        }
        for p in ports {
            // `host:container`, `ip:host:container` or `container` (CI picks the host port).
            let parts: Vec<&str> = p.split('/').next().unwrap_or(&p).split(':').collect();
            let host = parts[parts.len().saturating_sub(2).min(parts.len() - 1)];
            let Ok(port) = host.trim().parse::<u16>() else {
                return Err(format!("{needs}; {name}'s port `{p}` can't be read here"));
            };
            let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
            if std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(300)).is_err() {
                return Err(format!("{needs}; nothing listens on 127.0.0.1:{port} for {name} here"));
            }
        }
    }
    Ok(())
}

pub(super) fn add_jobs(cx: &Cx, wf: &Workflow, plan: &mut Plan) {
    let Workflow { doc, inputs, env: wenv, defaults: ref wdef, prefix, depth, known: _ } = *wf;
    let Some(jobs) = doc.get("jobs").and_then(Y::as_mapping) else { return };
    let empty = Vars::new();
    let states = job_states(cx.root, cx.changes, wf, jobs);
    for (id, job) in jobs {
        let id = scalar(id).unwrap_or_default();
        let Some(state) = states.get(&id) else { continue };
        let ctx = Ctx { matrix: &empty, env: wenv, inputs, root: cx.root, known: &state.known };
        let label = format!(
            "{prefix}{}",
            job.get("name").and_then(scalar).filter(|n| !n.contains("${{")).unwrap_or_else(|| id.clone())
        );
        match &state.fate {
            Fate::Skipped(why) | Fate::LeftOut(why) => {
                plan.jobs_left_out.push((label, why.clone()));
                continue;
            }
            Fate::Undecided(what) => {
                let what = if what.is_empty() { "what CI works out".to_string() } else { what.join(", ") };
                if cx.settings.skip_undecided() {
                    plan.jobs_left_out.push((label, format!("CI decides whether it runs, from {what}")));
                    continue;
                }
                plan.undecided.push((label.clone(), what));
            }
            Fate::Runs => {}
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
            let (env, _) = mapping_vars(
                sub.get("env"),
                &Ctx { matrix: &empty, env: &empty, inputs: &inp, root: cx.root, known: wf.known },
            );
            let called = Workflow {
                doc: &sub,
                inputs: &inp,
                env: &env,
                defaults: run_defaults(sub.get("defaults")),
                prefix: &format!("{label} / "),
                depth: depth + 1,
                known: wf.known,
            };
            add_jobs(cx, &called, plan);
            continue;
        }
        if let Some(svc) = job.get("services").and_then(Y::as_mapping)
            && let Err(why) = services_here(svc, cx.settings.services)
        {
            plan.jobs_left_out.push((label, why));
            continue;
        }
        let mut secret_vars = secret_env(doc.get("env"));
        secret_vars.extend(secret_env(job.get("env")));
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
            let mctx = Ctx { matrix: &matrix, env: wenv, inputs, root: cx.root, known: &state.known };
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
            let may_fail = continues_on_error(job, &mctx);
            let j = JobCx {
                workflow: &cx.file,
                job: name,
                job_id: id.clone(),
                env,
                inputs: inputs.clone(),
                matrix,
                dir: jdir.clone().or_else(|| wdef.0.clone()),
                shell: jshell.clone().or_else(|| wdef.1.clone()),
                may_fail,
                artifacts,
                known: state.known.clone(),
                secret_env: secret_vars.clone(),
            };
            plan.jobs += 1;
            let first = plan.steps.len();
            for st in job.get("steps").and_then(Y::as_sequence).into_iter().flatten() {
                add_step(cx, &j, st, "", 0, plan);
            }
            // The steps after one with side effects work on what it did (a pulled .env, a
            // deployment): without it, they'd fail here for no fault of the change.
            if let Some(i) =
                plan.steps[first..].iter().position(|s| s.skip.as_deref().is_some_and(|w| w.starts_with(SIDE_EFFECTS)))
            {
                let name = plan.steps[first + i].name.clone();
                for s in plan.steps[first + i + 1..].iter_mut().filter(|s| s.skip.is_none()) {
                    s.skip = Some(format!("comes after a step with side effects ({name})"));
                }
            }
        }
    }
}
