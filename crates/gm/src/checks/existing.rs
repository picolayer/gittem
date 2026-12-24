//! The checks a repository already runs without gittem: pre-commit hooks, type checkers, linters,
//! package scripts and its own check scripts. Named when `gittem.toml` has no checks, so "no
//! checks configured" doesn't read as a pass, each with a draft `kind: command` check that runs it
//! (`gm verify` runs those, with CI's steps).

use std::path::Path;

use serde::Serialize;

use crate::toolchain::{ToolDef, ci_runs, ci_text, def, depends, in_use};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Existing {
    /// What it is, e.g. `ty`, `pre-commit hooks`, `scripts/check_naming.py`.
    pub name: String,
    /// The command that runs it from the repository root.
    pub run: String,
    /// The file it was found in.
    pub from: String,
    /// CI or the pre-commit hooks run it too.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ci: bool,
    /// A `kind: command` check that runs it, to paste into `gittem.toml`.
    pub toml: String,
}

/// A check id for it: a script's name without its folder and extension, or the name in words.
fn id_of(name: &str) -> String {
    let base = if name.contains('/') { name.rsplit('/').next().unwrap_or(name) } else { name };
    let base = match base.rsplit_once('.') {
        Some((stem, ext)) if name.contains('/') && !ext.is_empty() => stem,
        _ => base,
    };
    let mut id = String::new();
    for c in base.chars() {
        if c.is_ascii_alphanumeric() {
            id.push(c.to_ascii_lowercase());
        } else if !id.is_empty() && !id.ends_with('-') {
            id.push('-');
        }
    }
    id.trim_end_matches('-').to_string()
}

/// Whether CI runs a check: its command without `uv run`, the package manager or an interpreter,
/// and without its arguments.
fn in_ci(ci: &str, name: &str, run: &str) -> bool {
    let words: Vec<&str> = run.trim_start_matches("uv run ").split_whitespace().collect();
    match words.as_slice() {
        [pm @ ("pnpm" | "yarn" | "npm" | "bun"), .., script] => {
            ci_runs(ci, &format!("{pm} {script}")) || ci_runs(ci, &format!("{pm} run {script}"))
        }
        ["make" | "cargo", what, ..] => ci_runs(ci, &format!("{} {what}", words[0])),
        // A script by its path, which says more than the program that runs it.
        _ if name.contains('/') => ci.contains(name),
        [bin, ..] => ci_runs(ci, bin),
        [] => false,
    }
}

/// The repository's own checks, from its top-level config files and script folders: first those
/// CI runs.
pub fn existing(root: &Path) -> Vec<Existing> {
    let mut out: Vec<Existing> = Vec::new();
    let ci = ci_text(root);
    let mut add = |name: &str, run: String, from: &str| {
        if !out.iter().any(|e| e.run == run) {
            let toml = super::suggest::item(
                &id_of(name),
                &if name == from { name.to_string() } else { format!("{name} ({from})") },
                "command",
                &[("run", super::suggest::q(&run))],
                None,
            );
            let ci = in_ci(&ci, name, &run);
            out.push(Existing { name: name.into(), run, from: from.into(), ci, toml });
        }
    };
    let read = |f: &str| std::fs::read_to_string(root.join(f)).unwrap_or_default();
    let has = |f: &str| root.join(f).is_file();

    if has(".pre-commit-config.yaml") {
        add(
            "pre-commit hooks",
            "pre-commit run --from-ref origin/HEAD --to-ref HEAD".into(),
            ".pre-commit-config.yaml",
        );
    }

    // Python: the tools a pyproject configures or depends on, run through uv when it locks them.
    let py = read("pyproject.toml");
    let uv = if has("uv.lock") { "uv run " } else { "" };
    // Where a tool shows: its own file, or a section (`[tool.ty]`, `[tool.ty.rules]`) or a
    // dependency in the project's.
    let sign = |tool: &str, file: &'static str| {
        let section = [format!("[tool.{tool}]"), format!("[tool.{tool}.")];
        let project = section.iter().any(|s| py.lines().any(|l| l.starts_with(s))) || depends(&py, tool);
        if has(file) { Some(file) } else { project.then_some("pyproject.toml") }
    };
    let checkers =
        [("ty", "ty check", "ty.toml"), ("pyright", "pyright", "pyrightconfig.json"), ("mypy", "mypy .", "mypy.ini")];
    let shown: Vec<&ToolDef> = checkers.iter().filter(|c| sign(c.0, c.2).is_some()).filter_map(|c| def(c.0)).collect();
    // One of them: a section left from the one before says little.
    let used = in_use(root, &[String::new()], &shown).map(|t| t.name);
    for (tool, run, file) in
        checkers.into_iter().filter(|c| Some(c.0) == used).chain([("ruff", "ruff check", "ruff.toml")])
    {
        if let Some(from) = sign(tool, file) {
            add(tool, format!("{uv}{run}"), from);
        }
    }

    // JavaScript: the package's own lint and type-check scripts.
    if let Ok(pkg) = serde_json::from_str::<serde_json::Value>(&read("package.json")) {
        let pm = if has("pnpm-lock.yaml") {
            "pnpm"
        } else if has("yarn.lock") {
            "yarn"
        } else if has("bun.lock") || has("bun.lockb") {
            "bun run"
        } else {
            "npm run"
        };
        for s in ["lint", "typecheck", "type-check", "check", "format:check"] {
            if pkg["scripts"].get(s).is_some_and(|v| v.is_string()) {
                add(&format!("package.json `{s}`"), format!("{pm} {s}"), "package.json");
            }
        }
    }

    if has("Cargo.toml") {
        add("clippy", "cargo clippy --all-targets -- -D warnings".into(), "Cargo.toml");
    }
    for f in [".golangci.yml", ".golangci.yaml", ".golangci.toml"] {
        if has(f) {
            add("golangci-lint", "golangci-lint run".into(), f);
        }
    }

    // Make targets and the repository's own check scripts.
    let make = read("Makefile");
    for t in ["lint", "check", "typecheck"] {
        if make.lines().any(|l| l.starts_with(&format!("{t}:"))) {
            add(&format!("make {t}"), format!("make {t}"), "Makefile");
        }
    }
    let script = regex::Regex::new(r"^(check|lint|verify)[_-][\w.-]*\.(py|sh|js|ts|mjs)$").unwrap();
    for dir in [".", "scripts", "tools", "bin", "ci", ".github/scripts"] {
        let Ok(rd) = std::fs::read_dir(root.join(dir)) else { continue };
        let mut names: Vec<String> = rd
            .flatten()
            .filter(|e| e.path().is_file())
            .filter_map(|e| e.file_name().to_str().map(String::from))
            .filter(|n| script.is_match(n))
            .collect();
        names.sort();
        for n in names.into_iter().take(10) {
            let rel = if dir == "." { n.clone() } else { format!("{dir}/{n}") };
            let run = match n.rsplit('.').next() {
                Some("py") => format!("{}python {rel}", if uv.is_empty() { "" } else { "uv run " }),
                Some("sh") => format!("sh {rel}"),
                Some("ts") => format!("npx tsx {rel}"),
                _ => format!("node {rel}"),
            };
            add(&rel, run, &rel);
        }
    }
    out.sort_by_key(|e| !e.ci);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn offers_the_type_checker_the_project_uses() {
        let t = std::env::temp_dir().join(format!("gm-existing-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(t.join(".github/workflows")).unwrap();
        let py = |deps: &str| {
            let text = format!(
                "[project]\nname = \"shop\"\n[dependency-groups]\ndev = [{deps}]\n[tool.mypy]\nstrict = true\n[tool.ty.rules]\n[tool.ruff.lint]\nselect = [\"E\"]\n"
            );
            std::fs::write(t.join("pyproject.toml"), text).unwrap();
        };
        let ci = |run: &str| {
            let text = format!("# mypy .\njobs:\n  a:\n    steps:\n      - run: {run}\n");
            std::fs::write(t.join(".github/workflows/ci.yml"), text).unwrap();
        };
        let names = || super::existing(&t).into_iter().map(|e| (e.name, e.ci)).collect::<Vec<_>>();
        let toolchain = || {
            let tools = crate::toolchain::resolve(&t, &[("python".to_string(), 1)].into());
            tools.get("python", "typecheck").map(|r| r.tool.to_string()).unwrap()
        };
        let own = |v: &[(&str, bool)]| v.iter().map(|(n, c)| (n.to_string(), *c)).collect::<Vec<_>>();
        // Two leftover sections; a dependency; then what CI runs, first in the list.
        for (deps, run, want) in [
            ("", "pytest", own(&[("ty", false), ("ruff", false)])),
            ("\"mypy>=1\"", "pytest", own(&[("mypy", false), ("ruff", false)])),
            ("\"mypy>=1\"", "uv run ty check", own(&[("ty", true), ("ruff", false)])),
            ("\"ty\"", "uv run ruff check . && uv run mypy src", own(&[("mypy", true), ("ruff", true)])),
            ("", "ruff check", own(&[("ruff", true), ("ty", false)])),
        ] {
            py(deps);
            ci(run);
            assert_eq!(names(), want, "{deps} {run}");
            let used = want.iter().map(|w| w.0.clone()).find(|n| n != "ruff").unwrap();
            assert_eq!(toolchain(), used, "{deps} {run}");
        }
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn finds_the_repository_own_checks() {
        let t = std::env::temp_dir().join(format!("gm-existing-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(t.join("scripts")).unwrap();
        std::fs::write(t.join(".pre-commit-config.yaml"), "repos: []\n").unwrap();
        std::fs::write(
            t.join("pyproject.toml"),
            "[project]\nname = \"x\"\n[dependency-groups]\ndev = [\"ty>=0.0.1\", \"pytest\"]\n[tool.ruff]\nline-length = 100\n",
        )
        .unwrap();
        std::fs::write(t.join("uv.lock"), "").unwrap();
        std::fs::write(t.join("scripts/check_naming.py"), "").unwrap();
        std::fs::write(t.join("scripts/deploy.py"), "").unwrap();
        let found = super::existing(&t);
        let runs: Vec<&str> = found.iter().map(|e| e.run.as_str()).collect();
        assert_eq!(
            runs,
            vec![
                "pre-commit run --from-ref origin/HEAD --to-ref HEAD",
                "uv run ty check",
                "uv run ruff check",
                "uv run python scripts/check_naming.py"
            ]
        );
        let ids: Vec<&str> = found.iter().filter_map(|e| e.toml.lines().nth(1)).collect();
        assert_eq!(ids, vec!["id = \"pre-commit-hooks\"", "id = \"ty\"", "id = \"ruff\"", "id = \"check-naming\""]);
        // Each draft is a check `gm check` reads.
        let yaml: String = found.iter().map(|e| e.toml.as_str()).collect();
        let cfg = crate::checks::parse_toml(&yaml);
        assert!(cfg.errors.is_empty() && cfg.checks.len() == 4, "{yaml}\n{:?}", cfg.errors);
        assert_eq!(cfg.checks[0].params["run"], "pre-commit run --from-ref origin/HEAD --to-ref HEAD");
        std::fs::create_dir_all(t.join("empty")).unwrap();
        assert!(super::existing(&t.join("empty")).is_empty());
        std::fs::remove_dir_all(&t).unwrap();
    }
}
