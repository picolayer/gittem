//! What the project says about its tests: `test:` in .gittem/project.yaml, which files a runner
//! collects as tests (the rest of the test code is infrastructure: helpers, builders, fixtures),
//! and which files aren't the project's own code (vendored, built, generated).

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde::Deserialize;

/// `test:` in .gittem/project.yaml.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// A package's test command, by its folder (`.` for the root). `{tests}` becomes the selected
    /// test files of that package, relative to its folder; the command runs from the root.
    pub commands: BTreeMap<String, String>,
    /// File names pytest collects as tests. Default: pytest's own `python_files`, else
    /// `test_*.py`, `*_test.py` and Django's `tests.py`.
    pub python_files: Option<Vec<String>>,
    /// Test code that is never a test itself (helpers, builders, fake servers), as globs: it
    /// carries a change on to the tests that use it.
    pub infrastructure: Vec<String>,
    /// Files that aren't the project's own code, as globs, besides build folders, `.xcframework`
    /// bundles and what `.gitattributes` marks `linguist-vendored` or `linguist-generated`.
    pub vendored: Vec<String>,
    /// How many tests the shortlist names (default 5).
    pub shortlist: Option<usize>,
}

#[derive(Deserialize, Default)]
struct ProjectFile {
    #[serde(default)]
    test: Option<Settings>,
}

pub fn settings(root: &Path) -> Settings {
    let y = std::fs::read_to_string(root.join(".gittem/project.yaml")).unwrap_or_default();
    serde_yaml_ng::from_str::<ProjectFile>(&y).ok().and_then(|f| f.test).unwrap_or_default()
}

/// Which test code is a test a runner collects.
pub(super) struct Rules {
    python: globset::GlobSet,
    infrastructure: globset::GlobSet,
    /// Each Playwright suite's folder (its config's `testDir`, as `perf/tests/`) and the
    /// patterns its `testMatch` adds to the usual `*.spec.ts` and `*.test.ts`.
    playwright: Vec<(String, Vec<regex::bytes::Regex>)>,
}

fn globs<'a>(pats: impl IntoIterator<Item = &'a str>) -> globset::GlobSet {
    let mut b = globset::GlobSetBuilder::new();
    for p in pats {
        if let Ok(g) = globset::GlobBuilder::new(p).literal_separator(false).build() {
            b.add(g);
        }
    }
    b.build().unwrap_or_else(|_| globset::GlobSet::empty())
}

impl Rules {
    pub(super) fn new(root: &Path, s: &Settings) -> Rules {
        let py = s
            .python_files
            .clone()
            .or_else(|| super::commands::pytest_option(root, "python_files"))
            .unwrap_or_else(|| vec!["test_*.py".into(), "*_test.py".into(), "tests.py".into()]);
        Rules {
            python: globs(py.iter().map(String::as_str)),
            infrastructure: globs(s.infrastructure.iter().map(String::as_str)),
            playwright: Vec::new(),
        }
    }

    /// Reads the Playwright configs among `files` (path and content): in a suite's `testDir`, the
    /// files its `testMatch` names are tests too (`*.perf.ts`), besides `*.spec.ts` and `*.test.ts`.
    pub(super) fn with_playwright<'a, T: std::ops::Deref<Target = str>>(
        mut self,
        files: impl IntoIterator<Item = (&'a str, impl Fn() -> T)>,
    ) -> Rules {
        for (path, content) in files {
            let (dir, file) = path.rsplit_once('/').map(|(d, f)| (format!("{d}/"), f)).unwrap_or((String::new(), path));
            if !file.starts_with("playwright.config.") {
                continue;
            }
            let content = &*content();
            let pats = test_match(content);
            if pats.is_empty() {
                continue;
            }
            let dirs = string_values(content, "testDir");
            for d in if dirs.is_empty() { vec![String::new()] } else { dirs } {
                let d = d.trim_start_matches("./").trim_end_matches('/');
                if d.contains("${") || d.starts_with('/') || d.contains("..") {
                    continue;
                }
                let suite = if d.is_empty() || d == "." { dir.clone() } else { format!("{dir}{d}/") };
                self.playwright.push((suite, pats.clone()));
            }
        }
        self
    }

    /// A test file its runner collects (`tests/test_api.py`, `a.test.ts`, `FooTests.cs`), as
    /// opposed to the test code around it (`tests/builders.py`, `conftest.py`, `test-utils.ts`).
    pub(super) fn runnable(&self, path: &str, content: Option<&str>) -> bool {
        if self.infrastructure.is_match(path) {
            return false;
        }
        let file = path.rsplit('/').next().unwrap_or(path);
        let ext = file.rsplit('.').next().unwrap_or("");
        if ext == "py" {
            return file != "conftest.py" && file != "__init__.py" && self.python.is_match(file);
        }
        if !super::is_test_path(path) {
            return false;
        }
        match ext {
            "go" => file.ends_with("_test.go"),
            "rs" => file.ends_with("_test.rs") || (path.contains("tests/") && file != "mod.rs"),
            "cs" => {
                let stem = file.trim_end_matches(".cs");
                stem.ends_with("Tests")
                    || stem.ends_with("Test")
                    || stem.ends_with("Spec")
                    || content.is_some_and(|c| {
                        ["[Fact", "[Theory", "[Test", "[TestMethod", "[TestCase"].iter().any(|m| c.contains(m))
                    })
            }
            _ => {
                [".test.", ".spec.", ".e2e.", "_test.", "-test."].iter().any(|m| file.contains(m))
                    || path.contains("__tests__/")
                    || self.playwright.iter().any(|(d, pats)| {
                        path.starts_with(d.as_str()) && pats.iter().any(|re| re.is_match(&path.as_bytes()[d.len()..]))
                    })
            }
        }
    }
}

/// The string values of `key:` in a JS config (`testDir: "tests"`), each on its line.
fn string_values(config: &str, key: &str) -> Vec<String> {
    let strings = regex::Regex::new(r#"^\s*:\s*(?:"([^"\n]*)"|'([^'\n]*)'|`([^`\n]*)`)"#).expect("valid");
    config
        .match_indices(key)
        .filter_map(|(at, _)| strings.captures(&config[at + key.len()..]))
        .filter_map(|c| c.get(1).or(c.get(2)).or(c.get(3)).map(|m| m.as_str().to_string()))
        .collect()
}

/// The patterns a Playwright config's `testMatch` gives, each on one line: regex literals
/// (`/api\\.perf\\.ts/`) and globs (`"**/*.perf.ts"`), alone or in an array.
fn test_match(config: &str) -> Vec<regex::bytes::Regex> {
    let strings = regex::Regex::new(r#""([^"\n]*)"|'([^'\n]*)'|`([^`\n]*)`"#).expect("valid");
    let literals = regex::Regex::new(r"/((?:\\.|[^/\\\n])+)/([a-z]*)").expect("valid");
    let mut out = Vec::new();
    for (at, _) in config.match_indices("testMatch") {
        let rest = config[at + "testMatch".len()..].trim_start();
        let Some(line) = rest.strip_prefix(':').and_then(|r| r.lines().next()) else { continue };
        for c in strings.captures_iter(line) {
            let glob = c.get(1).or(c.get(2)).or(c.get(3)).map_or("", |m| m.as_str());
            if let Ok(g) = globset::GlobBuilder::new(glob).literal_separator(false).build()
                && let Ok(re) = regex::bytes::Regex::new(g.regex())
            {
                out.push(re);
            }
        }
        for c in literals.captures_iter(&strings.replace_all(line, "")) {
            let flags = if c[2].contains('i') { "(?i)" } else { "" };
            if let Ok(re) = regex::bytes::Regex::new(&format!("{flags}{}", &c[1])) {
                out.push(re);
            }
        }
    }
    out
}

/// Build output and bundled third-party code, by folder: `.xcframework` and `.framework` bundles,
/// Carthage and CocoaPods checkouts, build folders.
fn vendored_dir(seg: &str) -> bool {
    crate::index::skip_dir(seg)
        || seg.ends_with(".xcframework")
        || seg.ends_with(".framework")
        || seg.ends_with(".bundle")
        || matches!(
            seg,
            "Carthage"
                | "Pods"
                | "DerivedData"
                | ".build"
                | "out"
                | "third_party"
                | "third-party"
                | "external"
                | "deps"
        )
}

/// Of `paths`, the ones that aren't the project's own code: in a build or vendor folder, matched
/// by `globs`, or marked `linguist-vendored` or `linguist-generated` in `.gitattributes`.
pub(super) fn vendored(root: &Path, paths: &[String], extra: &[String]) -> HashSet<String> {
    let set = globs(extra.iter().map(String::as_str));
    let mut out: HashSet<String> = paths
        .iter()
        .filter(|p| {
            let segs: Vec<&str> = p.split('/').collect();
            segs[..segs.len().saturating_sub(1)].iter().any(|s| vendored_dir(s)) || set.is_match(p.as_str())
        })
        .cloned()
        .collect();
    let rest: Vec<&String> = paths.iter().filter(|p| !out.contains(*p)).collect();
    if rest.is_empty() || !root.join(".gitattributes").exists() && !has_nested_attributes(root, &rest) {
        return out;
    }
    // `<path>\0<attribute>\0<value>\0` for each path and attribute.
    let input: String = rest.iter().map(|p| format!("{p}\0")).collect();
    if let Some(o) = check_attr(root, &input) {
        let f: Vec<&str> = o.split('\0').collect();
        for c in f.chunks(3) {
            if let [p, _, v] = c
                && (*v == "set" || *v == "true")
            {
                out.insert(p.to_string());
            }
        }
    }
    out
}

fn has_nested_attributes(root: &Path, paths: &[&String]) -> bool {
    paths.iter().any(|p| {
        let mut d = Path::new(p.as_str()).parent();
        while let Some(x) = d.filter(|x| !x.as_os_str().is_empty()) {
            if root.join(x).join(".gitattributes").exists() {
                return true;
            }
            d = x.parent();
        }
        false
    })
}

fn check_attr(root: &Path, input: &str) -> Option<String> {
    use std::io::Write;
    let mut c = crate::git::read_command(root);
    c.args(["check-attr", "-z", "--stdin", "linguist-vendored", "linguist-generated"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut ch = c.spawn().ok()?;
    let mut si = ch.stdin.take()?;
    let input = input.to_string();
    let w = std::thread::spawn(move || {
        let _ = si.write_all(input.as_bytes());
    });
    let o = ch.wait_with_output().ok()?;
    let _ = w.join();
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runnable_tests_follow_the_runners_rules() {
        let t = std::env::temp_dir().join(format!("gm-rules-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&t).unwrap();
        let r = Rules::new(&t, &Settings::default());
        for p in ["tests/test_api.py", "pkg/api_test.py", "web/a.test.tsx", "src/__tests__/x.ts", "x/FooTests.cs"] {
            assert!(r.runnable(p, None), "{p}");
        }
        for p in ["tests/builders.py", "tests/conftest.py", "tests/fakes/server.py", "web/test/utils.ts", "src/a.py"] {
            assert!(!r.runnable(p, None), "{p}");
        }
        assert!(r.runnable("Api.Tests/Checks.cs", Some("[Fact]\npublic void Works() {}")));

        // A Playwright suite's tests are the files its testMatch names.
        let config = "export default defineConfig({\n  testDir: \"tests\",\n  projects: [\n    { name: \"api\", testMatch: /api\\.perf\\.ts/ },\n    { name: \"site\", testMatch: [\"**/*.site.ts\", /Gui\\.perf/i] },\n  ],\n})\n";
        let pw = Rules::new(&t, &Settings::default()).with_playwright([("perf/playwright.config.ts", || config)]);
        for p in ["perf/tests/api.perf.ts", "perf/tests/home.site.ts", "perf/tests/gui.perf.ts", "perf/tests/a.spec.ts"]
        {
            assert!(pw.runnable(p, None), "{p}");
        }
        for p in ["perf/tests/lib.ts", "perf/tests/flows.ts", "perf/bench/api.perf.ts", "web/tests/api.perf.ts"] {
            assert!(!pw.runnable(p, None), "{p}");
        }
        // Only in its testDir: the package's unit tests elsewhere keep their own rules.
        let config = "export default defineConfig({\n  testDir: `tests/browser`,\n  projects: [{ name: \"setup\", testMatch: /.*\\.setup\\.ts/ }],\n})\n";
        let pw = Rules::new(&t, &Settings::default()).with_playwright([("app/playwright.config.ts", || config)]);
        assert!(pw.runnable("app/tests/browser/auth.setup.ts", None));
        assert!(pw.runnable("app/src/__tests__/x.test.tsx", None));
        assert!(!pw.runnable("app/tests/util/auth.setup.ts", None));
        assert!(!r.runnable("Api.Tests/WebFactory.cs", Some("class WebFactory {}")));

        // pytest's own config, and the project's settings.
        std::fs::write(t.join("pytest.ini"), "[pytest]\npython_files = check_*.py tests.py\n").unwrap();
        let r = Rules::new(&t, &Settings::default());
        assert!(r.runnable("tests/check_api.py", None));
        assert!(r.runnable("app/tests.py", None));
        assert!(!r.runnable("tests/test_api.py", None));
        let s = Settings {
            python_files: Some(vec!["test_*.py".into()]),
            infrastructure: vec!["tests/test_support_*.py".into()],
            ..Default::default()
        };
        let r = Rules::new(&t, &s);
        assert!(r.runnable("tests/test_api.py", None));
        assert!(!r.runnable("tests/test_support_db.py", None));
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn vendored_code_is_not_the_projects() {
        let t = std::env::temp_dir().join(format!("gm-vendored-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(t.join("lib")).unwrap();
        let git = |args: &[&str]| {
            assert!(
                std::process::Command::new(crate::sysdetect::git())
                    .arg("-C")
                    .arg(&t)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success()
            )
        };
        git(&["init", "-q"]);
        std::fs::write(t.join(".gitattributes"), "lib/gen/** linguist-generated\nlib/ext.c linguist-vendored\n")
            .unwrap();
        let paths: Vec<String> = [
            "ios/Frameworks/Kit.xcframework/ios-arm64/Kit.framework/Headers/Kit-Swift.h",
            "ios/Carthage/Build/Lib.swift",
            "lib/gen/api.java",
            "lib/ext.c",
            "lib/own.c",
            "third/lib.swift",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let mut v: Vec<String> = vendored(&t, &paths, &["third/**".to_string()]).into_iter().collect();
        v.sort();
        assert_eq!(v, vec![paths[1].clone(), paths[0].clone(), paths[3].clone(), paths[2].clone(), paths[5].clone()]);
        let _ = std::fs::remove_dir_all(&t);
    }
}
