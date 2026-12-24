//! Quarantined tests (L10): flaky tests that still run but don't block, each with an owner. The
//! list is `[[quarantine]]` in `gittem.toml`, and it counts only as it is on the default branch (or, in CI,
//! the base commit): a change can't quarantine its own failing test.

use std::path::Path;

use crate::git;
use serde::{Deserialize, Serialize};

/// How messages name the list.
const LIST: &str = "`quarantine` in gittem.toml";

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// The test as runners print it: `tests/test_x.py::test_y`, `src/a.test.ts > suite > name`,
    /// `pkg/path.TestX`. A CI id that ends with it matches too.
    pub test: String,
    /// Who fixes it or takes it out: every quarantined test has one.
    pub owner: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Quarantine {
    #[serde(default)]
    pub tests: Vec<Entry>,
}

pub fn parse(text: &str) -> Result<Quarantine, String> {
    if text.trim().is_empty() {
        return Ok(Quarantine::default());
    }
    crate::config::yaml(text).map_err(|e| format!("{LIST} doesn't parse: {e}"))
}

/// An entry as it's written in the file.
fn entry(e: &Entry) -> String {
    let q = crate::checks::suggest::q;
    let mut o = format!("[[quarantine]]\ntest = {}\nowner = {}\n", q(&e.test), q(&e.owner));
    for (k, v) in [("issue", &e.issue), ("since", &e.since), ("why", &e.why)] {
        o.extend(v.as_ref().map(|v| format!("{k} = {}\n", q(v))));
    }
    o
}

/// The list at `rev`. None when the file isn't there; an error when it doesn't parse.
pub fn at(root: &Path, rev: &str) -> Result<Option<Quarantine>, String> {
    let text = crate::config::section(root, Some(rev), crate::config::Section::Quarantine)?;
    text.map(|t| parse(&t)).transpose()
}

/// The list as it is on the remote's default branch, and where it was read from. Empty when there
/// is no such branch, no file, or the file doesn't parse.
pub fn trusted(root: &Path) -> (Quarantine, String) {
    let Some(b) = crate::hub::worktrees::default_branch(root) else {
        return (Quarantine::default(), "no default branch".into());
    };
    let rev = if b.starts_with("origin/") { b } else { format!("origin/{b}") };
    match at(root, &rev) {
        Ok(Some(q)) => (q, rev),
        Ok(None) => (Quarantine::default(), rev),
        Err(e) => (Quarantine::default(), e),
    }
}

impl Quarantine {
    pub fn find(&self, test: &str) -> Option<&Entry> {
        self.tests.iter().find(|e| crate::cireport::same_test(&e.test, test))
    }

    /// Whether every one of `failing` is quarantined (and there is at least one), and nothing else
    /// failed: `broken` is what isn't a test, such as a package that didn't build.
    pub fn covers(&self, failing: &[String], broken: &[String]) -> bool {
        broken.is_empty() && !failing.is_empty() && failing.iter().all(|t| self.find(t).is_some())
    }

    /// One line per failing test that is quarantined: who owns it and where it's tracked.
    pub fn note(&self, failing: &[String]) -> String {
        let mut s = String::new();
        for t in failing {
            if let Some(e) = self.find(t) {
                s.push_str(&format!("\nQuarantined: `{t}` (owner {}{}). It still runs but doesn't block: re-run the job, don't change code for it.", e.owner, e.issue.as_deref().map(|i| format!(", {i}")).unwrap_or_default()));
            }
        }
        s
    }
}

/// For a CI failure's tests: the quarantine note, from the default branch's list.
pub fn note_for(root: &Path, failing: &[String]) -> String {
    if failing.is_empty() {
        return String::new();
    }
    trusted(root).0.note(failing)
}

/// The file a test id names, when it names one: `a/test_b.py`, `src/x.test.ts`; for Go, the
/// package's folder under the module (from go.mod's module path).
pub fn test_path(root: &Path, test: &str) -> Option<String> {
    if let Some((f, _)) = test.split_once("::").filter(|(f, _)| f.contains('.')) {
        return Some(f.to_string());
    }
    if let Some((f, _)) = test.split_once(" > ") {
        return Some(f.trim().to_string());
    }
    // Go: module/path/pkg.TestX
    let (pkg, name) = test.rsplit_once('.')?;
    if !name.starts_with("Test") {
        return None;
    }
    let module = std::fs::read_to_string(root.join("go.mod"))
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("module ").map(|m| m.trim().to_string()))?;
    Some(pkg.strip_prefix(&module)?.trim_start_matches('/').to_string()).filter(|p| !p.is_empty())
}

/// The owner CODEOWNERS gives `path`: the last matching line's first owner.
pub fn codeowner(root: &Path, path: &str) -> Option<String> {
    let text = [".github/CODEOWNERS", "CODEOWNERS", "docs/CODEOWNERS"]
        .iter()
        .find_map(|f| std::fs::read_to_string(root.join(f)).ok())?;
    let mut owner = None;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let mut parts = line.split_whitespace();
        let (Some(pat), Some(first)) = (parts.next(), parts.next()) else { continue };
        let anchored = pat.starts_with('/');
        let mut p = pat.trim_start_matches('/').to_string();
        if p.ends_with('/') {
            p.push_str("**");
        } else if !p.contains('*') && !p.contains('.') {
            // A folder named without a slash.
            p.push_str("/**");
        }
        let glob = if anchored || p.contains('/') && !p.starts_with("**") { p.clone() } else { format!("**/{p}") };
        let hit = globset::Glob::new(&glob).map(|g| g.compile_matcher().is_match(path)).unwrap_or(false)
            || path == pat.trim_start_matches('/');
        if hit {
            owner = Some(first.to_string());
        }
    }
    owner
}

/// Who changed `path` most in its last 50 commits.
pub fn frequent_author(root: &Path, path: &str) -> Option<String> {
    let out = git::read(root, &["log", "-n", "50", "--format=%an", "--", path])?;
    let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
    for a in out.lines().filter(|a| !a.is_empty() && !a.contains("[bot]")) {
        *counts.entry(a).or_default() += 1;
    }
    counts.into_iter().max_by_key(|(_, n)| *n).map(|(a, _)| a.to_string())
}

/// A proposed entry for a flaky test: its owner from CODEOWNERS, else whoever changed its file
/// most.
pub fn propose(root: &Path, test: &str, why: &str, today: &str) -> Entry {
    let path = test_path(root, test);
    let owner = path
        .as_deref()
        .and_then(|p| codeowner(root, p).or_else(|| frequent_author(root, p)))
        .unwrap_or_else(|| "?".into());
    Entry { test: test.to_string(), owner, issue: None, since: Some(today.to_string()), why: Some(why.to_string()) }
}

/// The commit whose list a CI job may trust: `base`, else for a pull request the base the merge was
/// made on (fetched when missing), else HEAD (a push to the branch itself).
pub fn ci_trusted_rev(root: &Path, base: Option<String>) -> String {
    if let Some(b) = base {
        return b;
    }
    let event: serde_json::Value = std::env::var("GITHUB_EVENT_PATH")
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let pr = &event["pull_request"];
    if pr.is_null() {
        return "HEAD".into();
    }
    let head = pr["head"]["sha"].as_str().unwrap_or("");
    let parents: Vec<String> = git::read(root, &["cat-file", "-p", "HEAD"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("parent ").map(str::to_string))
        .collect();
    let rev = if parents.len() == 2 && parents[1] == head {
        parents[0].clone()
    } else {
        pr["base"]["sha"].as_str().unwrap_or("HEAD^1").to_string()
    };
    if git::read(root, &["cat-file", "-e", &format!("{rev}^{{commit}}")]).is_none() {
        let _ = git::read(root, &["fetch", "--quiet", "--no-tags", "--depth=1", "origin", &rev]);
    }
    rev
}

/// `gm ci quarantined --log FILE`: 0 when every test the log says failed is quarantined in the
/// trusted list, 1 otherwise (or when the log names no failing test).
pub fn ci_quarantined(root: &Path, log: &Path, base: Option<String>) -> (bool, String) {
    let text = if log == Path::new("-") {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut s);
        s
    } else {
        match std::fs::read_to_string(log) {
            Ok(t) => t,
            Err(e) => return (false, format!("can't read {}: {e}", log.display())),
        }
    };
    let run = crate::testruns::parse(&text);
    let (mut failing, mut broken) = (run.failed, run.broken);
    if failing.is_empty() {
        let s = crate::cifail::summarize(&text, 40);
        (failing, broken) = (s.tests, s.broken);
    }
    if !broken.is_empty() {
        let more = broken.len().saturating_sub(10);
        broken.truncate(10);
        return (
            false,
            format!(
                "more than tests failed, and that can't be quarantined: {}{}",
                broken.join("; "),
                if more > 0 { format!("; and {more} more") } else { String::new() }
            ),
        );
    }
    if failing.is_empty() {
        return (false, "the log names no failing test, so this failure can't be told apart from a real one".into());
    }
    let rev = ci_trusted_rev(root, base);
    let q = match at(root, &rev) {
        Ok(Some(q)) => q,
        Ok(None) => return (false, format!("nothing is quarantined: {rev} has no {LIST}")),
        Err(e) => return (false, e),
    };
    if q.covers(&failing, &broken) {
        return (
            true,
            format!(
                "only quarantined tests failed ({} from {}):{}",
                failing.len(),
                &rev[..rev.len().min(12)],
                q.note(&failing)
            ),
        );
    }
    let real: Vec<&String> = failing.iter().filter(|t| q.find(t).is_none()).collect();
    (
        false,
        format!(
            "{} failing test{} not quarantined: {}",
            real.len(),
            if real.len() == 1 { " is" } else { "s are" },
            real.iter().take(10).map(|t| t.as_str()).collect::<Vec<_>>().join(", ")
        ),
    )
}

/// `gm ci quarantine --propose`: entries for tests on the CI flaky list that aren't quarantined
/// yet; with `write`, added to the working copy's file.
pub async fn propose_cli(hub: &str, token: &str, root: &Path, days: u64, min: u64, write: bool) -> anyhow::Result<i32> {
    let url = format!(
        "{}/api/ci/flaky?days={days}&cwd={}",
        hub.trim_end_matches('/'),
        crate::mcp::urlencode(&root.to_string_lossy())
    );
    let r =
        reqwest::Client::new().get(url).bearer_auth(token).timeout(std::time::Duration::from_secs(300)).send().await?;
    let ok = r.status().is_success();
    let v: serde_json::Value = r.json().await?;
    if !ok {
        eprintln!("gm ci quarantine: {}", v["error"].as_str().unwrap_or("the hub refused"));
        return Ok(1);
    }
    let current =
        crate::config::section(root, None, crate::config::Section::Quarantine).ok().flatten().unwrap_or_default();
    let have = parse(&current).unwrap_or_default();
    let (trusted, _) = trusted(root);
    let today = crate::cireport::date(
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0),
    );
    let since = v["flaky"]["since"].as_str().unwrap_or("").to_string();
    let mut new: Vec<Entry> = Vec::new();
    for t in v["flaky"]["tests"].as_array().into_iter().flatten() {
        let (Some(test), Some(n)) = (t["test"].as_str(), t["times"].as_u64()) else { continue };
        // Once is a bad run as often as a flaky test.
        if n < min.max(1) || have.find(test).is_some() || trusted.find(test).is_some() {
            continue;
        }
        let why = format!(
            "failed, then passed on a re-run of the same commit {n} time{} since {since}",
            if n == 1 { "" } else { "s" }
        );
        new.push(propose(root, test, &why, &today));
    }
    if new.is_empty() {
        println!(
            "Nothing to propose: every test that failed and then passed on a re-run {min} times or more since {since} is quarantined, or there are none."
        );
        return Ok(0);
    }
    let block = new.iter().map(entry).collect::<Vec<_>>().join("\n");
    if !write {
        println!(
            "# For gittem.toml (owners from CODEOWNERS, else who changed the test most; `?` when unknown):\n{block}"
        );
        return Ok(0);
    }
    let bad = |e: String| anyhow::anyhow!("{e}");
    let (name, text) = crate::config::to_write(root, crate::config::Section::Quarantine.old()).map_err(bad)?;
    crate::config::write(root, name, &crate::config::with_entry(&text, "quarantine", &block)).map_err(bad)?;
    println!(
        "Added {} test{} to {name}. They count once the change is on the default branch: review the owners and add issues.",
        new.len(),
        if new.len() == 1 { "" } else { "s" }
    );
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarantined_tests_match_and_need_an_owner() {
        let q = parse("tests:\n  - test: tests/test_net.py::test_retry\n    owner: \"@ana\"\n    issue: https://example.com/1\n  - test: playground/hmr/__tests__/hmr.spec.ts > hmr > reload\n    owner: \"@bo\"\n").unwrap();
        // A CI id run from another folder ends with the listed one.
        assert!(q.find("pkg/tests/test_net.py::test_retry").is_some());
        let both =
            ["tests/test_net.py::test_retry".to_string(), "playground/hmr/__tests__/hmr.spec.ts > hmr > reload".into()];
        assert!(q.covers(&both, &[]));
        assert!(!q.covers(&both, &["example.com/shop/price didn't build".into()]));
        assert!(!q.covers(&["tests/test_net.py::test_retry".into(), "tests/test_net.py::test_other".into()], &[]));
        assert!(!q.covers(&[], &[]));
        let n = q.note(&["tests/test_net.py::test_retry".into(), "tests/test_x.py::test_y".into()]);
        assert!(n.contains("owner @ana, https://example.com/1") && !n.contains("test_y"));
        assert!(parse("tests:\n  - test: a::b\n").unwrap_err().contains("owner"));
        assert!(parse("test:\n  - test: a::b\n    owner: x\n").is_err());
    }

    #[test]
    fn a_run_with_a_broken_package_is_no_quarantined_failure() {
        let d = std::env::temp_dir().join(format!("gm-quarantined-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        let git = |a: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "commit.gpgsign=false"];
            assert!(std::process::Command::new("git").arg("-C").arg(&d).args(who).args(a).status().unwrap().success());
        };
        std::fs::write(
            d.join("gittem.toml"),
            "[[quarantine]]\ntest = 'example.com/shop/cart.TestFlaky'\nowner = 'x'\n",
        )
        .unwrap();
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "base"]);
        let flaky = "--- FAIL: TestFlaky (0.00s)\nFAIL\nFAIL\texample.com/shop/cart\t0.102s\n";
        let gate = |log: &str| {
            std::fs::write(d.join("test.log"), log).unwrap();
            ci_quarantined(&d, &d.join("test.log"), Some("HEAD".into()))
        };
        let (ok, why) = gate(&format!("{flaky}ok  \texample.com/shop/price\t0.1s\nFAIL\n"));
        assert!(ok, "{why}");
        let (ok, why) = gate(&format!(
            "{flaky}# example.com/shop/price [example.com/shop/price.test]\nprice/price_test.go:6:11: not enough arguments in call to Total\nFAIL\texample.com/shop/price [build failed]\nFAIL\n"
        ));
        assert!(!ok && why.ends_with("example.com/shop/price didn't build"), "{why}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn owners_come_from_codeowners() {
        let base = std::env::temp_dir().join(format!("gm-quar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join(".github")).unwrap();
        std::fs::write(base.join(".github/CODEOWNERS"), "* @all\n/tsdb/ @tsdb-team\n*.ts @web\ndocs @docs\n").unwrap();
        std::fs::write(base.join("go.mod"), "module github.com/o/r\n\ngo 1.24\n").unwrap();
        assert_eq!(test_path(&base, "github.com/o/r/tsdb/wlog.TestX").as_deref(), Some("tsdb/wlog"));
        assert_eq!(codeowner(&base, "tsdb/wlog").as_deref(), Some("@tsdb-team"));
        assert_eq!(codeowner(&base, "web/a.test.ts").as_deref(), Some("@web"));
        assert_eq!(codeowner(&base, "cmd/main.go").as_deref(), Some("@all"));
        assert_eq!(codeowner(&base, "docs/x.md").as_deref(), Some("@docs"));
        assert_eq!(test_path(&base, "tests/test_a.py::test_b").as_deref(), Some("tests/test_a.py"));
        assert_eq!(test_path(&base, "src/a.test.ts > s > n").as_deref(), Some("src/a.test.ts"));
        let e =
            propose(&base, "github.com/o/r/tsdb/wlog.TestX", "failed then passed on a re-run 3 times", "2026-12-18");
        assert_eq!((e.owner.as_str(), e.since.as_deref()), ("@tsdb-team", Some("2026-12-18")));
        let _ = std::fs::remove_dir_all(&base);
    }
}
