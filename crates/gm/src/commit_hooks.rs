//! Whether the commit hooks a repository sets up run in a checkout.
//!
//! Git says nothing when they don't: a missing hooks folder or hook is no error, and the commit
//! goes through unchecked. This reads what the repository sets up (pre-commit, lefthook, husky)
//! and where git looks, and names the command that fixes it. gittem doesn't run it: git's
//! configuration is the person's.

use std::path::{Path, PathBuf};

use crate::git;
use crate::rules::Finding;
use crate::sysdetect::on_path;

const GIT_HOOKS: &[&str] = &[
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "post-rewrite",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub title: String,
    pub detail: String,
    /// The command that fixes it, run in the checkout.
    pub fix: String,
    /// The file that sets the hooks up, or git's configuration.
    pub file: String,
}

/// A tool the repository runs its hooks with.
struct Tool {
    file: String,
    /// The git hooks it sets up.
    hooks: Vec<String>,
    install: String,
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

fn tools(root: &Path) -> Vec<Tool> {
    let mut out = Vec::new();
    let first = |names: &[&str]| names.iter().find(|f| root.join(f).is_file()).map(|f| f.to_string());
    if let Some(file) = first(&[".pre-commit-config.yaml", ".pre-commit-config.yml", "prek.toml"]) {
        let types = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&read(&root.join(&file)))
            .ok()
            .and_then(|v| v.get("default_install_hook_types")?.as_sequence().cloned())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_else(|| vec!["pre-commit".to_string()]);
        let run = if read(&root.join("uv.lock")).contains("name = \"pre-commit\"") {
            "uv run pre-commit"
        } else if file == "prek.toml" || (!on_path("pre-commit") && on_path("prek")) {
            "prek"
        } else {
            "pre-commit"
        };
        out.push(Tool { file, hooks: types, install: format!("{run} install") });
    }
    if let Some(file) = first(&[
        "lefthook.yml",
        ".lefthook.yml",
        "lefthook.yaml",
        ".lefthook.yaml",
        "lefthook.toml",
        ".lefthook.toml",
        "lefthook.json",
        ".lefthook.json",
    ]) {
        let text = read(&root.join(&file));
        let sets = |h: &str| {
            text.lines().any(|l| {
                let name = l.strip_prefix('[').unwrap_or(l).trim_start_matches([' ', '"']);
                let top = !l.starts_with(' ') || file.ends_with(".json");
                top && name.strip_prefix(h).is_some_and(|r| r.starts_with([':', ']', '.', '"']))
            })
        };
        let hooks: Vec<String> = GIT_HOOKS.iter().filter(|h| sets(h)).map(|h| h.to_string()).collect();
        let install = if on_path("lefthook") { "lefthook install".into() } else { js_run(root, "lefthook install") };
        out.push(Tool { file, hooks, install });
    }
    let husky = root.join(".husky");
    if husky.is_dir() {
        let hooks = GIT_HOOKS.iter().filter(|h| husky.join(h).is_file()).map(|h| h.to_string()).collect::<Vec<_>>();
        let package: serde_json::Value = serde_json::from_str(&read(&root.join("package.json"))).unwrap_or_default();
        let prepare = package["scripts"]["prepare"].as_str().is_some_and(|s| s.contains("husky"));
        let install = if prepare { format!("{} run prepare", package_manager(root)) } else { js_run(root, "husky") };
        out.push(Tool { file: ".husky".into(), hooks, install });
    }
    out.retain(|t| !t.hooks.is_empty());
    out
}

fn package_manager(root: &Path) -> &'static str {
    [("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn"), ("bun.lock", "bun"), ("bun.lockb", "bun")]
        .into_iter()
        .find(|(f, _)| root.join(f).is_file())
        .map_or("npm", |(_, pm)| pm)
}

fn js_run(root: &Path, what: &str) -> String {
    match package_manager(root) {
        "npm" => format!("npx {what}"),
        "bun" => format!("bunx {what}"),
        pm => format!("{pm} exec {what}"),
    }
}

/// `core.hooksPath`, and whether it's this repository's setting (not every repository's).
fn hooks_path(root: &Path) -> Option<(String, bool)> {
    let v = git::read_trimmed(root, &["config", "--show-scope", "--get", "core.hooksPath"])?;
    let (scope, path) = v.split_once('\t')?;
    Some((path.to_string(), matches!(scope, "local" | "worktree")))
}

/// Why the hooks this checkout sets up don't run; empty when they do, or when it sets up none.
pub fn check(root: &Path) -> Vec<Problem> {
    // The folder git runs hooks from: `core.hooksPath`, else the one every worktree shares.
    let Some(dir) = git::read_trimmed(root, &["rev-parse", "--git-path", "hooks"]).map(|d| root.join(d)) else {
        return vec![];
    };
    let set = hooks_path(root);
    let tools = tools(root);
    let husky = tools.iter().find(|t| t.file == ".husky");
    if let Some((path, here)) = &set
        && !dir.is_dir()
    {
        let fix = match husky {
            Some(h) if path.contains(".husky") => h.install.clone(),
            _ if *here => "git config --unset core.hooksPath".to_string(),
            _ => "git config --global --unset core.hooksPath".to_string(),
        };
        return vec![Problem {
            title: format!("git runs no hooks here: `core.hooksPath` is `{path}`, which doesn't exist"),
            detail: "Commits go through without the repository's checks, and git doesn't say so.".into(),
            fix,
            file: "core.hooksPath".into(),
        }];
    }
    let mut out = Vec::new();
    let present = |h: &str| dir.join(h).is_file();
    for t in &tools {
        // husky's hooks run from its own folder; anything else that sets the same hooks is as good.
        let missing: Vec<&str> = t.hooks.iter().map(String::as_str).filter(|h| !present(h)).collect();
        if missing.is_empty() {
            continue;
        }
        let names = missing.iter().map(|h| format!("`{h}`")).collect::<Vec<_>>().join(", ");
        let (title, fix) = match &set {
            Some((path, here)) if t.file != ".husky" => (
                format!("{} sets up {names}, but git takes its hooks from `{path}`, which has none", t.file),
                if *here {
                    format!("git config --unset core.hooksPath && {}", t.install)
                } else {
                    format!("add {names} to {path} (it's set for all your repositories) that runs the tool")
                },
            ),
            _ => (
                format!(
                    "{} sets up {names}, and {} installed",
                    t.file,
                    if missing.len() == 1 { "it isn't" } else { "they aren't" }
                ),
                t.install.clone(),
            ),
        };
        out.push(Problem {
            title,
            detail: "Commits go through without the repository's checks, and git doesn't say so.".into(),
            fix,
            file: t.file.clone(),
        });
    }
    for h in GIT_HOOKS.iter().filter(|h| present(h)) {
        let file = dir.join(h);
        let install = tools.iter().find(|t| t.hooks.iter().any(|x| x == h)).map(|t| t.install.clone());
        if !executable(&file) {
            // Only the hooks the repository sets up: git's own samples and leftovers don't matter.
            if install.is_some() {
                out.push(Problem {
                    title: format!("git skips the `{h}` hook: {} isn't executable", file.display()),
                    detail: "Commits go through without the repository's checks.".into(),
                    fix: format!("chmod +x '{}'", file.display()),
                    file: h.to_string(),
                });
            }
        } else if let Some(gone) = interpreter(&read(&file)).filter(|i| !i.path.exists() && !i.has_fallback()) {
            out.push(Problem {
                title: format!("the `{h}` hook can't run: it needs {}, which is gone", gone.path.display()),
                detail: "Every worktree shares this hook, so commits fail in all of them until it's installed again."
                    .into(),
                fix: install.unwrap_or_else(|| "pre-commit install".into()),
                file: h.to_string(),
            });
        }
    }
    out
}

#[cfg(unix)]
fn executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}
#[cfg(not(unix))]
fn executable(_: &Path) -> bool {
    true
}

/// The program an installed hook runs by its path.
struct Interpreter {
    path: PathBuf,
    /// The command the hook tries when that path is gone.
    fallback: Option<&'static str>,
}

impl Interpreter {
    fn has_fallback(&self) -> bool {
        self.fallback.is_some_and(on_path)
    }
}

/// pre-commit writes the Python that installed it into the hook, prek its own path; both look on
/// PATH when that is gone. A script's first line can name one too.
fn interpreter(hook: &str) -> Option<Interpreter> {
    let value = |l: &str, key: &str| l.trim().strip_prefix(key).map(|v| v.trim_matches(['"', '\'']).to_string());
    let absolute = |p: String, fallback| {
        let path = PathBuf::from(p);
        path.is_absolute().then_some(Interpreter { path, fallback })
    };
    let first = hook.lines().next()?.strip_prefix("#!").and_then(|l| l.split_whitespace().next());
    if let Some(i) = first
        .and_then(|p| absolute(p.to_string(), None))
        .filter(|i| !i.path.starts_with("/usr") && !i.path.starts_with("/bin"))
    {
        return Some(i);
    }
    hook.lines().find_map(|l| {
        value(l, "INSTALL_PYTHON=")
            .and_then(|p| absolute(p, Some("pre-commit")))
            .or_else(|| value(l, "PREK=").and_then(|p| absolute(p, Some("prek"))))
    })
}

/// The hooks that stop working in every checkout when the worktree at `path` goes: they run a
/// program from it. Said before it's removed, with what to do.
pub fn lost_with(main: &Path, path: &Path) -> Vec<String> {
    let Some(dir) = git::read_trimmed(main, &["rev-parse", "--git-path", "hooks"]).map(|d| main.join(d)) else {
        return vec![];
    };
    // The program is often a link to one outside: its folder says where it lives.
    let inside = |p: &Path| {
        p.starts_with(path) || p.parent().and_then(|d| d.canonicalize().ok()).is_some_and(|d| d.starts_with(path))
    };
    let install = tools(main).into_iter().next().map_or_else(|| "pre-commit install".into(), |t| t.install);
    GIT_HOOKS
        .iter()
        .filter(|h| interpreter(&read(&dir.join(h))).is_some_and(|i| inside(&i.path) && !i.has_fallback()))
        .map(|h| {
            format!(
                "git's `{h}` hook, which every checkout shares, ran a program from this worktree: commits fail until you run `{install}` in {}",
                main.display()
            )
        })
        .collect()
}

/// For the Agent context page: the hooks of the project's checkout.
pub fn findings(root: &Path) -> Vec<Finding> {
    check(root)
        .into_iter()
        .map(|p| Finding {
            kind: "hooks".into(),
            severity: "warning".into(),
            scope: String::new(),
            title: p.title,
            detail: format!("{} To fix it: `{}`.", p.detail, p.fix),
            present_in: vec![p.file],
            missing_for: vec![],
            missing_files: vec![],
            rules: vec![],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> PathBuf {
        let d = std::env::temp_dir().join(format!("gm-hooks-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        let d = d.canonicalize().unwrap();
        git::run(&d, &["init", "-q"]).unwrap();
        // The person's own core.hooksPath, set for every repository, isn't the test's.
        git::run(&d, &["config", "core.hooksPath", ".git/hooks"]).unwrap();
        d
    }

    fn write(d: &Path, p: &str, text: &str) {
        let p = d.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn titles(d: &Path) -> Vec<String> {
        check(d).into_iter().map(|p| p.title).collect()
    }

    #[test]
    fn a_hooks_folder_that_is_missing_or_lacks_the_hooks() {
        let d = repo();
        assert!(check(&d).is_empty(), "no hooks set up");
        git::run(&d, &["config", "core.hooksPath", "tools/hooks"]).unwrap();
        let p = check(&d);
        assert_eq!(p[0].title, "git runs no hooks here: `core.hooksPath` is `tools/hooks`, which doesn't exist");
        assert_eq!(p[0].fix, "git config --unset core.hooksPath");
        write(&d, "tools/hooks/pre-push", "#!/bin/sh\n");
        assert!(check(&d).is_empty(), "its own hooks folder");
        write(&d, "lefthook.yml", "pre-commit:\n  commands: {}\npre-push:\n  commands: {}\n");
        let p = check(&d);
        assert_eq!(
            p[0].title,
            "lefthook.yml sets up `pre-commit`, but git takes its hooks from `tools/hooks`, which has none"
        );
        assert!(p[0].fix.starts_with("git config --unset core.hooksPath && "), "{}", p[0].fix);
        write(&d, "tools/hooks/pre-commit", "#!/bin/sh\nlefthook run pre-commit\n");
        assert!(check(&d).is_empty());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn hooks_that_were_never_installed() {
        let d = repo();
        git::run(&d, &["config", "core.hooksPath", ".husky/_"]).unwrap();
        write(&d, ".husky/pre-commit", "pnpm test\n");
        write(&d, "pnpm-lock.yaml", "");
        write(&d, "package.json", r#"{"scripts":{"prepare":"husky"}}"#);
        let p = check(&d);
        assert_eq!((p.len(), p[0].fix.as_str()), (1, "pnpm run prepare"), "{p:?}");
        write(&d, ".husky/_/pre-commit", "#!/usr/bin/env sh\n");
        assert!(check(&d).is_empty());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn an_installed_hook_whose_python_is_gone() {
        let d = repo();
        write(&d, ".pre-commit-config.yaml", "default_install_hook_types: [pre-commit, commit-msg]\nrepos: []\n");
        write(&d, ".git/hooks/commit-msg", "#!/bin/sh\n");
        assert!(titles(&d)[0].contains("sets up `pre-commit`"), "{:?}", titles(&d));
        let hook = |python: &Path| format!("#!{}\nimport sys\n", python.display());
        let gone = d.join("wt/.venv/bin/python");
        write(&d, ".git/hooks/pre-commit", &hook(&gone));
        assert_eq!(
            titles(&d),
            [format!("the `pre-commit` hook can't run: it needs {}, which is gone", gone.display())]
        );
        write(&d, "wt/.venv/bin/python", "");
        assert!(check(&d).is_empty());
        assert_eq!(lost_with(&d, &d.join("wt")).len(), 1);
        assert!(lost_with(&d, &d.join("other")).is_empty());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn reads_the_program_an_installed_hook_runs() {
        let pc = "#!/usr/bin/env bash\n# File generated by pre-commit\nINSTALL_PYTHON=/src/wt/.venv/bin/python\nARGS=(hook-impl)\n";
        let i = interpreter(pc).unwrap();
        assert_eq!((i.path.to_str().unwrap(), i.fallback), ("/src/wt/.venv/bin/python", Some("pre-commit")));
        let prek = interpreter("#!/bin/sh\nPREK=\"/opt/x/prek\"\n").unwrap();
        assert_eq!((prek.path.to_str().unwrap(), prek.fallback), ("/opt/x/prek", Some("prek")));
        assert!(interpreter("#!/bin/sh\necho hi\n").is_none());
    }
}
