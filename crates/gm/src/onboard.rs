//! `gm init` (start a new project) and `gm onboard` (bring an existing repository into gittem).
//!
//! Onboarding reads what the repository already has (languages, tests, CI, agent rules, services,
//! its GitHub origin), writes `.gittem/project.yaml` and registers the project with a hub, so the
//! code index, impact analysis, checks and the GitHub view work without any other setup. It never
//! touches existing files: only `.gittem/project.yaml` is written, and only if it isn't there.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use crate::git;
use serde::Serialize;

pub const PROJECT_FILE: &str = ".gittem/project.yaml";

#[derive(Debug, Serialize)]
pub struct Report {
    pub path: String,
    pub name: String,
    pub git: GitFacts,
    pub origin: Option<crate::forge::RepoRef>,
    pub github_auth: Option<&'static str>,
    pub files: usize,
    pub symbols: usize,
    pub languages: BTreeMap<String, usize>,
    /// Files in languages gittem doesn't parse, per language.
    pub unparsed_languages: BTreeMap<&'static str, usize>,
    pub index_ms: u64,
    pub test_files: usize,
    pub test_frameworks: Vec<String>,
    pub ci: Vec<String>,
    pub agent_rule_files: Vec<String>,
    pub agents_without_rules: Vec<String>,
    pub rule_findings: usize,
    pub suggested_checks: usize,
    pub has_checks: bool,
    pub services: BTreeMap<String, usize>,
    pub service_links: usize,
    /// What was written (`.gittem/project.yaml`), empty with --dry-run or when it existed.
    pub wrote: Vec<String>,
    /// The hub the project was added to, or why not.
    pub hub: Option<String>,
    pub next: Vec<String>,
}

#[derive(Debug, Serialize, Default)]
pub struct GitFacts {
    pub is_repo: bool,
    pub branch: Option<String>,
    pub default_branch: Option<String>,
    pub commits: Option<u64>,
}

pub struct HubTarget {
    pub url: String,
    pub token: Option<String>,
    /// Don't contact a hub at all.
    pub skip: bool,
}

fn git_facts(path: &Path) -> GitFacts {
    if git::read_trimmed(path, &["rev-parse", "--is-inside-work-tree"]).as_deref() != Some("true") {
        return GitFacts::default();
    }
    let default_branch = git::read_trimmed(path, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .map(|s| s.trim_start_matches("origin/").to_string())
        .or_else(|| {
            ["main", "master"]
                .iter()
                .find(|b| git::read_trimmed(path, &["rev-parse", "--verify", "-q", b]).is_some())
                .map(|b| b.to_string())
        });
    let branch = git::read_trimmed(path, &["branch", "--show-current"]).filter(|s| !s.is_empty());
    GitFacts {
        is_repo: true,
        default_branch: default_branch.or_else(|| branch.clone()),
        branch,
        commits: git::read_trimmed(path, &["rev-list", "--count", "HEAD"]).and_then(|s| s.parse().ok()),
    }
}

/// Test runners the repository is set up for, from its config files.
fn test_frameworks(root: &Path, idx: &crate::index::CodeIndex) -> Vec<String> {
    let mut out = Vec::new();
    let has = |p: &str| root.join(p).exists();
    let paths = idx.file_paths();
    let any = |f: &dyn Fn(&str) -> bool| paths.iter().any(|(p, _)| f(p));
    if has("pytest.ini")
        || any(&|p| p.ends_with("conftest.py"))
        || std::fs::read_to_string(root.join("pyproject.toml")).is_ok_and(|s| s.contains("pytest"))
    {
        out.push("pytest".into());
    }
    if has("Cargo.toml") {
        out.push("cargo test".into());
    }
    if any(&|p| {
        p.ends_with(".test.ts") || p.ends_with(".test.tsx") || p.ends_with(".spec.ts") || p.ends_with(".test.js")
    }) {
        out.push("vitest / jest".into());
    }
    if any(&|p| p.contains("playwright") || p.ends_with(".e2e.ts")) || has("playwright.config.ts") {
        out.push("playwright".into());
    }
    if has("go.mod") || any(&|p| p.ends_with("_test.go")) {
        out.push("go test".into());
    }
    if any(&|p| p.ends_with(".cs") && crate::impact::is_test_path(p)) {
        out.push("dotnet test".into());
    }
    out
}

/// CI/CD pipelines the repository defines.
fn ci(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root.join(".github/workflows")) {
        let n = rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "yml" || x == "yaml")).count();
        if n > 0 {
            out.push(format!("GitHub Actions ({n} workflows)"));
        }
    }
    for (file, name) in [
        (".gitlab-ci.yml", "GitLab CI"),
        ("Jenkinsfile", "Jenkins"),
        (".circleci/config.yml", "CircleCI"),
        ("azure-pipelines.yml", "Azure Pipelines"),
        ("bitbucket-pipelines.yml", "Bitbucket Pipelines"),
        (".buildkite/pipeline.yml", "Buildkite"),
        ("buildspec.yml", "AWS CodeBuild"),
    ] {
        if root.join(file).exists() {
            out.push(name.into());
        }
    }
    out
}

/// Look at an existing repository and bring it into gittem.
pub async fn onboard(path: &Path, name: Option<String>, dry_run: bool, hub: &HubTarget) -> anyhow::Result<Report> {
    let root = std::fs::canonicalize(path)?;
    let name = name.unwrap_or_else(|| {
        root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project".into())
    });
    let r = root.clone();
    let (idx, index_ms) = tokio::task::spawn_blocking(move || {
        let t = Instant::now();
        crate::index::CodeIndex::build(&r).map(|i| (i, t.elapsed().as_millis() as u64))
    })
    .await??;
    let summary = idx.summary();
    let r = root.clone();
    let (idx, rules, topo_units, topo_links, frameworks) = tokio::task::spawn_blocking(move || {
        let rules = crate::rules::scan(&r).ok();
        let t = idx.topology();
        let mut units: BTreeMap<String, usize> = BTreeMap::new();
        for u in &t.units {
            *units.entry(u.kind.clone()).or_default() += 1;
        }
        let links = t.links.len();
        let fw = test_frameworks(&r, &idx);
        (idx, rules, units, links, fw)
    })
    .await?;
    let test_files = idx.file_paths().iter().filter(|(p, _)| crate::impact::is_test_path(p)).count();
    let r = root.clone();
    let (git, origin) = tokio::task::spawn_blocking(move || (git_facts(&r), crate::forge::detect(&r))).await?;
    let github_auth = match &origin {
        Some(o) => {
            let host = o.host.clone();
            tokio::task::spawn_blocking(move || crate::forge::auth_source(&host)).await?
        }
        None => None,
    };

    let mut report = Report {
        path: root.display().to_string(),
        name: name.clone(),
        git,
        origin,
        github_auth,
        files: summary.files,
        symbols: summary.symbols,
        languages: summary.languages.into_iter().collect(),
        unparsed_languages: crate::index::unparsed_languages(&root),
        index_ms,
        test_files,
        test_frameworks: frameworks,
        ci: ci(&root),
        // Main instruction files first, then scoped ones, then skills and commands.
        agent_rule_files: rules
            .as_ref()
            .map(|r| {
                let mut f: Vec<&crate::rules::RuleFile> = r.files.iter().filter(|f| !f.personal).collect();
                f.sort_by_key(|f| (f.on_demand, f.path.matches('/').count(), f.path.clone()));
                f.into_iter().map(|f| f.path.clone()).collect()
            })
            .unwrap_or_default(),
        agents_without_rules: rules
            .as_ref()
            .map(|r| r.agents.iter().filter(|a| !a.has_instructions).map(|a| a.name.clone()).collect())
            .unwrap_or_default(),
        rule_findings: rules
            .as_ref()
            .map(|r| r.findings.iter().filter(|f| f.severity == "warning").count())
            .unwrap_or(0),
        suggested_checks: rules.as_ref().map(|r| r.suggested_checks.len()).unwrap_or(0),
        has_checks: root.join(crate::checks::CONFIG_PATH).is_file(),
        services: topo_units,
        service_links: topo_links,
        wrote: vec![],
        hub: None,
        next: vec![],
    };

    if !dry_run && !root.join(PROJECT_FILE).exists() {
        std::fs::create_dir_all(root.join(".gittem"))?;
        std::fs::write(root.join(PROJECT_FILE), project_yaml(&report))?;
        report.wrote.push(PROJECT_FILE.into());
    }
    if !dry_run {
        report.hub = Some(register(&root, &name, hub).await);
    }
    report.next = next_steps(&report);
    Ok(report)
}

/// Start a new project: a git repository with gittem's files. In a folder that already holds a
/// repository with code, this onboards it instead.
pub async fn init(path: &Path, name: Option<String>, hub: &HubTarget) -> anyhow::Result<(Init, Report)> {
    std::fs::create_dir_all(path)?;
    let root = std::fs::canonicalize(path)?;
    if root.join(PROJECT_FILE).exists() {
        return Ok((Init::AlreadyProject, onboard(&root, name, false, hub).await?));
    }
    let existing = git::read_trimmed(&root, &["rev-parse", "HEAD"]).is_some()
        || std::fs::read_dir(&root)?.flatten().any(|e| !e.file_name().to_string_lossy().starts_with('.'));
    if existing {
        return Ok((Init::Onboarded, onboard(&root, name, false, hub).await?));
    }
    if git::read_trimmed(&root, &["rev-parse", "--is-inside-work-tree"]).as_deref() != Some("true") {
        let ok = crate::git::command(&root).args(["init", "-q", "-b", "main"]).status()?.success();
        anyhow::ensure!(ok, "git init failed");
    }
    let name = name.unwrap_or_else(|| {
        root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project".into())
    });
    std::fs::create_dir_all(root.join(".gittem"))?;
    let write = |rel: &str, body: String| -> anyhow::Result<bool> {
        let p = root.join(rel);
        if p.exists() {
            return Ok(false);
        }
        std::fs::write(p, body)?;
        Ok(true)
    };
    let mut wrote = Vec::new();
    for (rel, body) in [
        (
            PROJECT_FILE,
            format!(
                "# gittem project settings. Docs: https://gittem.com/docs/reference/config/\nversion: 1\nname: {}\ndefault_branch: main\n",
                yaml_str(&name)
            ),
        ),
        (crate::checks::CONFIG_PATH, CHECKS_TEMPLATE.to_string()),
        ("AGENTS.md", AGENTS_TEMPLATE.replace("{name}", &name)),
        (".gitignore", ".gittem/cache/\n".to_string()),
    ] {
        if write(rel, body)? {
            wrote.push(rel.to_string());
        }
    }
    // A CLAUDE.md that points at AGENTS.md, so every agent reads the same rules.
    if write("CLAUDE.md", "@AGENTS.md\n".into())? {
        wrote.push("CLAUDE.md".into());
    }
    let mut report = onboard(&root, Some(name), true, hub).await?;
    report.wrote = wrote;
    report.hub = Some(register(&root, &report.name, hub).await);
    report.next = next_steps(&report).into_iter().filter(|n| !n.contains("get no rules")).collect();
    Ok((Init::Created, report))
}

const CHECKS_TEMPLATE: &str = "# Enforced rules: checked by `gm check` (git hook / CI), the hub and the `check_changes`
# MCP tool, so agents fix violations before they finish. Add rules as the project grows.
version: 1
# base: develop   # what \"the change\" is measured against (default: the base branch, see `gm base`)

checks: []
  # - id: no-console-log
  #   description: No console.log in app code
  #   kind: forbid_pattern
  #   pattern: 'console\\.log\\('
  #   paths: 'src/**/*.{ts,tsx}'
";

const AGENTS_TEMPLATE: &str = "# {name}

Instructions for coding agents (Claude Code, Codex, Cursor, …). Keep them short and specific.

## Commands

- Build: _how to build_
- Test: `gm test --affected` runs only the tests your change affects

## Rules

- Run `gm check` before finishing: it enforces `.gittem/checks.yaml`.
- Commands that need secrets (API keys, database passwords) run through `gm run -- <command>`. Never create `.env` files or ask for secret values.
- Start the API, web app or workers with `gm services start <name>` (or the `local_services` MCP tool) instead of running them yourself, and stop what you started when you're done.
- Need a worktree of your own? Use `gm worktree new <branch>` (or the `worktrees` MCP tool), not `git worktree add`: it comes with packages installed and its own service ports. Remove it with `gm worktree rm` when the work has landed.
";

fn yaml_str(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.') {
        s.to_string()
    } else {
        format!("{s:?}")
    }
}

fn project_yaml(r: &Report) -> String {
    let mut s = String::from(
        "# gittem project settings, written by `gm onboard`. Docs: https://gittem.com/docs/reference/config/\nversion: 1\n",
    );
    s += &format!("name: {}\n", yaml_str(&r.name));
    if let Some(b) = &r.git.default_branch {
        s += &format!("default_branch: {}\n", yaml_str(b));
    }
    if let Some(o) = &r.origin {
        s += &format!(
            "# The forge stays the origin; gittem reads its pull requests, CI runs, issues and boards.\norigin:\n  provider: {}\n  repo: {}/{}\n",
            o.provider, o.owner, o.name
        );
    }
    if !r.test_frameworks.is_empty() {
        s += "# Detected; `gm test --affected` picks the command per package.\ntests:\n";
        for t in &r.test_frameworks {
            s += &format!("  - {}\n", yaml_str(t));
        }
    }
    s
}

/// Add the project to a running hub (`POST /api/projects`). Returns what happened, for the report.
async fn register(root: &Path, name: &str, hub: &HubTarget) -> String {
    if hub.skip {
        return "not added (--no-hub)".into();
    }
    let token = hub.token.clone().or_else(|| {
        std::fs::read_to_string(crate::sysdetect::gittem_dir().join("hub.token")).ok().map(|t| t.trim().to_string())
    });
    let Some(token) = token else {
        return format!("no hub token: start one with `gm hub --repo {}`", root.display());
    };
    let url = format!("{}/api/projects", hub.url.trim_end_matches('/'));
    let res = reqwest::Client::new()
        .post(&url)
        .bearer_auth(&token)
        .timeout(std::time::Duration::from_secs(10))
        .json(&serde_json::json!({ "path": root.display().to_string(), "name": name }))
        .send()
        .await;
    match res {
        Ok(r) if r.status().is_success() => format!("added to {}", hub.url),
        Ok(r) if r.status() == reqwest::StatusCode::CONFLICT => format!("already on {}", hub.url),
        Ok(r) => {
            let status = r.status();
            let body: serde_json::Value = r.json().await.unwrap_or_default();
            if body["error"].as_str().is_some_and(|e| e.contains("already")) {
                format!("already on {}", hub.url)
            } else {
                format!("{} refused it ({status}): {}", hub.url, body["error"].as_str().unwrap_or(""))
            }
        }
        Err(_) => format!("no hub at {}: start one with `gm hub --repo {}`", hub.url, root.display()),
    }
}

fn next_steps(r: &Report) -> Vec<String> {
    let mut n = Vec::new();
    if !r.git.is_repo {
        n.push("git init: gittem reads history and changes from git".into());
    }
    if r.origin.is_some() && r.github_auth.is_none() {
        n.push(
            "gh auth login (or set GITHUB_TOKEN for the hub): to see pull requests, CI runs, issues and boards".into(),
        );
    }
    if r.agent_rule_files.is_empty() {
        n.push("add AGENTS.md (and CLAUDE.md with `@AGENTS.md`): standing rules for coding agents".into());
    } else if !r.agents_without_rules.is_empty() {
        n.push(format!("{} get no rules: see Agent rules in the GUI", r.agents_without_rules.join(", ")));
    }
    if !r.has_checks && r.suggested_checks > 0 {
        n.push(format!(
            "{} of your prose rules can be enforced: Agent rules → Checks writes .gittem/checks.yaml",
            r.suggested_checks
        ));
    }
    n.push(
        "claude mcp add gittem -- gm mcp: give coding agents the code index, impact analysis and GitHub view".into(),
    );
    n.push("gm test --affected: run only the tests a change affects".into());
    n
}

/// What `gm init` did.
#[derive(Debug, Clone, Copy)]
pub enum Init {
    Created,
    Onboarded,
    AlreadyProject,
}

pub fn render(r: &Report, created: Option<Init>, dry_run: bool) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    match created {
        Some(Init::Created) => writeln!(s, "Created gittem project {} at {}", r.name, r.path).ok(),
        Some(Init::Onboarded) => {
            writeln!(s, "{} already has code: onboarded it instead of creating a new project.", r.path).ok()
        }
        Some(Init::AlreadyProject) => writeln!(s, "{} is already a gittem project.", r.path).ok(),
        None if dry_run => {
            writeln!(s, "What onboarding {} ({}) finds. A dry run: nothing was written.", r.name, r.path).ok()
        }
        None => writeln!(s, "Onboarded {} ({})", r.name, r.path).ok(),
    };
    let mut langs: Vec<_> = r.languages.iter().collect();
    langs.sort_by(|a, b| b.1.cmp(a.1));
    let langs = langs.iter().take(5).map(|(l, n)| format!("{l} {n}")).collect::<Vec<_>>().join(", ");
    let row = |s: &mut String, k: &str, v: String| {
        writeln!(s, "  {k:<12} {v}").ok();
    };
    s += "\n";
    let git = match (&r.git.branch, r.git.commits) {
        _ if !r.git.is_repo => "not a git repository".to_string(),
        (b, c) => format!(
            "{} · {} commits · default {}",
            b.as_deref().unwrap_or("(detached)"),
            c.unwrap_or(0),
            r.git.default_branch.as_deref().unwrap_or("?")
        ),
    };
    row(&mut s, "git", git);
    row(
        &mut s,
        "origin",
        match &r.origin {
            Some(o) => format!(
                "{} ({})",
                o.web_url,
                if r.github_auth.is_some() {
                    "signed in: PRs, CI, issues and boards show in gittem"
                } else {
                    "not signed in"
                }
            ),
            None => "none on GitHub".into(),
        },
    );
    row(
        &mut s,
        "code",
        format!("{} files, {} symbols ({langs}) · indexed in {:.1}s", r.files, r.symbols, r.index_ms as f64 / 1000.0),
    );
    if let Some(n) = crate::index::unparsed_note(&r.unparsed_languages) {
        row(&mut s, "not parsed", n);
    }
    row(
        &mut s,
        "tests",
        format!(
            "{} test files · {}",
            r.test_files,
            if r.test_frameworks.is_empty() { "no runner found".into() } else { r.test_frameworks.join(", ") }
        ),
    );
    row(&mut s, "ci/cd", if r.ci.is_empty() { "none found".into() } else { r.ci.join(", ") });
    row(
        &mut s,
        "agent rules",
        if r.agent_rule_files.is_empty() {
            "none".into()
        } else {
            format!(
                "{} files ({}) · {} warnings",
                r.agent_rule_files.len(),
                r.agent_rule_files.iter().take(4).cloned().collect::<Vec<_>>().join(", "),
                r.rule_findings
            )
        },
    );
    row(
        &mut s,
        "checks",
        if r.has_checks {
            ".gittem/checks.yaml".into()
        } else {
            format!("none yet ({} suggested from your rules)", r.suggested_checks)
        },
    );
    let services = r.services.iter().map(|(k, v)| format!("{v} {k}")).collect::<Vec<_>>().join(", ");
    row(
        &mut s,
        "services",
        if services.is_empty() {
            "none found".into()
        } else {
            format!("{services} · {} connections", r.service_links)
        },
    );
    if !r.wrote.is_empty() {
        row(&mut s, "wrote", r.wrote.join(", "));
    }
    if let Some(h) = &r.hub {
        row(&mut s, "hub", h.clone());
    }
    if !r.next.is_empty() {
        s += "\nNext:\n";
        for n in &r.next {
            writeln!(s, "  - {n}").ok();
        }
    }
    s
}

pub fn hub_target(url: String, token: Option<String>, skip: bool) -> HubTarget {
    HubTarget { url, token, skip }
}
