//! Changes a merge would drop (I17). A branch deletes or mostly rewrites a file, and meanwhile the
//! base fixes something in it. git asks once, as a conflict; whoever keeps their side hears nothing
//! more, and the fix is gone unless someone carried it to where that code went. This finds the
//! file and the base's commits, before the branch merges the base in and after.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

use serde::Serialize;

use crate::git;

/// A rewrite counts from this many lines gone: half of a five-line file is an edit.
const MIN_LINES: usize = 10;
/// Commits named for each file.
const MAX_COMMITS: usize = 5;

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Report {
    /// The ref the branch is measured against.
    pub base: String,
    pub files: Vec<Dropped>,
    /// Why nothing could be said, which isn't the same as nothing found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_checked: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Dropped {
    pub path: String,
    /// `deleted` or `rewritten`.
    pub how: &'static str,
    /// Where it is now, when the branch renamed it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub now: Option<String>,
    /// Lines of it that are gone, of how many.
    pub lines_gone: usize,
    pub lines: usize,
    /// The base's commits that changed it since the branch started, newest first.
    pub commits: Vec<BaseCommit>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BaseCommit {
    pub commit: String,
    pub subject: String,
    /// The branch has it, so git won't ask about it again.
    pub merged: bool,
}

/// The branch checked out at `root` (`tip`: a commit instead, without what isn't committed)
/// against `base`. None when there is no branch to speak of.
pub fn check(root: &Path, base: &str, tip: Option<&str>) -> Option<Report> {
    let sha = |r: &str| git::read_trimmed(root, &["rev-parse", "--verify", "--quiet", &format!("{r}^{{commit}}")]);
    let (head, base_sha) = (sha(tip.unwrap_or("HEAD"))?, sha(base)?);
    let mut out = Report { base: base.to_string(), ..Default::default() };
    if git::read_trimmed(root, &["rev-parse", "--is-shallow-repository"]).as_deref() == Some("true") {
        out.not_checked = Some("this clone is shallow: its history may stop after the branch started".into());
        return Some(out);
    }
    let Some(mb) = git::read_trimmed(root, &["merge-base", &head, &base_sha]).filter(|s| !s.is_empty()) else {
        out.not_checked = Some(format!("the branch and `{base}` have no commit in common"));
        return Some(out);
    };
    // Where the branch started. The merge base won't do: it moves each time the base is merged in.
    let own = git::read_trimmed(root, &["rev-list", "--first-parent", &head, "--not", &base_sha])?;
    let fork = match own.lines().last() {
        Some(oldest) => sha(&format!("{oldest}^1"))?,
        None => mb.clone(),
    };
    if fork == base_sha {
        return Some(out);
    }
    let lost = losses(root, &mb, tip.map(|_| head.as_str()));
    if lost.is_empty() {
        return Some(out);
    }
    // Of those, what the base changed since, and still has.
    let theirs =
        git::read(root, &["diff", "--name-status", "--no-renames", "-z", &fork, &base_sha]).unwrap_or_default();
    let theirs: Vec<&str> = theirs.split('\0').filter(|s| !s.is_empty()).collect();
    let changed: HashSet<&str> = theirs.chunks(2).filter(|c| c[0] != "D").filter_map(|c| c.get(1).copied()).collect();
    for mut l in lost.into_iter().filter(|l| changed.contains(l.path.as_str())) {
        let text = git::read(root, &["show", &format!("{mb}:{}", l.path)]).unwrap_or_default();
        l.lines = text.lines().count();
        if l.how == "rewritten" && l.lines_gone * 2 < l.lines {
            continue;
        }
        if !lockfile(&l.path) && !crate::index::is_generated(&l.path, &text) {
            out.files.push(l);
        }
    }
    name_commits(root, &fork, &base_sha, &head, &mut out.files);
    out.files.retain(|f| !f.commits.is_empty());
    Some(out)
}

/// [`check`] on commits only, remembered: the same two commits give the same answer.
pub fn cached(root: &Path, base: &str, tip: &str) -> Option<Report> {
    type Seen = HashMap<(String, String, String), Option<Report>>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let base_sha = git::read_trimmed(root, &["rev-parse", "--verify", "--quiet", base])?;
    let key = (tip.to_string(), base_sha, base.to_string());
    if let Some(r) = SEEN.lock().unwrap().get_or_insert_default().get(&key) {
        return r.clone();
    }
    let r = check(root, base, Some(tip));
    let mut seen = SEEN.lock().unwrap();
    let seen = seen.get_or_insert_default();
    if seen.len() > 2000 {
        seen.clear();
    }
    seen.insert(key, r.clone());
    r
}

/// The files the branch deletes, or takes lines out of, against `mb`. Renames are followed.
fn losses(root: &Path, mb: &str, tip: Option<&str>) -> Vec<Dropped> {
    let run = |what: &str| {
        let mut args = vec!["diff", what, "-M", "-z", mb];
        args.extend(tip);
        git::read(root, &args).unwrap_or_default()
    };
    let status = run("--name-status");
    let mut gone: Vec<String> = Vec::new();
    let mut it = status.split('\0').filter(|s| !s.is_empty());
    while let (Some(st), Some(path)) = (it.next(), it.next()) {
        match st.as_bytes()[0] {
            b'D' => gone.push(path.to_string()),
            b'R' | b'C' => {
                it.next();
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    let numstat = run("--numstat");
    let mut it = numstat.split('\0');
    while let Some(rec) = it.next().filter(|r| !r.is_empty()) {
        let mut f = rec.splitn(3, '\t');
        let (_, del, path) = (f.next(), f.next(), f.next().unwrap_or(""));
        // A rename has an empty path here, then the old one and the new one.
        let (path, now) = if path.is_empty() {
            (it.next().unwrap_or("").to_string(), it.next().map(String::from))
        } else {
            (path.to_string(), None)
        };
        // Binary files have no line counts.
        let Some(del) = del.and_then(|d| d.parse::<usize>().ok()) else { continue };
        let how = if gone.contains(&path) { "deleted" } else { "rewritten" };
        if how == "deleted" || del >= MIN_LINES {
            out.push(Dropped { path, how, now, lines_gone: del, lines: 0, commits: vec![] });
        }
    }
    out
}

/// The base's own commits on each file since `fork`: a merged pull request counts as one.
fn name_commits(root: &Path, fork: &str, base: &str, head: &str, files: &mut [Dropped]) {
    if files.is_empty() {
        return;
    }
    let range = format!("{fork}..{base}");
    let mut args = vec![
        "-c",
        "core.quotePath=false",
        "log",
        "--first-parent",
        "-m",
        "--name-only",
        "--no-renames",
        "--format=%x01%H%x09%P%x09%s",
    ];
    args.extend([range.as_str(), "--"]);
    let paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
    args.extend(paths.iter().map(String::as_str));
    let log = git::read(root, &args).unwrap_or_default();
    let ancestor = |a: &str, b: &str| {
        git::command(root).args(["merge-base", "--is-ancestor", a, b]).status().is_ok_and(|s| s.success())
    };
    for entry in log.split('\u{1}').skip(1) {
        let mut lines = entry.lines();
        let mut f = lines.next().unwrap_or("").splitn(3, '\t');
        let (Some(c), Some(parents)) = (f.next(), f.next()) else { continue };
        let subject = f.next().unwrap_or("");
        let touched: HashSet<&str> = lines.filter(|l| !l.is_empty()).collect();
        let mut of: Vec<&mut Dropped> =
            files.iter_mut().filter(|f| f.commits.len() < MAX_COMMITS && touched.contains(f.path.as_str())).collect();
        // The branch's own earlier work, merged into the base, isn't the base's.
        if of.is_empty() || parents.split(' ').nth(1).is_some_and(|p| ancestor(p, fork)) {
            continue;
        }
        let named = BaseCommit {
            commit: c.chars().take(10).collect(),
            subject: subject.to_string(),
            merged: ancestor(c, head),
        };
        of.iter_mut().for_each(|f| f.commits.push(named.clone()));
    }
}

fn lockfile(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.ends_with(".lock")
        || name.ends_with("-lock.json")
        || name.ends_with("-lock.yaml")
        || matches!(name, "go.sum" | "packages.lock.json" | "bun.lockb" | "npm-shrinkwrap.json")
}

impl Dropped {
    /// One sentence and a question: often the change really isn't needed any more.
    pub fn ask(&self, base: &str) -> String {
        let named: Vec<String> = self
            .commits
            .iter()
            .take(2)
            .map(|c| {
                let subject: String = c.subject.chars().take(80).collect();
                format!("{} \"{subject}\"{}", c.commit, if c.merged { ", merged here" } else { "" })
            })
            .collect();
        let more = match self.commits.len() {
            0..=2 => String::new(),
            MAX_COMMITS => " and more".into(),
            n => format!(" and {} more", n - 2),
        };
        let does = match (self.how, &self.now) {
            ("deleted", _) => "deletes it".to_string(),
            (_, Some(n)) => format!("moves it to `{n}` without {} of its {} lines", self.lines_gone, self.lines),
            _ => format!("rewrites {} of its {} lines", self.lines_gone, self.lines),
        };
        format!(
            "`{base}` changed `{}` after this branch started ({}{more}), and this branch {does}. Is that change still \
             needed somewhere?",
            self.path,
            named.join("; ")
        )
    }
}

impl Report {
    /// Every file as [`Dropped::ask`] puts it, the first few of many.
    pub fn lines(&self) -> Vec<String> {
        let mut v: Vec<String> = self.files.iter().take(5).map(|f| f.ask(&self.base)).collect();
        if self.files.len() > 5 {
            let rest: Vec<String> = self.files.iter().skip(5).take(10).map(|f| format!("`{}`", f.path)).collect();
            v.push(format!("The same goes for {} more files: {}", self.files.len() - 5, rest.join(", ")));
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Repo(std::path::PathBuf);

    impl Repo {
        fn new(name: &str) -> Repo {
            let d = std::env::temp_dir().join(format!("gm-dropped-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            let r = Repo(d);
            r.git(&["init", "-q", "-b", "main"]);
            r.write("parse.py", &body("a")).write("keep.py", &body("k")).write("uv.lock", &body("l"));
            r.commit("start");
            r.git(&["checkout", "-q", "-b", "feat"]);
            r
        }
        fn git(&self, args: &[&str]) -> bool {
            let mut a = vec!["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"];
            a.extend(args);
            git::command(&self.0).args(a).output().unwrap().status.success()
        }
        fn write(&self, p: &str, text: &str) -> &Repo {
            std::fs::write(self.0.join(p), text).unwrap();
            self
        }
        fn commit(&self, m: &str) {
            self.git(&["add", "-A"]);
            assert!(self.git(&["commit", "-q", "-m", m]), "{m}");
        }
        /// `main` changes a line of `path`.
        fn fix(&self, path: &str) {
            self.git(&["checkout", "-q", "main"]);
            let t = std::fs::read_to_string(self.0.join(path)).unwrap().replacen("line 3 ", "line 3 fixed ", 1);
            self.write(path, &t).commit(&format!("fix: a bug in {path}"));
            self.git(&["checkout", "-q", "feat"]);
        }
        /// Merge `main` and keep the branch's side of what conflicts.
        fn merge_keeping_ours(&self) {
            self.git(&["merge", "-q", "--no-edit", "main"]);
            self.git(&["rm", "-q", "--cached", "--ignore-unmatch", "parse.py"]);
            self.git(&["checkout", "--ours", "."]);
        }
        fn found(&self) -> Vec<(String, &'static str, bool)> {
            let r = check(&self.0, "main", None).unwrap();
            assert_eq!(r.not_checked, None);
            r.files.iter().map(|f| (f.path.clone(), f.how, f.commits[0].merged)).collect()
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn body(tag: &str) -> String {
        (0..30).map(|i| format!("line {i} of {tag}\n")).collect()
    }

    #[test]
    fn a_deletion_is_asked_about_before_and_after_the_merge() {
        let r = Repo::new("delete");
        std::fs::remove_file(r.0.join("parse.py")).unwrap();
        assert!(r.found().is_empty(), "the base hasn't touched it");
        r.commit("drop the parser");
        r.fix("parse.py");
        r.fix("keep.py");
        assert_eq!(r.found(), [("parse.py".to_string(), "deleted", false)]);
        r.merge_keeping_ours();
        std::fs::remove_file(r.0.join("parse.py")).ok();
        r.commit("merge main");
        assert_eq!(r.found(), [("parse.py".to_string(), "deleted", true)]);
        let rep = check(&r.0, "main", None).unwrap();
        let said = rep.lines().remove(0);
        assert!(
            said.contains("\"fix: a bug in parse.py\", merged here), and this branch deletes it. Is that"),
            "{said}"
        );
        // The base deletes it too: nothing left to lose.
        r.git(&["checkout", "-q", "main"]);
        r.git(&["rm", "-q", "parse.py"]);
        r.commit("remove it here too");
        r.git(&["checkout", "-q", "feat"]);
        assert!(r.found().is_empty());
    }

    #[test]
    fn a_rewrite_counts_and_an_edit_does_not() {
        let r = Repo::new("rewrite");
        r.write("parse.py", &body("b")).write("uv.lock", &body("m"));
        r.write("keep.py", &body("k").replace("line 9 ", "line nine "));
        r.commit("rewrite the parser");
        for f in ["parse.py", "keep.py", "uv.lock"] {
            r.fix(f);
        }
        assert_eq!(r.found(), [("parse.py".to_string(), "rewritten", false)]);
        r.merge_keeping_ours();
        r.write("parse.py", &body("b"));
        r.commit("merge main");
        assert_eq!(r.found(), [("parse.py".to_string(), "rewritten", true)]);
        assert!(cached(&r.0, "main", "HEAD").unwrap().files.len() == 1);
    }

    #[test]
    fn a_renamed_file_keeps_its_changes_and_a_rebase_starts_over() {
        let r = Repo::new("rename");
        r.git(&["mv", "parse.py", "reader.py"]);
        r.commit("rename it");
        r.fix("parse.py");
        assert!(r.found().is_empty(), "git carries the fix into the renamed file");
        let r = Repo::new("rebase");
        r.write("other.py", "x\n").commit("other work");
        r.fix("parse.py");
        assert!(r.git(&["rebase", "-q", "main"]));
        std::fs::remove_file(r.0.join("parse.py")).unwrap();
        r.commit("drop it, fix and all");
        assert!(r.found().is_empty(), "the branch starts after the fix now");
    }

    #[test]
    fn a_shallow_clone_says_it_was_not_checked() {
        let r = Repo::new("shallow");
        r.git(&["rm", "-q", "parse.py"]);
        r.commit("drop it");
        r.fix("parse.py");
        let to = r.0.with_extension("clone");
        let _ = std::fs::remove_dir_all(&to);
        let url = format!("file://{}", r.0.display());
        assert!(r.git(&[
            "clone",
            "-q",
            "--depth",
            "1",
            "--no-single-branch",
            "-b",
            "feat",
            &url,
            to.to_str().unwrap()
        ]));
        let rep = check(&to, "origin/main", None).unwrap();
        assert!(rep.files.is_empty() && rep.not_checked.unwrap().contains("shallow"));
        let _ = std::fs::remove_dir_all(&to);
    }
}
