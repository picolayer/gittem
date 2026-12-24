//! Running the selection: the paths and shell command a run hands the test runner, each
//! ecosystem's test commands, the package (nearest manifest) owning a file, and the folders
//! pytest collects from.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::{ImpactReport, Package};

/// What an affected-tests run executes, recorded on the job.
#[derive(Debug, Clone, Serialize)]
pub struct Selection {
    pub base: Option<String>,
    pub base_sha: Option<String>,
    /// Why that base (when gm picked it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_reason: Option<String>,
    pub rev: Option<String>,
    pub changed_files: usize,
    /// Test paths run (files, or directories for a changed conftest.py); 0 on a full run.
    pub tests: usize,
    pub tests_total: usize,
    pub full_suite: Option<String>,
    pub uncovered: usize,
    /// Changes whose tests couldn't be told (`ImpactReport::unfollowed`).
    pub unfollowed: Vec<String>,
    pub analyze_ms: u64,
}

impl ImpactReport {
    pub fn selection(&self, run: &[String]) -> Selection {
        Selection {
            base: self.base.base.clone(),
            base_sha: self.base.base_sha.clone(),
            base_reason: self.base.reason.clone(),
            rev: self.rev.clone(),
            changed_files: self.changed.len(),
            tests: if self.full_suite.is_some() { 0 } else { run.len() },
            tests_total: self.tests_total,
            full_suite: self.full_suite.clone(),
            uncovered: self.uncovered.len(),
            unfollowed: self.unfollowed.clone(),
            analyze_ms: self.duration_ms,
        }
    }

    /// What couldn't be followed to its tests, in words for the end of a sentence.
    pub fn unfollowed_note(&self) -> Option<String> {
        let shown = self.unfollowed.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        let more = match self.unfollowed.len() {
            0 => return None,
            n if n > 3 => format!(" and {} more", n - 3),
            _ => String::new(),
        };
        Some(format!("couldn't tell what uses {shown}{more}: run the tests that cover it yourself"))
    }

    /// The tests that load the changed code and aren't selected, in words. Nothing when the whole
    /// suite runs, or when tests further away are already said to be left out.
    pub fn loaded_note(&self) -> Option<String> {
        let silent = self.loaded == 0 || self.full_suite.is_some() || self.further.is_some();
        (!silent).then(|| {
            format!(
                "{} more test file(s) load the changed code, and none was seen to use what changed: \
                 the full suite tells for sure",
                self.loaded
            )
        })
    }

    /// Paths to hand a test runner: selected test files that exist (in the commit's tree, for a
    /// graph of one), with a changed non-root conftest.py standing for its whole directory.
    pub fn runnable_tests(&self, root: &Path) -> Vec<String> {
        let mut out: BTreeSet<String> = BTreeSet::new();
        for t in &self.tests {
            let name = t.rsplit('/').next().unwrap_or(t);
            if name == "conftest.py" {
                if let Some((dir, _)) = t.rsplit_once('/') {
                    out.insert(format!("{dir}/"));
                }
            } else if name != "__init__.py" && (self.tree.is_some() || root.join(t).is_file()) {
                out.insert(t.clone());
            }
        }
        // A directory covers the files inside it.
        let dirs: Vec<String> = out.iter().filter(|p| p.ends_with('/')).cloned().collect();
        out.retain(|p| p.ends_with('/') || !dirs.iter().any(|d| p.starts_with(d.as_str())));
        out.into_iter().collect()
    }

    /// The shell command that runs the selection. With a `template`, `{tests}` becomes the
    /// selected paths (nothing on a full-suite run, so the runner uses its own defaults);
    /// without one, the suggested per-ecosystem commands run in turn and the first failure's
    /// code is the result. None when no test is affected.
    pub fn test_command(&self, root: &Path, template: Option<&str>) -> Option<String> {
        let run = self.runnable_tests(root);
        if let Some(t) = template.filter(|t| !t.trim().is_empty()) {
            if !t.contains("{tests}") {
                return Some(t.to_string());
            }
            let args = if self.full_suite.is_some() {
                String::new()
            } else if run.is_empty() {
                return None;
            } else {
                run.iter().map(|p| path_arg(t, p)).collect::<Vec<_>>().join(" ")
            };
            return Some(t.replace("{tests}", &args).trim().to_string());
        }
        let cmds: Vec<String> = if self.full_suite.is_some() {
            let mut c: Vec<String> = Vec::new();
            if self.tests_total > 0 && (root.join("pyproject.toml").exists() || root.join("pytest.ini").exists()) {
                c.push("pytest".into());
            }
            c.extend(self.packages.iter().filter_map(|p| p.command.clone()).filter(|x| !x.starts_with("pytest")));
            c
        } else if run.is_empty() {
            // No test files, but packages whose tests live in their code (Rust, Go) or run whole.
            self.commands.iter().filter(|c| !c.starts_with("pytest")).cloned().collect()
        } else {
            self.commands.clone()
        };
        if cmds.is_empty() {
            return None;
        }
        if cmds.len() == 1 && !cmds[0].starts_with("pytest") {
            return Some(cmds[0].clone());
        }
        // pytest exits 5 when a selection collects no tests: not a failure here.
        let mut s = String::from("rc=0");
        for c in &cmds {
            if c.starts_with("pytest") {
                s.push_str(&format!("; {c} || {{ r=$?; [ $r -eq 5 ] || [ $rc -ne 0 ] || rc=$r; }}"));
            } else {
                s.push_str(&format!("; {c} || {{ r=$?; [ $rc -ne 0 ] || rc=$r; }}"));
            }
        }
        s.push_str("; exit $rc");
        Some(s)
    }
}

/// The folders pytest collects from by default (`testpaths` in pyproject.toml, pytest.ini,
/// tox.ini or setup.cfg), each ending in `/`. None when no config names them.
pub(super) fn pytest_testpaths(root: &Path) -> Option<Vec<String>> {
    let v: Vec<String> = pytest_option(root, "testpaths")?
        .into_iter()
        .map(|d| d.trim().trim_start_matches("./").trim_end_matches('/').to_string())
        .filter(|d| !d.is_empty() && !d.contains('*'))
        .map(|d| format!("{d}/"))
        .collect();
    (!v.is_empty()).then_some(v)
}

/// A list option of pytest's config (`testpaths`, `python_files`), from pyproject.toml,
/// pytest.ini, tox.ini or setup.cfg, as pytest reads them. None when no config sets it.
pub(super) fn pytest_option(root: &Path, key: &str) -> Option<Vec<String>> {
    let some = |v: Vec<String>| (!v.is_empty()).then_some(v);
    if let Ok(t) = std::fs::read_to_string(root.join("pyproject.toml"))
        && let Ok(v) = t.parse::<toml::Table>()
    {
        let tp = v
            .get("tool")
            .and_then(|t| t.get("pytest"))
            .and_then(|p| p.get("ini_options").or(Some(p)))
            .and_then(|o| o.get(key));
        match tp {
            Some(toml::Value::Array(a)) => {
                return some(a.iter().filter_map(|x| x.as_str().map(String::from)).collect());
            }
            Some(toml::Value::String(s)) => return some(s.split_whitespace().map(String::from).collect()),
            _ => {}
        }
    }
    for (file, section) in [("pytest.ini", "[pytest]"), ("tox.ini", "[pytest]"), ("setup.cfg", "[tool:pytest]")] {
        let Ok(t) = std::fs::read_to_string(root.join(file)) else { continue };
        let mut inside = false;
        let mut found: Option<Vec<String>> = None;
        for line in t.lines() {
            let l = line.trim();
            if l.starts_with('[') {
                if found.is_some() {
                    break;
                }
                inside = l == section;
                continue;
            }
            if !inside {
                continue;
            }
            if let Some(f) = found.as_mut() {
                // Continuation lines are indented.
                if line.starts_with(|c: char| c.is_whitespace()) && !l.is_empty() {
                    f.extend(l.split_whitespace().map(String::from));
                    continue;
                }
                break;
            }
            if let Some((k, v)) = l.split_once('=')
                && k.trim() == key
            {
                found = Some(v.split_whitespace().map(String::from).collect());
            }
        }
        if let Some(f) = found {
            return some(f);
        }
    }
    None
}

/// One command of the plan: what it runs, and why.
#[derive(Debug, Clone, Serialize)]
pub struct Planned {
    pub command: String,
    /// The package it tests (its folder, `.` for the root), when it is one package's.
    pub package: Option<String>,
    /// The test files it runs; empty when it runs a whole package.
    pub tests: Vec<String>,
    /// Why it runs: the reason chain of its most relevant test, or what changed in the package.
    pub why: String,
}

fn rel_to(dir: &str, f: &str) -> String {
    if dir.is_empty() { f.to_string() } else { f.strip_prefix(&format!("{dir}/")).unwrap_or(f).to_string() }
}

fn args(dir: &str, tests: &[&String]) -> String {
    tests.iter().map(|t| shell_quote(&rel_to(dir, t))).collect::<Vec<_>>().join(" ")
}

/// A path as `cmd` takes it. jest and Playwright read one as a regular expression, in which the
/// `[slug]` and `(group)` of a Next.js route match something else.
fn path_arg(cmd: &str, path: &str) -> String {
    let runs = |name: &str| cmd.split_whitespace().any(|w| w == name || w.ends_with(&format!("/{name}")));
    if !(runs("jest") && !cmd.contains("--runTestsByPath") || runs("playwright")) {
        return shell_quote(path);
    }
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if "[](){}+*?^$|".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    shell_quote(&out)
}

/// Whether a runner that was given files says that it found no test in them: jest and vitest
/// exit with 0 then, told to by `--passWithNoTests`.
pub(crate) fn found_none(output: &str) -> bool {
    ["No tests found, exiting with code 0", "No test files found, exiting with code 0"]
        .iter()
        .any(|m| output.contains(m))
}

/// Why a command over `tests` runs: how many, and the reason chain of the first.
fn tests_why(tests: &[&String], why: &dyn Fn(&str) -> String) -> String {
    match tests {
        [] => String::new(),
        [t] => why(t),
        [t, ..] => format!("{} test files; the first: {}", tests.len(), why(t)),
    }
}

/// Test commands: the project's own command for a package (`test.commands`), pytest with the
/// selected Python test files, `dotnet test` filtered to the selected classes, a JS package's
/// vitest or jest script with its selected test files, a Rust crate's own test command when its
/// code is changed or affected, and `go test` on the Go packages the change reaches. `tests` are the runnable selected tests; `why`
/// gives a test's reason chain.
pub(super) fn commands_for(
    tests: &BTreeSet<String>,
    packages: &[Package],
    pk: &mut Packages,
    own: &BTreeMap<String, String>,
    why: &dyn Fn(&str) -> String,
) -> Vec<Planned> {
    let mut out: Vec<Planned> = Vec::new();
    // The project's own commands first: the tests of each package that has one.
    let mut by_own: BTreeMap<String, Vec<&String>> = BTreeMap::new();
    let mut rest: Vec<&String> = Vec::new();
    for t in tests {
        let owner = pk.owner(t);
        let key = owner.as_deref().map(|d| if d.is_empty() { "." } else { d }).unwrap_or(".");
        // The nearest package with a command of its own, or the root's.
        let hit = own
            .keys()
            .filter(|k| *k == "." || key == k.as_str() || key.starts_with(&format!("{k}/")))
            .max_by_key(|k| k.len());
        match hit {
            Some(k) => by_own.entry(k.clone()).or_default().push(t),
            None => rest.push(t),
        }
    }
    for (dir, ts) in &by_own {
        let d = if dir == "." { "" } else { dir.as_str() };
        let paths: Vec<String> = ts.iter().map(|t| path_arg(&own[dir], &rel_to(d, t))).collect();
        let cmd = own[dir].replace("{tests}", &paths.join(" "));
        out.push(Planned {
            command: cmd.trim().to_string(),
            package: Some(dir.clone()),
            tests: ts.iter().map(|t| t.to_string()).collect(),
            why: tests_why(ts, why),
        });
    }
    let py: Vec<&String> = rest.iter().copied().filter(|t| t.ends_with(".py")).collect();
    if !py.is_empty() {
        out.push(Planned {
            command: format!("pytest {}", args("", &py)),
            package: None,
            tests: py.iter().map(|t| t.to_string()).collect(),
            why: tests_why(&py, why),
        });
    }
    // C#: `dotnet test` per test project, filtered to the selected test classes (file name = class
    // name by convention); the whole project when the selection is large.
    let mut cs: BTreeMap<String, Vec<&String>> = BTreeMap::new();
    for t in rest.iter().copied().filter(|t| t.ends_with(".cs")) {
        if let Some(d) = pk.owner(t) {
            cs.entry(d).or_default().push(t);
        }
    }
    for (dir, ts) in cs {
        let Some(m) = pk.manifest(&dir) else { continue };
        let Some(base) = m.command.clone().filter(|_| m.kind == "dotnet-test") else { continue };
        let classes: BTreeSet<String> =
            ts.iter().map(|t| t.rsplit('/').next().unwrap_or(t).trim_end_matches(".cs").to_string()).collect();
        let command = if classes.len() > 60 {
            base
        } else {
            let filter = classes.iter().map(|c| format!("FullyQualifiedName~{c}")).collect::<Vec<_>>().join("|");
            format!("{base} --filter {}", shell_quote(&filter))
        };
        out.push(Planned {
            command,
            package: Some(dir.clone()),
            tests: ts.iter().map(|t| t.to_string()).collect(),
            why: tests_why(&ts, why),
        });
    }
    // JS: a package whose test script is one vitest or jest command runs just its selected test
    // files; any other script runs whole.
    let mut js: BTreeMap<String, Vec<&String>> = BTreeMap::new();
    for t in rest
        .iter()
        .copied()
        .filter(|t| [".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"].iter().any(|e| t.ends_with(e)))
    {
        if let Some(d) = pk.owner(t) {
            js.entry(d).or_default().push(t);
        }
    }
    for p in packages.iter().filter(|p| p.kind == "npm") {
        let (Some(cmd), Some(ts)) = (&p.command, js.get(&p.dir)) else { continue };
        let (command, tests, why) = match pk.js_runner(&p.dir) {
            Some(runner) => {
                let mut a = args(&p.dir, ts);
                if runner == "jest" {
                    a = format!("--runTestsByPath {a}");
                }
                if runner == "vitest-watch" {
                    a.push_str(" --run");
                }
                a.push_str(" --passWithNoTests");
                let command = if pk.pm == "npm" { format!("{cmd} -- {a}") } else { format!("{cmd} {a}") };
                (command, ts.iter().map(|t| t.to_string()).collect(), tests_why(ts, why))
            }
            None => (
                cmd.clone(),
                vec![],
                format!(
                    "the whole package: its test script isn't one vitest or jest command (set `test.commands` for `{}` in gittem.toml to run only the selected files); {}",
                    if p.dir.is_empty() { "." } else { &p.dir },
                    tests_why(ts, why)
                ),
            ),
        };
        if !out.iter().any(|o| o.command == command) {
            out.push(Planned { command, package: Some(p.dir.clone()), tests, why });
        }
    }
    for p in packages.iter().filter(|p| matches!(p.kind.as_str(), "cargo" | "go")) {
        if p.kind == "go"
            && let Some(planned) = pk.go.get(&p.dir).and_then(|g| super::go::command(&p.dir, g))
        {
            out.push(planned);
            continue;
        }
        let Some(cmd) = &p.command else { continue };
        if out.iter().any(|o| &o.command == cmd) {
            continue;
        }
        let why = match (p.changed, p.impacted) {
            (0, i) => format!("{i} of its files use the change"),
            (c, 0) => format!("{c} of its files changed"),
            (c, i) => format!("{c} of its files changed, {i} use the change"),
        };
        out.push(Planned { command: cmd.clone(), package: Some(p.dir.clone()), tests: vec![], why });
    }
    out
}

pub(crate) fn shell_quote(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+=:@".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

pub(super) struct Manifest {
    pub(super) kind: &'static str,
    pub(super) name: Option<String>,
    pub(super) command: Option<String>,
}

/// Finds the package (nearest manifest directory) owning a file, with caching.
pub(super) struct Packages {
    root: PathBuf,
    owners: HashMap<String, Option<String>>,
    manifests: HashMap<String, Option<Manifest>>,
    pub(super) pm: &'static str,
    /// The Go packages the change reaches, by module folder.
    pub(super) go: BTreeMap<String, Vec<super::go::GoPackage>>,
}

impl Packages {
    pub(super) fn new(root: &Path) -> Packages {
        let pm = if root.join("pnpm-lock.yaml").exists() {
            "pnpm"
        } else if root.join("yarn.lock").exists() {
            "yarn"
        } else {
            "npm"
        };
        Packages {
            root: root.to_path_buf(),
            owners: HashMap::new(),
            manifests: HashMap::new(),
            pm,
            go: BTreeMap::new(),
        }
    }

    /// Directory (relative, "" for the root) of the nearest package manifest above `path`.
    pub(super) fn owner(&mut self, path: &str) -> Option<String> {
        let mut dirs: Vec<String> = Vec::new();
        let mut d = Path::new(path).parent().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        loop {
            if let Some(hit) = self.owners.get(&d) {
                let hit = hit.clone();
                for x in dirs {
                    self.owners.insert(x, hit.clone());
                }
                return hit;
            }
            dirs.push(d.clone());
            if self.manifest(&d).is_some() {
                for x in dirs {
                    self.owners.insert(x, Some(d.clone()));
                }
                return Some(d);
            }
            if d.is_empty() {
                break;
            }
            d = match d.rfind('/') {
                Some(i) => d[..i].to_string(),
                None => String::new(),
            };
        }
        for x in dirs {
            self.owners.insert(x, None);
        }
        None
    }

    /// The runner a JS package's `test` script is, when it is one vitest or jest command:
    /// `vitest`, `vitest-watch` (vitest without `run`, which watches in a terminal) or `jest`.
    pub(super) fn js_runner(&self, dir: &str) -> Option<&'static str> {
        let text = std::fs::read_to_string(self.root.join(dir).join("package.json")).ok()?;
        let v: serde_json::Value = serde_json::from_str(&text).ok()?;
        let s = v["scripts"]["test"].as_str()?;
        if s.contains("&&") || s.contains(';') || s.contains('|') {
            return None;
        }
        let words: Vec<&str> = s.split_whitespace().collect();
        let at = words
            .iter()
            .position(|w| *w == "vitest" || w.ends_with("/vitest") || *w == "jest" || w.ends_with("/jest"))?;
        if words[at].ends_with("jest") {
            return Some("jest");
        }
        let runs = words[at + 1..].iter().any(|w| *w == "run" || *w == "--run");
        Some(if runs { "vitest" } else { "vitest-watch" })
    }

    pub(super) fn manifest(&mut self, dir: &str) -> Option<&Manifest> {
        if !self.manifests.contains_key(dir) {
            let m = self.read_manifest(dir);
            self.manifests.insert(dir.to_string(), m);
        }
        self.manifests.get(dir).and_then(|m| m.as_ref())
    }

    fn read_manifest(&self, dir: &str) -> Option<Manifest> {
        let abs = self.root.join(dir);
        let at = if dir.is_empty() { ".".to_string() } else { dir.to_string() };
        if let Ok(t) = std::fs::read_to_string(abs.join("Cargo.toml")) {
            let v: toml::Value = toml::from_str(&t).ok()?;
            let name = v.get("package").and_then(|p| p.get("name")).and_then(|n| n.as_str()).map(String::from);
            // A virtual workspace manifest has no [package]: not a package of its own.
            let name = name?;
            return Some(Manifest { kind: "cargo", command: Some(format!("cargo test -p {name}")), name: Some(name) });
        }
        if let Ok(t) = std::fs::read_to_string(abs.join("package.json")) {
            let v: serde_json::Value = serde_json::from_str(&t).ok()?;
            let name = v["name"].as_str().map(String::from);
            let has_test = v["scripts"]["test"].as_str().is_some_and(|s| !s.contains("no test specified"));
            let command = has_test.then(|| match (self.pm, &name) {
                ("pnpm", Some(n)) => format!("pnpm --filter {} test", shell_quote(n)),
                ("yarn", Some(n)) => format!("yarn workspace {} test", shell_quote(n)),
                _ => format!("npm --prefix {} test", shell_quote(&at)),
            });
            return Some(Manifest { kind: "npm", name, command });
        }
        if let Ok(t) = std::fs::read_to_string(abs.join("pyproject.toml")) {
            let v: Option<toml::Value> = toml::from_str(&t).ok();
            let name = v
                .as_ref()
                .and_then(|v| v.get("project").or_else(|| v.get("tool").and_then(|t| t.get("poetry"))))
                .and_then(|p| p.get("name"))
                .and_then(|n| n.as_str())
                .map(String::from);
            return Some(Manifest { kind: "python", name, command: None });
        }
        if let Some(proj) = std::fs::read_dir(&abs)
            .ok()
            .and_then(|rd| rd.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "csproj")))
        {
            let name = proj.file_stem().map(|n| n.to_string_lossy().to_string());
            let text = std::fs::read_to_string(&proj).unwrap_or_default();
            let is_test = text.contains("Microsoft.NET.Test.Sdk")
                || text.contains("xunit")
                || text.contains("NUnit")
                || text.contains("MSTest")
                || name.as_deref().is_some_and(|n| n.ends_with("Tests"));
            let rel = if dir.is_empty() {
                proj.file_name().unwrap().to_string_lossy().to_string()
            } else {
                format!("{dir}/{}", proj.file_name().unwrap().to_string_lossy())
            };
            return Some(Manifest {
                kind: if is_test { "dotnet-test" } else { "dotnet" },
                name,
                command: is_test.then(|| format!("dotnet test {}", shell_quote(&rel))),
            });
        }
        if abs.join("go.mod").exists() {
            return Some(Manifest {
                kind: "go",
                name: None,
                command: Some(format!("{} ./...", super::go::test_in(dir))),
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_pytest_testpaths() {
        let t = std::env::temp_dir().join(format!("gm-testpaths-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&t).unwrap();
        assert_eq!(pytest_testpaths(&t), None);
        std::fs::write(
            t.join("setup.cfg"),
            "[metadata]\nname = x\n[tool:pytest]\ntestpaths =\n    tests\n    ./docs/\naddopts = -q\n",
        )
        .unwrap();
        assert_eq!(pytest_testpaths(&t), Some(vec!["tests/".to_string(), "docs/".to_string()]));
        std::fs::write(t.join("pyproject.toml"), "[tool.pytest.ini_options]\ntestpaths = [\"testing\"]\n").unwrap();
        assert_eq!(pytest_testpaths(&t), Some(vec!["testing/".to_string()]));
        let _ = std::fs::remove_dir_all(&t);
    }
}
