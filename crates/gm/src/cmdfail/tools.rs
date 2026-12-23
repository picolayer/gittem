//! Failures about the tools a command runs: a program that's in the project's own environment, a
//! package that isn't installed yet, another package manager than the repository's.

use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use super::{Failure, Hint, re};

const LOCKS: &[(&str, &str)] = &[
    ("pnpm-lock.yaml", "pnpm"),
    ("yarn.lock", "yarn"),
    ("bun.lock", "bun"),
    ("bun.lockb", "bun"),
    ("package-lock.json", "npm"),
];

/// The package manager of a folder's JavaScript, by the nearest lockfile above it: its name and
/// the lockfile's path. None when two lockfiles there disagree.
pub(super) fn manager_of(root: &Path, dir: &str) -> Option<(&'static str, String)> {
    let mut at = root.join(dir);
    loop {
        let here: Vec<_> = LOCKS.iter().filter(|(l, _)| at.join(l).is_file()).collect();
        if let Some((lock, name)) = here.first() {
            let rel = at.strip_prefix(root).unwrap_or(&at).join(lock);
            return here.iter().all(|(_, n)| n == name).then(|| (*name, rel.display().to_string()));
        }
        if at == root || !at.pop() {
            return None;
        }
    }
}

/// How the repository runs Python programs in its environment, from `dir` up.
fn python_runner(f: &Failure) -> Option<(&'static str, String)> {
    f.up().find_map(|d| {
        let has = |n: &str| d.join(n).is_file();
        let lock = if has("uv.lock") {
            ("uv run", "uv.lock")
        } else if has("poetry.lock") {
            ("poetry run", "poetry.lock")
        } else if has("pdm.lock") {
            ("pdm run", "pdm.lock")
        } else {
            return None;
        };
        Some((lock.0, Path::new(&f.rel(d)).join(lock.1).display().to_string()))
    })
}

/// The program a shell or a runner didn't find.
fn not_found(f: &Failure) -> Option<String> {
    static RES: OnceLock<Vec<Regex>> = OnceLock::new();
    let res = RES.get_or_init(|| {
        [
            r"command not found: ([\w.+-]+)",
            r"(?:^|[\s:])([\w.+-]+): (?:command )?not found$",
            r"^env: ['‘]?([\w.+-]+)['’]?: No such file or directory",
            r#"exec: "([\w.+-]+)": executable file not found"#,
            r"spawn ([\w.+-]+) ENOENT",
            r"Failed to spawn: `([\w.+-]+)`",
        ]
        .iter()
        .map(|p| Regex::new(p).unwrap())
        .collect()
    });
    f.lines.iter().find_map(|l| res.iter().find_map(|r| r.captures(l))).map(|c| c[1].to_string())
}

/// A program that isn't on the PATH: where this repository or this machine has it.
pub(super) fn program(f: &Failure) -> Option<Hint> {
    let name = not_found(f)?;
    let args = f.running(&name).map(|c| c[1..].iter().map(|a| crate::impact::shell_quote(a)).collect::<Vec<_>>());
    let line = |start: &str| {
        let args = args.as_ref().filter(|a| a.iter().map(String::len).sum::<usize>() < 80);
        std::iter::once(start).chain(args.into_iter().flatten().map(String::as_str)).collect::<Vec<_>>().join(" ")
    };
    let hint = |text: String, why: &str| Some(Hint::new("program", &name, text, why));
    for d in f.up() {
        if d.join("node_modules/.bin").join(&name).exists() {
            let run = match manager_of(&f.root, &f.rel(d)) {
                Some(("pnpm", _)) => "pnpm exec",
                Some(("yarn", _)) => "yarn",
                Some(("bun", _)) => "bunx",
                _ => "npx",
            };
            return hint(
                format!("`{name}` is installed in the project, not on the PATH: `{}`.", line(&format!("{run} {name}"))),
                "it's in node_modules/.bin",
            );
        }
        if d.join(".venv/bin").join(&name).exists() {
            let run = match python_runner(f) {
                Some((r, _)) => format!("{r} {name}"),
                None => d.join(".venv/bin").join(&name).display().to_string(),
            };
            return hint(
                format!("`{name}` is in the project's virtual environment, not on the PATH: `{}`.", line(&run)),
                "it's in .venv/bin",
            );
        }
    }
    if let Some((run, lock)) = python_runner(f) {
        let locked = || {
            let text = std::fs::read_to_string(f.root.join(&lock)).unwrap_or_default();
            text.contains(&format!("name = \"{name}\""))
        };
        // It did run through the environment: the group or extra that has it isn't installed.
        if f.running(run.split(' ').next().unwrap_or(run)).is_some() {
            return (lock.ends_with("uv.lock") && locked())
                .then(|| {
                    let text = format!("`{name}` is locked, but its group or extra isn't installed: `uv sync --all-groups --all-extras`.");
                    hint(text, &format!("`{lock}` has it"))
                })
                .flatten();
        }
        if matches!(name.as_str(), "python" | "python3") || locked() {
            return hint(
                format!(
                    "This project's Python tools run through its environment: `{}`.",
                    line(&format!("{run} {name}"))
                ),
                &format!("`{lock}` is its lockfile"),
            );
        }
    }
    // Not installed yet: a package.json here asks for it.
    for d in f.up() {
        if !d.join("node_modules").exists() && asks_for(d, &name) {
            return Some(install(f, d, &format!("`{name}` is a dependency of this package, and")));
        }
    }
    if name == "python" && crate::sysdetect::on_path("python3") {
        return hint(format!("This machine has `python3`, no `python`: `{}`.", line("python3")), "found on the PATH");
    }
    let dir = crate::toolchain::user_tool_dirs().into_iter().find(|d| d.join(&name).is_file())?;
    let at = dir.join(&name).display().to_string();
    hint(format!("`{name}` is installed at `{at}`, which isn't on this shell's PATH: use that path."), "found there")
}

/// Whether a folder's package.json lists the package.
fn asks_for(dir: &Path, package: &str) -> bool {
    let text = std::fs::read_to_string(dir.join("package.json")).unwrap_or_default();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    ["dependencies", "devDependencies", "optionalDependencies"].iter().any(|k| v[*k].get(package).is_some())
}

fn install(f: &Failure, dir: &Path, what: &str) -> Hint {
    let rel = f.rel(dir);
    let (pm, _) = manager_of(&f.root, &rel).unwrap_or(("npm", String::new()));
    let text = format!("{what} its packages aren't installed in this checkout: `{}{pm} install`.", f.cd(&rel));
    Hint::new("install", &rel, text, "a new worktree starts without node_modules")
}

/// A package an import didn't find, that the project asks for.
pub(super) fn package(f: &Failure) -> Option<Hint> {
    static JS: OnceLock<Regex> = OnceLock::new();
    static PY: OnceLock<Regex> = OnceLock::new();
    let js = re(
        &JS,
        r"(?:Cannot find|Can't resolve|Could not resolve) (?:module |package )?['\x22]((?:@[^/'\x22.]+/)?[^/'\x22.][^/'\x22]*)",
    );
    if let Some(c) = f.find(js) {
        let name = &c[1];
        for d in f.up() {
            if asks_for(d, name) && !d.join("node_modules").join(name).exists() {
                return Some(install(f, d, &format!("`package.json` lists `{name}`, but")));
            }
        }
    }
    if f.lines.iter().any(|l| l.contains("node_modules missing")) {
        let d = f.up().find(|d| d.join("package.json").is_file() && !d.join("node_modules").exists())?;
        return Some(install(f, d, "This package's scripts need its dependencies, and"));
    }
    let c = f.find(re(&PY, r"No module named '?([A-Za-z0-9_]+)"))?;
    let name = c[1].to_string();
    let run = f.commands.iter().find(|c| {
        let p = c[0].rsplit('/').next().unwrap_or("");
        p.starts_with("python") || p == "pytest"
    })?;
    // Its own code, imported from another folder than the one that holds it.
    let own = |d: &Path| d.join(&name).join("__init__.py").is_file() || d.join(format!("{name}.py")).is_file();
    if f.dir != f.root && own(&f.root) {
        let text = format!("`{name}` is this repository's own, at its top: run it in `{}`.", f.root.display());
        return Some(Hint::new("package", &name, text, "Python imports from the folder it runs in"));
    }
    let (runner, lock) = python_runner(f)?;
    let text = format!(
        "Python ran outside the project's environment: `{runner} {}`.",
        run.iter().take(6).map(|w| crate::impact::shell_quote(w)).collect::<Vec<_>>().join(" ")
    );
    Some(Hint::new("package", runner, text, &format!("`{lock}` is its lockfile")))
}

/// Another package manager than the one the repository locks its packages with.
pub(super) fn manager(f: &Failure) -> Option<Hint> {
    let (used, cmd) = ["npm", "yarn", "pnpm", "bun"].iter().find_map(|m| Some((*m, f.running(m)?)))?;
    if cmd.iter().any(|a| {
        matches!(a.as_str(), "-g" | "--global" | "-v" | "--version" | "view" | "config" | "--prefix" | "-C" | "--dir")
    }) {
        return None;
    }
    let (wants, lock) = manager_of(&f.root, &f.rel(&f.dir))?;
    if wants == used {
        return None;
    }
    let text = format!("This package is managed with {wants}, not {used}: run the same through `{wants}`.");
    Some(Hint::new("manager", wants, text, &format!("`{lock}` is its lockfile")))
}
