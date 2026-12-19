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
            analyze_ms: self.duration_ms,
        }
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
                run.iter().map(|p| shell_quote(p)).collect::<Vec<_>>().join(" ")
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
            return None;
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
    let norm = |v: Vec<String>| -> Option<Vec<String>> {
        let v: Vec<String> = v
            .into_iter()
            .map(|d| d.trim().trim_start_matches("./").trim_end_matches('/').to_string())
            .filter(|d| !d.is_empty() && !d.contains('*'))
            .map(|d| format!("{d}/"))
            .collect();
        (!v.is_empty()).then_some(v)
    };
    if let Ok(t) = std::fs::read_to_string(root.join("pyproject.toml"))
        && let Ok(v) = t.parse::<toml::Table>()
    {
        let tp = v
            .get("tool")
            .and_then(|t| t.get("pytest"))
            .and_then(|p| p.get("ini_options").or(Some(p)))
            .and_then(|o| o.get("testpaths"));
        match tp {
            Some(toml::Value::Array(a)) => {
                return norm(a.iter().filter_map(|x| x.as_str().map(String::from)).collect());
            }
            Some(toml::Value::String(s)) => return norm(s.split_whitespace().map(String::from).collect()),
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
                && k.trim() == "testpaths"
            {
                found = Some(v.split_whitespace().map(String::from).collect());
            }
        }
        if let Some(f) = found {
            return norm(f);
        }
    }
    None
}

/// Test commands: pytest with the selected Python test files, and each JS/Rust/Go package's own
/// test command when one of its tests (or, for Rust and Go, its code) is affected.
pub(super) fn commands_for(tests: &BTreeSet<String>, packages: &[Package], pk: &mut Packages) -> Vec<String> {
    let mut cmds = Vec::new();
    let py: Vec<&String> = tests.iter().filter(|t| t.ends_with(".py") && !t.ends_with("conftest.py")).collect();
    if !py.is_empty() {
        let mut c = String::from("pytest");
        for t in &py {
            c.push(' ');
            c.push_str(&shell_quote(t));
        }
        cmds.push(c);
    }
    // C#: `dotnet test` per test project, filtered to the selected test classes (file name = class
    // name by convention); the whole project when the selection is large.
    let mut cs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for t in tests.iter().filter(|t| t.ends_with(".cs")) {
        if let Some(d) = pk.owner(t) {
            let stem = t.rsplit('/').next().unwrap_or(t).trim_end_matches(".cs").to_string();
            cs.entry(d).or_default().insert(stem);
        }
    }
    for (dir, classes) in cs {
        let Some(m) = pk.manifest(&dir) else { continue };
        let Some(base) = m.command.clone().filter(|_| m.kind == "dotnet-test") else { continue };
        if classes.len() > 60 {
            cmds.push(base);
        } else {
            let filter = classes.iter().map(|c| format!("FullyQualifiedName~{c}")).collect::<Vec<_>>().join("|");
            cmds.push(format!("{base} --filter {}", shell_quote(&filter)));
        }
    }
    let js_test_pkgs: BTreeSet<String> = tests
        .iter()
        .filter(|t| [".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs"].iter().any(|e| t.ends_with(e)))
        .filter_map(|t| pk.owner(t))
        .collect();
    for p in packages {
        let Some(cmd) = &p.command else { continue };
        let wanted = match p.kind.as_str() {
            "cargo" | "go" => true,
            "npm" => js_test_pkgs.contains(&p.dir),
            _ => false,
        };
        if wanted && !cmds.contains(cmd) {
            cmds.push(cmd.clone());
        }
    }
    cmds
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
    pm: &'static str,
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
        Packages { root: root.to_path_buf(), owners: HashMap::new(), manifests: HashMap::new(), pm }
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
                command: Some(format!(
                    "go test ./{}...",
                    if dir.is_empty() { String::new() } else { format!("{dir}/") }
                )),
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
