//! The repository's own checks, next to CI's steps: the `kind: command` checks in
//! `gittem.toml`, and its pre-commit hooks on the changed files when no workflow runs
//! them (projects that run them through pre-commit.ci, or only on developers' machines, would
//! otherwise see their findings first after the push).

use std::path::Path;

use super::{Plan, Step, Vars, filters};

/// Where the steps come from, as their "workflow".
const CHECKS: &str = crate::config::FILE;

/// The check that generated files are what their generators write.
const GENERATED: &str = "generated files";

/// The check for credentials in the change.
const CREDENTIALS: &str = "credentials";

/// The step's script, where `gm` is the one running: another on PATH may be older, or missing.
pub(super) fn script(s: &Step) -> String {
    let run = s.command.clone().unwrap_or_default();
    match std::env::current_exe() {
        Ok(exe) if s.workflow == GENERATED || s.workflow == CREDENTIALS => {
            format!("gm() {{ {} \"$@\"; }}\n{run}", crate::impact::shell_quote(&exe.to_string_lossy()))
        }
        _ => run,
    }
}

/// Whether a step is one of the repository's own checks rather than a CI job's.
pub(super) fn is_own(s: &Step) -> bool {
    s.workflow == CHECKS
        || s.workflow == GENERATED
        || s.workflow == CREDENTIALS
        || s.workflow.starts_with(".pre-commit-config")
}

pub(super) fn add(root: &Path, changes: &[filters::Change], plan: &mut Plan) {
    let step = |workflow: &str, job: &str, name: &str, command: String| Step {
        workflow: workflow.into(),
        job: job.into(),
        job_id: job.into(),
        matrix: Vars::new(),
        name: name.into(),
        kind: "check",
        command: Some(command),
        dir: String::new(),
        skip: None,
        note: None,
        may_fail: false,
        env: Vars::new(),
        shell: "bash".into(),
    };
    let ran = |plan: &Plan, cmd: &str| plan.steps.iter().any(|s| s.command.as_deref().is_some_and(|c| c.trim() == cmd));
    let cfg = crate::checks::load(root);
    for c in cfg.checks.iter().filter(|c| c.kind == crate::checks::Kind::Command && c.enabled) {
        let Some(run) = c.params["run"].as_str().map(str::trim).filter(|r| !r.is_empty()) else { continue };
        if !changes.iter().any(|(p, _)| c.applies_to(p)) || ran(plan, run) {
            continue;
        }
        plan.steps.push(step(CHECKS, &c.id, &c.id, run.to_string()));
    }

    let changed: Vec<String> = changes.iter().map(|(p, _)| p.clone()).collect();
    let touched = crate::generate::edited::touched(root, &changed);
    if !touched.is_empty()
        && !plan.steps.iter().any(|s| s.command.as_deref().is_some_and(|c| c.contains("gm generate")))
    {
        let base = plan.base_sha.as_ref().map(|b| format!(" --base {b}")).unwrap_or_default();
        let mut s = step(GENERATED, GENERATED, "generated files are up to date", format!("gm generate --check{base}"));
        s.note = Some(format!("the change reaches {}", touched.join(", ")));
        plan.steps.push(s);
    }

    // Only when it would fail: the change is read either way, and a step that passes says nothing.
    if let Some(base) = &plan.base_sha
        && let Some(id) = crate::credentials::check::fails(root, base)
    {
        let run = format!("gm check --only {} --base {base}", crate::impact::shell_quote(&id));
        plan.steps.push(step(CREDENTIALS, CREDENTIALS, "no credentials in the change", run));
    }

    let Some(file) = [".pre-commit-config.yaml", ".pre-commit-config.yml"].into_iter().find(|f| root.join(f).is_file())
    else {
        return;
    };
    let hooks_run = plan
        .steps
        .iter()
        .any(|s| s.command.as_deref().is_some_and(|c| c.contains("pre-commit run") || c.contains("prek run")));
    let files: Vec<String> = changes
        .iter()
        .filter(|(p, st)| st != "deleted" && root.join(p).is_file())
        .map(|(p, _)| crate::impact::shell_quote(p))
        .collect();
    if hooks_run || files.is_empty() {
        return;
    }
    let tool = ["pre-commit", "prek"].into_iter().find(|t| crate::sysdetect::on_path(t));
    let mut s = step(
        file,
        "pre-commit hooks",
        "pre-commit hooks on the changed files",
        format!("{} run --show-diff-on-failure --files {}", tool.unwrap_or("pre-commit"), files.join(" ")),
    );
    let by_service = std::fs::read_to_string(root.join(file)).is_ok_and(|t| t.lines().any(|l| l.starts_with("ci:")));
    s.note = Some(format!(
        "no workflow runs the repository's pre-commit hooks{}; hooks that fix files change them here, as a commit would",
        if by_service { " (pre-commit.ci does, on the pull request)" } else { "" }
    ));
    if tool.is_none() {
        s.skip = Some(
            "needs pre-commit, not installed here (`uv tool install pre-commit` or `pipx install pre-commit`)".into(),
        );
    }
    plan.steps.push(s);
}
