//! Failures that say this machine lacks something its run needs: a service it connects to, a
//! program it runs, a free port, a browser, an environment variable or an installed package. Such
//! a failure is about where the test ran, whatever the code.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

/// (pattern, what it means). The first that matches a test's failure names it.
const SIGNS: &[(&str, &str)] = &[
    (
        r"(?i)\bconnection refused\b|ECONNREFUSED|could not connect to server|is the server running on|can't connect to (local )?mysql|connection reset by peer|getaddrinfo (ENOTFOUND|EAI_AGAIN)|name or service not known|nodename nor servname provided|temporary failure in name resolution|no route to host",
        "a service it connects to isn't reachable from this machine (a database, a cache or the network)",
    ),
    (
        r"Cannot connect to the Docker daemon|Is the docker daemon running|Error while fetching server API version",
        "Docker isn't running here",
    ),
    (r"EADDRINUSE|[Aa]ddress already in use", "a port it needs is in use on this machine"),
    (
        r"command not found|executable file not found in \$PATH|spawn \S+ ENOENT|FileNotFoundError: \[Errno 2\] No such file or directory: '[^'/ ]+'",
        "a program it runs isn't installed here",
    ),
    (
        r"Executable doesn't exist at \S*ms-playwright|download new browsers",
        "the browsers Playwright needs aren't installed here",
    ),
    (
        r"(?i)environment variable `?[A-Z][A-Z0-9_]+`? (is )?(not set|missing|required|undefined)|KeyError: '[A-Z][A-Z0-9_]{3,}'",
        "an environment variable it reads isn't set here",
    ),
];

static SIGN_RES: LazyLock<Vec<(Regex, &'static str)>> =
    LazyLock::new(|| SIGNS.iter().map(|(p, why)| (Regex::new(p).unwrap(), *why)).collect());
static PY_MISSING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"ModuleNotFoundError: No module named '([A-Za-z0-9_]+)").unwrap());
static JS_MISSING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Cannot find (?:module|package) '((?:@[^/'.][^/']*/)?[^/'.][^/']*)").unwrap());

/// The failing tests (as the runner printed them) whose failure says this machine lacks
/// something: test → what, with the line that says so. `code` is the top of the code that ran,
/// to tell a package the repository has from one that isn't installed.
pub fn environment(code: &Path, output: &str, failing: &[String]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if failing.is_empty() {
        return out;
    }
    let lines = crate::cifail::clean(output);
    let names: Vec<&str> = failing.iter().map(|t| crate::testruns::short_name(t)).collect();
    for (i, test) in failing.iter().enumerate() {
        let windows: Vec<&[String]> = if failing.len() == 1 {
            vec![&lines[..]]
        } else {
            // From each line naming this test to the next one naming another, at most 300 lines.
            let mut w = Vec::new();
            for at in lines.iter().enumerate().filter(|(_, l)| l.contains(names[i])).map(|(at, _)| at) {
                let end = lines[at + 1..]
                    .iter()
                    .position(|x| names.iter().enumerate().any(|(j, n)| j != i && n != &names[i] && x.contains(n)))
                    .map(|k| at + 1 + k)
                    .unwrap_or(lines.len())
                    .min(at + 300);
                w.push(&lines[at..end]);
            }
            w
        };
        if let Some(why) = windows.iter().find_map(|w| sign(code, w)) {
            out.insert(test.clone(), why);
        }
    }
    out
}

/// What the lines say the machine lacks, with the line.
fn sign(code: &Path, lines: &[String]) -> Option<String> {
    let said = |why: &str, line: &str| {
        let l = line.split_whitespace().collect::<Vec<_>>().join(" ");
        let l = if l.chars().count() > 160 { format!("{}…", l.chars().take(159).collect::<String>()) } else { l };
        format!("{why}: `{l}`")
    };
    // GNU tools and the like, as `gm verify` tells them.
    if let Some(w) = crate::verify::machine_lacks(&lines.join("\n")) {
        return Some(w);
    }
    for (re, why) in SIGN_RES.iter() {
        if let Some(l) = lines.iter().find(|l| re.is_match(l)) {
            return Some(said(why, l));
        }
    }
    for l in lines {
        if let Some(c) = PY_MISSING.captures(l)
            && !python_module_here(code, &c[1])
        {
            return Some(said(&format!("a package it imports (`{}`) isn't installed in this environment", &c[1]), l));
        }
        if let Some(c) = JS_MISSING.captures(l)
            && !js_package_here(code, &c[1])
        {
            return Some(said(&format!("a package it imports (`{}`) isn't installed here", &c[1]), l));
        }
    }
    None
}

/// Whether the repository has a Python module or package of this name.
fn python_module_here(code: &Path, name: &str) -> bool {
    let at = |d: &Path| d.join(name).join("__init__.py").is_file() || d.join(format!("{name}.py")).is_file();
    if at(code) || at(&code.join("src")) {
        return true;
    }
    let pats = [format!("*/{name}/__init__.py"), format!("*/{name}.py")];
    crate::git::read(code, &["ls-files", "--", &pats[0], &pats[1]]).is_some_and(|s| !s.trim().is_empty())
}

/// Whether the repository has a JavaScript package of this name, or it's installed beside it.
fn js_package_here(code: &Path, name: &str) -> bool {
    if code.join("node_modules").join(name).exists() {
        return true;
    }
    let Some(list) = crate::git::read(code, &["ls-files", "--", "package.json", "*/package.json"]) else {
        return false;
    };
    list.lines().filter(|p| !p.contains("node_modules/")).take(2000).any(|p| {
        std::fs::read_to_string(code.join(p))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .is_some_and(|v| v["name"].as_str() == Some(name))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_what_the_machine_lacks_per_test() {
        let dir = std::env::temp_dir().join(format!("gm-env-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("app")).unwrap();
        std::fs::write(dir.join("app/__init__.py"), "").unwrap();
        let out = "\
=================================== FAILURES ===================================
___________________________________ test_db ____________________________________
    conn = psycopg.connect(url)
E   psycopg.OperationalError: connection failed: Connection refused
_________________________________ test_sum _____________________________________
    assert add(1, 2) == 4
E   assert 3 == 4
_________________________________ test_dep _____________________________________
E   ModuleNotFoundError: No module named 'yaml'
_________________________________ test_own _____________________________________
E   ModuleNotFoundError: No module named 'app'
=========================== short test summary info ============================
FAILED tests/test_a.py::test_db - psycopg.OperationalError: connection failed
FAILED tests/test_a.py::test_sum - assert 3 == 4
FAILED tests/test_a.py::test_dep - ModuleNotFoundError
FAILED tests/test_a.py::test_own - ModuleNotFoundError
";
        let failing: Vec<String> =
            ["test_db", "test_sum", "test_dep", "test_own"].iter().map(|t| format!("tests/test_a.py::{t}")).collect();
        let env = environment(&dir, out, &failing);
        assert!(env["tests/test_a.py::test_db"].starts_with("a service it connects to"), "{env:?}");
        assert!(env["tests/test_a.py::test_dep"].contains("(`yaml`) isn't installed"), "{env:?}");
        // The change's own failures, and a module the repository has, aren't the machine.
        assert!(!env.contains_key("tests/test_a.py::test_sum"));
        assert!(!env.contains_key("tests/test_a.py::test_own"));

        let go = "--- FAIL: TestSed (0.01s)\nsed: 1: \"s/a/b/\": invalid command code s\nFAIL\n";
        let env = environment(&dir, go, &["m/x.TestSed".to_string()]);
        assert!(env["m/x.TestSed"].starts_with("sed here is BSD's"), "{env:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
