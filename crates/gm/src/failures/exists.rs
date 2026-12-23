//! Whether a failing test is on the base commit at all: one that came with the change can't fail
//! there, whatever a run or CI seems to say.

use std::path::Path;

use crate::testruns::short_name;

/// Whether `commit` has the test. None when that can't be told: no such commit here, or a test
/// whose name says neither its file nor its function.
pub(super) fn on_commit(root: &Path, commit: &str, test: &str) -> Option<bool> {
    crate::git::read(root, &["cat-file", "-e", &format!("{commit}^{{commit}}")])?;
    let has = |name: &str, paths: &[&str]| {
        let mut args = vec!["grep", "-q", "-w", "-F", "-e", name, commit, "--"];
        args.extend(paths);
        crate::git::read(root, &args).is_some()
    };
    let file = |f: &str| crate::git::read(root, &["cat-file", "-e", &format!("{commit}:{f}")]).is_some();
    let name = short_name(test);
    if let Some((f, _)) = test.split_once("::").filter(|(f, _)| f.ends_with(".py")) {
        return Some(file(f) && has(name, &[f]));
    }
    // vitest, jest: a title can be put together in a loop, so only its file counts.
    if let Some((f, _)) = test.split_once(" > ") {
        return Some(file(f));
    }
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        // A Go subtest, `pkg.TestLoans/late`: its test's name.
        let go = test.rsplit_once('.').and_then(|(_, n)| n.split('/').next()).filter(|n| n.starts_with("Test"))?;
        return Some(has(go, &["*_test.go"]));
    }
    if test.contains("::") {
        return Some(has(name, &["*.rs"]));
    }
    name.starts_with("Test").then(|| has(name, &["*_test.go"]))
}
