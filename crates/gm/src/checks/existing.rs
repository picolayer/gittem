//! The checks a repository already runs without gittem: pre-commit hooks, type checkers, linters,
//! package scripts and its own check scripts. Named when `.gittem/checks.yaml` is missing, so "no
//! checks configured" doesn't read as a pass, each with a draft `kind: command` check that runs it
//! (`gm verify` runs those, with CI's steps).

use std::path::Path;

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Existing {
    /// What it is, e.g. `ty`, `pre-commit hooks`, `scripts/check_naming.py`.
    pub name: String,
    /// The command that runs it from the repository root.
    pub run: String,
    /// The file it was found in.
    pub from: String,
    /// A `kind: command` check that runs it, to paste under `checks:` in `.gittem/checks.yaml`.
    pub yaml: String,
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

/// The repository's own checks, from its top-level config files and script folders.
pub fn existing(root: &Path) -> Vec<Existing> {
    let mut out: Vec<Existing> = Vec::new();
    let mut add = |name: &str, run: String, from: &str| {
        if !out.iter().any(|e| e.run == run) {
            let yaml = super::suggest::item(
                &id_of(name),
                &if name == from { name.to_string() } else { format!("{name} ({from})") },
                "command",
                &[("run", super::suggest::q(&run))],
                None,
            );
            out.push(Existing { name: name.into(), run, from: from.into(), yaml });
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
    let dep = |tool: &str| {
        py.contains(&format!("[tool.{tool}]"))
            || regex::Regex::new(&format!(r#"["']{tool}(\s*[<>=~!\[;]|["'])"#)).is_ok_and(|r| r.is_match(&py))
    };
    for (tool, run, file) in [
        ("ty", "ty check", "ty.toml"),
        ("mypy", "mypy .", "mypy.ini"),
        ("pyright", "pyright", "pyrightconfig.json"),
        ("ruff", "ruff check", "ruff.toml"),
    ] {
        if has(file) {
            add(tool, format!("{uv}{run}"), file);
        } else if dep(tool) {
            add(tool, format!("{uv}{run}"), "pyproject.toml");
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
    out
}

#[cfg(test)]
mod tests {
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
        let ids: Vec<&str> = found.iter().filter_map(|e| e.yaml.lines().next()).collect();
        assert_eq!(ids, vec!["- id: pre-commit-hooks", "- id: ty", "- id: ruff", "- id: check-naming"]);
        // Each draft is a check `gm check` reads.
        let yaml: String = found.iter().flat_map(|e| e.yaml.lines().map(|l| format!("  {l}\n"))).collect();
        let cfg = crate::checks::parse(&format!("checks:\n{yaml}"));
        assert!(cfg.errors.is_empty() && cfg.checks.len() == 4, "{yaml}\n{:?}", cfg.errors);
        assert_eq!(cfg.checks[0].params["run"], "pre-commit run --from-ref origin/HEAD --to-ref HEAD");
        std::fs::create_dir_all(t.join("empty")).unwrap();
        assert!(super::existing(&t.join("empty")).is_empty());
        std::fs::remove_dir_all(&t).unwrap();
    }
}
