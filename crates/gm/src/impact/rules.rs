//! What the project says about its tests: `test:` in .gittem/project.yaml, which files a runner
//! collects as tests (the rest of the test code is infrastructure: helpers, builders, fixtures).

use std::collections::BTreeMap;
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
    /// `test_*.py` and `*_test.py`.
    pub python_files: Option<Vec<String>>,
    /// Test code that is never a test itself (helpers, builders, fake servers), as globs: it
    /// carries a change on to the tests that use it.
    pub infrastructure: Vec<String>,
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
            .unwrap_or_else(|| vec!["test_*.py".into(), "*_test.py".into()]);
        Rules {
            python: globs(py.iter().map(String::as_str)),
            infrastructure: globs(s.infrastructure.iter().map(String::as_str)),
        }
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
            }
        }
    }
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
}
