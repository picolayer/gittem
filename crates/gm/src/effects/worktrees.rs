//! Worktrees whose names a command line doesn't say (`for n in $(…); do git worktree add ../$n`):
//! git lists them, and the new ones among them are the command's.

use std::path::Path;
use std::time::Duration;

use super::{Effect, added_worktree};
use crate::text::{OUTPUT, VAR};

/// A hook runs right after its command, and agents' shells end one after ten minutes.
const RECENT: Duration = Duration::from_secs(11 * 60);

/// Each effect that names a worktree by a variable, replaced by the worktrees made just now whose
/// path fits. One that nothing fits stays as it is.
pub(super) fn name(effects: Vec<Effect>, cwd: &Path) -> Vec<Effect> {
    let unknown = |e: &Effect| e.kind == "worktree" && e.undo.is_none();
    if !effects.iter().any(unknown) {
        return effects;
    }
    let mut made: Vec<String> = Vec::new();
    let list = crate::git::read(cwd, &["worktree", "list", "--porcelain"]).unwrap_or_default();
    for path in list.lines().filter_map(|l| l.strip_prefix("worktree ")) {
        // `.git` is written once, as the worktree is made; the main checkout's is a folder.
        let new = std::fs::metadata(Path::new(path).join(".git"))
            .is_ok_and(|m| m.is_file() && m.modified().is_ok_and(|t| t.elapsed().is_ok_and(|a| a < RECENT)));
        if new {
            made.push(path.to_string());
        }
    }
    let known: Vec<String> = effects.iter().filter(|e| !unknown(e)).map(|e| e.what.clone()).collect();
    let mut out: Vec<Effect> = Vec::new();
    for e in effects {
        let fits: Vec<&String> = match e.what.split('`').nth(1).filter(|_| unknown(&e)) {
            Some(written) => made.iter().filter(|p| fits(written, p)).collect(),
            None => vec![],
        };
        // Any new worktree fits a name that is all variable: only a single one is surely it.
        let vague = e.what.split('`').nth(1).is_some_and(|w| literal(w).is_empty());
        if fits.is_empty() || (vague && fits.len() > 1) {
            out.push(e);
            continue;
        }
        for path in fits {
            let named = added_worktree(path);
            if !known.contains(&named.what) && !out.contains(&named) {
                out.push(named);
            }
        }
    }
    out
}

/// The parts of a written path that are known, without `..`.
fn literal(written: &str) -> Vec<String> {
    let plain = VAR.replace_all(written, "\0").replace(OUTPUT, "\0");
    plain
        .split('\0')
        .map(|p| p.trim_start_matches("../").trim_start_matches("./"))
        .filter(|p| !p.is_empty() && *p != "/")
        .map(String::from)
        .collect()
}

/// Whether a path has the known parts of the written one, in order, the last at its end.
fn fits(written: &str, path: &str) -> bool {
    let parts = literal(written);
    let mut rest = path;
    for p in &parts {
        let Some(i) = rest.find(p.as_str()) else { return false };
        rest = &rest[i + p.len()..];
    }
    let ends = !VAR.replace_all(written, "\0").replace(OUTPUT, "\0").ends_with('\0');
    !ends || parts.last().is_none_or(|p| path.ends_with(p.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_path_fits_the_worktrees_it_made() {
        assert!(fits("../garden-gh-$N", "/work/garden-gh-7") && !fits("../garden-gh-$N", "/work/garden-wt"));
        assert!(fits("wt/$n/app", "/work/garden/wt/a/app") && !fits("wt/$n/app", "/work/garden/wt/a/web"));
        assert!(fits("$D", "/anything") && literal("$D").is_empty() && literal("$(…)").is_empty());
    }

    #[test]
    fn names_the_worktrees_a_loop_made() {
        let t = std::env::temp_dir().join(format!("gm-wtloop-{}", uuid::Uuid::new_v4().simple()));
        let main = t.join("garden");
        std::fs::create_dir_all(&main).unwrap();
        let main = main.canonicalize().unwrap();
        crate::git::run(&main, &["init", "-q", "-b", "main"]).unwrap();
        let who = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
        crate::git::run(&main, &[&who[..], &["commit", "-q", "--allow-empty", "-m", "x"]].concat()).unwrap();
        for n in ["7", "8"] {
            crate::git::run(&main, &["worktree", "add", "-q", &format!("../garden-gh-{n}")]).unwrap();
        }
        let cmd = "for N in $(seq 7 8); do git worktree add ../garden-gh-$N; done";
        let read = |cmd: &str| super::super::locate(super::super::recognize(cmd, ""), cmd, &main);
        let undos: Vec<String> = read(cmd).into_iter().filter_map(|e| e.undo).collect();
        let top = main.parent().unwrap().display().to_string();
        assert_eq!(undos, [7, 8].map(|n| format!("git worktree remove {top}/garden-gh-{n}")));
        // Two could be meant: neither is said to be it.
        assert!(read("git worktree add $D")[0].undo.is_none());
        std::fs::remove_dir_all(&t).unwrap();
    }
}
