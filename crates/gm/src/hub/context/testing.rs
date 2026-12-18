//! Test runs in the context: the flaky tests a run selects, what a run's failures mean, flaky
//! tests in a file about to be edited, and edits no test ran on.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{Item, Request, list, relative};
use crate::index::CodeIndex;
use crate::text::hash;

/// Code the session edited after its last test command, and the tests that use it (X12): no
/// test ran on those edits. Silent when no test reaches the files (nothing to run).
pub(super) fn untested(
    idx: &CodeIndex,
    root: &Path,
    edited: &HashMap<PathBuf, u64>,
    tests_at: u64,
    items: &mut Vec<Item>,
) {
    let mut files: Vec<String> = edited
        .iter()
        .filter(|(_, t)| **t > tests_at)
        .filter_map(|(f, _)| f.strip_prefix(root).ok().map(|r| r.to_string_lossy().replace('\\', "/")))
        .filter(|r| crate::index::Lang::from_path(Path::new(r)).is_some() && root.join(r).is_file())
        .collect();
    files.sort();
    let mut tests: Vec<String> = Vec::new();
    for f in &files {
        let reach: Vec<String> = if crate::impact::is_test_path(f) {
            vec![f.clone()]
        } else {
            idx.dependents(f).into_iter().filter(|d| crate::impact::is_test_path(d)).map(String::from).collect()
        };
        for t in reach {
            if !tests.contains(&t) {
                tests.push(t);
            }
        }
    }
    if tests.is_empty() {
        return;
    }
    let when = if tests_at == 0 { "without running tests" } else { "after your last test run" };
    items.push(Item {
        key: format!("untested:{:x}", hash(&files.join("|"))),
        kind: "tests",
        text: format!(
            "You edited {} {when}. The tests that use {}: {}",
            list(&files, 4),
            if files.len() == 1 { "it" } else { "them" },
            list(&tests, 6)
        ),
        reason: "`gm test --affected` runs every test the change reaches".into(),
    });
}

/// Before a test run: the tests in its selection known to be flaky here.
pub(super) fn flaky_before(root: &Path, req: &Request, items: &mut Vec<Item>) {
    let flaky = crate::testruns::flaky(root);
    if flaky.is_empty() {
        return;
    }
    let cmd = req.command.as_deref().unwrap_or("");
    let cwd_rel = req.cwd.as_deref().and_then(|c| relative(root, c)).unwrap_or_default();
    let pytest = crate::testruns::pytest_selection(cmd, &cwd_rel);
    let is_go = cmd.contains("go test");
    let is_cargo = cmd.contains("cargo test") || cmd.contains("cargo nextest");
    let is_js = [
        "vitest",
        "jest",
        "npm test",
        "pnpm test",
        "yarn test",
        "npm run test",
        "pnpm run test",
        "yarn run test",
        "bun test",
    ]
    .iter()
    .any(|w| cmd.contains(w));
    let js = crate::testruns::js_selection(cmd);
    let picked: Vec<&crate::testruns::Flaky> = flaky
        .iter()
        .filter(|f| match f.file() {
            // pytest: in what the command selects (everything, when a filter hides it).
            Some(file) if file.ends_with(".py") => {
                cmd.contains("pytest")
                    && pytest.as_ref().is_none_or(|sel| {
                        sel.iter().any(|s| {
                            s.is_empty()
                                || file == s
                                || file.starts_with(&format!("{s}/"))
                                || f.id.starts_with(&format!("{s}::"))
                                || s.starts_with(&format!("{file}::"))
                        })
                    })
            }
            // vitest, jest: in the directory the command runs in, matching its file filters.
            Some(file) => {
                is_js
                    && (cwd_rel.is_empty() || file.starts_with(&format!("{cwd_rel}/")))
                    && js.as_ref().is_none_or(|sel| sel.iter().any(|s| file.contains(s.as_str())))
            }
            None if f.id.contains("::") => is_cargo,
            None => is_go,
        })
        .take(3)
        .collect();
    for f in picked {
        items.push(Item {
            key: format!("flaky:{}", f.id),
            kind: "lesson",
            text: format!("Flaky here: {}.", f.describe()),
            reason: "if it fails, run it again before changing code for it".into(),
        });
    }
}

/// After a test run: record it; a failure of a test that passed on this same code is flakiness,
/// not the change.
pub(super) fn tested(project: &Path, root: &Path, req: &Request, items: &mut Vec<Item>) {
    let (Some(cmd), Some(out)) = (req.command.as_deref(), req.output.as_deref()) else { return };
    let cwd = req.cwd.as_deref().map(PathBuf::from).unwrap_or_else(|| root.to_path_buf());
    let r = crate::testruns::record(root, &cwd, cmd, out, req.agent.as_deref().unwrap_or("agent"));
    let at = r.run.as_ref().map(|x| x.at).unwrap_or(0);
    for f in r.flaky_failed.iter().take(3) {
        items.push(Item {
            key: format!("flaky-failed:{}:{at}", f.id),
            kind: "lesson",
            text: format!("`{}` failed, but it's flaky: {}.", f.id, f.counts()),
            reason: "flaky: run it again before changing code for it".into(),
        });
    }
    for f in r.flaky_passed.iter().take(2) {
        items.push(Item {
            key: format!("flaky-passed:{}:{at}", f.id),
            kind: "lesson",
            text: format!("`{}` passed, but it's flaky: {}.", f.id, f.counts()),
            reason: "flaky: its failure on this code wasn't caused by the code".into(),
        });
    }
    // Failed here, and flaky in CI.
    let failed: Vec<String> = r
        .run
        .as_ref()
        .map(|x| x.failed.iter().filter(|id| !r.flaky_failed.iter().any(|f| &f.id == *id)).cloned().collect())
        .unwrap_or_default();
    if failed.is_empty() {
        return;
    }
    let Some(ci) = crate::cireport::cached(project) else { return };
    for (id, n) in ci.known(&failed).into_iter().take(2) {
        items.push(Item {
            key: format!("ci-flaky-failed:{id}:{at}"),
            kind: "lesson",
            text: format!("`{id}` failed; in CI it's flaky: it failed and then passed on a re-run of the same commit {n} time{} since {}.", if n == 1 { "" } else { "s" }, ci.since),
            reason: "flaky in CI: run it again before changing code for it".into(),
        });
    }
}

/// Before an edit to a test file holding a test that's flaky in CI.
pub(super) fn ci_flaky_here(idx: &CodeIndex, project: &Path, rel: &str, items: &mut Vec<Item>) {
    if !crate::index::is_test_path(rel) {
        return;
    }
    let Some(ci) = crate::cireport::cached(project) else { return };
    let defined: HashSet<String> = idx.symbols_in(rel).iter().map(|s| s.name.clone()).collect();
    let in_file = |t: &str| -> bool {
        let file = t
            .split_once("::")
            .map(|(f, _)| f)
            .filter(|f| f.ends_with(".py"))
            .or_else(|| t.split_once(" > ").map(|(f, _)| f));
        match file {
            Some(f) => rel == f || rel.ends_with(&format!("/{f}")),
            // Go (`pkg.TestX`), Rust (`mod::name`): a test of that name defined in this file.
            None => t.rsplit(['.', ':']).next().is_some_and(|n| defined.contains(n)),
        }
    };
    if let Some(t) = ci.tests.iter().find(|t| in_file(&t.test)) {
        items.push(Item {
            key: format!("ci-flaky:{}", t.test),
            kind: "lesson",
            text: format!(
                "Flaky in CI: `{}` failed and then passed on a re-run of the same commit {} time{} since {} (in {}).",
                t.test,
                t.times,
                if t.times == 1 { "" } else { "s" },
                ci.since,
                t.jobs.join(", ")
            ),
            reason: "a change to make it pass may be chasing chance; look for shared state, timing or order".into(),
        });
    }
}

/// Before an edit to a test that's known to be flaky.
pub(super) fn flaky_here(idx: &CodeIndex, root: &Path, rel: &str, items: &mut Vec<Item>) {
    if !crate::index::is_test_path(rel) {
        return;
    }
    let flaky = crate::testruns::flaky(root);
    if flaky.is_empty() {
        return;
    }
    let defined: HashSet<String> = idx.symbols_in(rel).iter().map(|s| s.name.clone()).collect();
    let dir = rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let here = flaky.iter().find(|f| match f.file() {
        Some(file) => file == rel,
        // Go: the package's directory; Rust: a test defined in this file.
        None => {
            defined.contains(f.name())
                && (f.id.contains("::") || f.id.rsplit_once('.').is_some_and(|(pkg, _)| pkg.ends_with(dir)))
        }
    });
    if let Some(f) = here {
        items.push(Item {
            key: format!("flaky:{}", f.id),
            kind: "lesson",
            text: format!("Flaky here: {}.", f.describe()),
            reason: "a change to make it pass may be chasing chance; look for shared state, timing or order".into(),
        });
    }
}
