//! A checkout's state as git objects: its files byte for byte, its index, and what a merge under
//! way needs. Written with a copy of the index, never the checkout's own.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use super::{FILE_MAX, FILES_MAX, File, LeftOut, Merging, Snapshot, Stash, TOTAL_MAX};

/// What git keeps beside the index while a merge, cherry-pick or revert waits for a commit.
const MERGING: &[&str] = &["MERGE_HEAD", "MERGE_MSG", "MERGE_MODE", "CHERRY_PICK_HEAD", "REVERT_HEAD"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// None: a repository without a commit.
    pub head: Option<String>,
    /// None: HEAD is detached.
    pub branch: Option<String>,
    /// The tree of the files as they are in the checkout.
    pub work: String,
    /// The tree of the index, without `unmerged` and `intended`.
    pub index: String,
    /// What isn't committed. Their blobs hold the checkout's bytes; every other file's holds what
    /// git has, which its filters turn into the checkout's.
    #[serde(default)]
    pub files: Vec<File>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<LeftOut>,
    /// Index entries of files in conflict: `<mode> <blob> <stage>\t<path>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmerged: Vec<String>,
    /// `git add -N`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intended: Vec<String>,
    #[serde(default, skip_serializing_if = "Merging::is_empty")]
    pub merging: Merging,
    /// It was taken in the middle of a rebase (or `git am`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rebasing: bool,
}

/// A path that two trees have differently.
pub struct Changed {
    pub path: String,
    was: String,
    /// `000000` when the second tree doesn't have it.
    pub mode: String,
    pub oid: String,
}

impl Changed {
    pub fn gone(&self) -> bool {
        self.mode == "000000"
    }

    pub fn is_new(&self) -> bool {
        self.was == "000000"
    }

    pub fn is_submodule(&self) -> bool {
        self.mode == "160000" || self.was == "160000"
    }
}

/// What `c` printed, given `input`.
pub fn pipe(c: &mut Command, input: &[u8]) -> Result<Vec<u8>> {
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let input = input.to_vec();
    // It may print more than a pipe holds before it has read everything.
    let feed = std::thread::spawn(move || stdin.write_all(&input));
    let o = child.wait_with_output()?;
    let _ = feed.join();
    if !o.status.success() {
        bail!("git: {}", String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(o.stdout)
}

/// git in one checkout, with a scratch folder for index copies.
pub struct Git<'a> {
    pub root: &'a Path,
    pub dir: PathBuf,
    tmp: PathBuf,
    /// Where new objects go, when not into the repository, and where the repository's are.
    apart: Option<(PathBuf, PathBuf)>,
    /// The name of no object.
    zero: String,
}

impl Drop for Git<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

/// A path as `hash-object --stdin-paths` reads it: one a line, quoted as in C when it has to be.
fn line_of(p: &Path) -> String {
    let s = p.to_string_lossy();
    if !s.contains(['\n', '"', '\\']) {
        return format!("{s}\n");
    }
    format!("\"{}\"\n", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
}

impl<'a> Git<'a> {
    /// `apart`: leave the repository without the objects this writes.
    pub fn new(root: &'a Path, apart: bool) -> Result<Git<'a>> {
        let out = crate::git::try_read(
            root,
            &["rev-parse", "--path-format=absolute", "--show-object-format", "--git-dir", "--git-path", "objects"],
        )?;
        let mut lines = out.lines();
        let (Some(format), Some(dir), Some(objects)) = (lines.next(), lines.next(), lines.next()) else {
            bail!("no git folder")
        };
        let zero = "0".repeat(if format == "sha256" { 64 } else { 40 });
        let (dir, objects) = (PathBuf::from(dir), PathBuf::from(objects));
        let tmp = std::env::temp_dir().join(format!("gm-snapshot-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(tmp.join("objects"))?;
        let apart = apart.then(|| (tmp.join("objects"), objects));
        Ok(Git { root, dir, tmp, apart, zero })
    }

    fn command(&self, index: Option<&Path>) -> Command {
        let mut c = crate::git::read_command(self.root);
        if let Some(i) = index {
            c.env("GIT_INDEX_FILE", i);
        }
        if let Some((new, old)) = &self.apart {
            c.env("GIT_OBJECT_DIRECTORY", new).env("GIT_ALTERNATE_OBJECT_DIRECTORIES", old);
        }
        // Snapshots are gittem's: not signed, nor made in the person's name.
        for who in ["AUTHOR", "COMMITTER"] {
            c.env(format!("GIT_{who}_NAME"), "gittem").env(format!("GIT_{who}_EMAIL"), "gittem@localhost");
        }
        c
    }

    pub fn bytes(&self, index: Option<&Path>, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>> {
        pipe(self.command(index).args(args), input.unwrap_or_default())
            .map_err(|e| anyhow!("{}: {e}", args.first().unwrap_or(&"")))
    }

    pub fn run(&self, index: Option<&Path>, args: &[&str], input: Option<&[u8]>) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.bytes(index, args, input)?).trim().to_string())
    }

    pub fn exists(&self, refname: &str) -> bool {
        self.run(None, &["rev-parse", "--verify", "--quiet", refname], None).is_ok()
    }

    /// A path of its own for an index to make.
    pub fn scratch(&self, name: &str) -> PathBuf {
        self.tmp.join(name)
    }

    /// A copy of the checkout's index, under a name of its own.
    pub fn index(&self, name: &str) -> Result<PathBuf> {
        let to = self.tmp.join(name);
        let from = self.dir.join("index");
        if from.exists() {
            std::fs::copy(from, &to)?;
        }
        Ok(to)
    }

    /// What `git status` lists: the code and the path of each file, new files one by one.
    pub fn status(&self) -> Result<Vec<(String, String)>> {
        let args =
            ["status", "--porcelain=v1", "-z", "--no-renames", "--untracked-files=all", "--ignore-submodules=all"];
        let out = self.bytes(None, &args, None)?;
        // A name that isn't UTF-8 can't be written down here: it shows as left out.
        let entry = |e: &[u8]| {
            let s = String::from_utf8_lossy(e);
            Some((s.get(..2)?.to_string(), s.get(3..)?.to_string()))
        };
        Ok(out.split(|b| *b == 0).filter(|e| e.len() > 3).filter_map(entry).collect())
    }

    pub fn stashes(&self) -> Vec<Stash> {
        let out = self.run(None, &["stash", "list", "--format=%H %gs"], None).unwrap_or_default();
        let one = |l: &str| {
            let (oid, message) = l.split_once(' ')?;
            Some(Stash { oid: oid.into(), message: message.into() })
        };
        out.lines().filter_map(one).take(50).collect()
    }

    pub fn head(&self) -> Option<String> {
        self.run(None, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"], None).ok().filter(|h| !h.is_empty())
    }

    pub fn branch(&self) -> Option<String> {
        self.run(None, &["symbolic-ref", "--quiet", "--short", "HEAD"], None).ok().filter(|h| !h.is_empty())
    }

    pub fn rebasing(&self) -> bool {
        ["rebase-merge", "rebase-apply"].iter().any(|d| self.dir.join(d).exists())
    }

    pub fn merging(&self) -> Merging {
        let read = |f: &&str| Some((f.to_string(), std::fs::read_to_string(self.dir.join(f)).ok()?));
        let all: Merging = MERGING.iter().filter_map(read).collect();
        // A message left from a merge that is over says nothing by itself.
        if all.keys().any(|k| k.ends_with("_HEAD")) { all } else { Merging::new() }
    }

    pub fn put_merging(&self, m: &Merging) -> Result<()> {
        for f in MERGING {
            match m.get(*f) {
                Some(text) => std::fs::write(self.dir.join(f), text)?,
                None => drop(std::fs::remove_file(self.dir.join(f))),
            }
        }
        Ok(())
    }

    /// The blobs of files in the checkout, byte for byte: a link's holds where it points.
    pub fn hash(&self, paths: &[&str], write: bool) -> Result<Vec<String>> {
        let mut input = String::new();
        for (i, p) in paths.iter().enumerate() {
            let at = self.root.join(p);
            if at.is_symlink() {
                use std::os::unix::ffi::OsStrExt;
                let link = self.tmp.join(format!("link-{i}"));
                std::fs::write(&link, std::fs::read_link(&at)?.as_os_str().as_bytes())?;
                input += &line_of(&link);
            } else {
                input += &line_of(&at);
            }
        }
        if input.is_empty() {
            return Ok(vec![]);
        }
        let mut args = vec!["hash-object", "--no-filters", "--stdin-paths"];
        if write {
            args.push("-w");
        }
        let out = self.run(None, &args, Some(input.as_bytes()))?;
        let oids: Vec<String> = out.lines().map(String::from).collect();
        if oids.len() != paths.len() {
            bail!("hash-object answered for {} of {} files", oids.len(), paths.len());
        }
        Ok(oids)
    }

    /// Write the checkout as it is. `listed`: its `git status`; `also`: more files to have.
    pub fn state(&self, listed: Vec<(String, String)>, also: &[String]) -> Result<State> {
        let mut unmerged = Vec::new();
        let conflict = |code: &str| code.contains('U') || matches!(code, "AA" | "DD");
        if listed.iter().any(|(c, _)| conflict(c)) {
            let out = self.bytes(None, &["ls-files", "-u", "-z"], None)?;
            unmerged = String::from_utf8_lossy(&out).split('\0').filter(|l| !l.is_empty()).map(String::from).collect();
        }
        let intended: Vec<String> = listed.iter().filter(|(c, _)| c == " A").map(|(_, p)| p.clone()).collect();
        let mut kept: Vec<(String, u64, &str)> = Vec::new();
        let (mut files, mut left_out) = (Vec::new(), Vec::new());
        // The files git tracks first: new ones can be a whole folder somebody forgot to ignore.
        let mut order: Vec<(bool, u64, &String)> = Vec::new();
        for (code, p) in &listed {
            let size = self.root.join(p).symlink_metadata().map_or(0, |m| m.len());
            order.push((code == "??", if code == "??" { size } else { 0 }, p));
        }
        order.extend(also.iter().filter(|p| !listed.iter().any(|(_, l)| l == *p)).map(|p| (true, 0, p)));
        order.sort();
        let mut total = 0;
        for (_, _, p) in order {
            let at = self.root.join(p);
            let Ok(m) = at.symlink_metadata() else {
                if p.contains('\u{fffd}') {
                    left_out.push(LeftOut { path: p.clone(), why: "its name isn't UTF-8".into() });
                } else if !also.contains(p) {
                    files.push(File { path: p.clone(), oid: None, size: 0 });
                }
                continue;
            };
            let mut skip = |why: &str| left_out.push(LeftOut { path: p.clone(), why: why.into() });
            let size = m.len();
            if m.is_dir() {
                if p.ends_with('/') {
                    skip("a repository of its own");
                } else if !also.contains(p) {
                    // A file git tracks, where a folder is now.
                    files.push(File { path: p.clone(), oid: None, size: 0 });
                }
            } else if !m.is_file() && !m.is_symlink() {
                skip("not a file");
            } else if size > FILE_MAX {
                skip(&format!("over {} MB", FILE_MAX >> 20));
            } else if total + size > TOTAL_MAX || kept.len() >= FILES_MAX {
                skip("too much for one snapshot");
            } else if m.is_file() && std::fs::File::open(&at).is_err() {
                skip("can't be read");
            } else {
                use std::os::unix::fs::PermissionsExt;
                let run = m.permissions().mode() & 0o100 != 0;
                let mode = if m.is_symlink() {
                    "120000"
                } else if run {
                    "100755"
                } else {
                    "100644"
                };
                total += size;
                kept.push((p.clone(), size, mode));
            }
        }
        let oids = self.hash(&kept.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(), true)?;

        // The index: as it is, without what a tree can't hold.
        let index = self.index("staged")?;
        let conflicts: std::collections::BTreeSet<&str> =
            unmerged.iter().filter_map(|l| l.split_once('\t')).map(|(_, p)| p).collect();
        let without: String = conflicts.iter().map(|p| self.without(p)).collect();
        self.set(Some(&index), &without)?;
        let staged = self.run(Some(&index), &["write-tree"], None)?;

        // The files: the index, with what differs from it in the checkout.
        let mut lines = String::new();
        for f in &files {
            lines += &self.without(&f.path);
        }
        for ((p, size, mode), oid) in kept.into_iter().zip(oids) {
            lines += &format!("{mode} {oid}\t{p}\0");
            files.push(File { path: p, oid: Some(oid), size });
        }
        let work = match lines.is_empty() {
            true => staged.clone(),
            false => {
                self.set(Some(&index), &lines)?;
                self.run(Some(&index), &["write-tree"], None)?
            }
        };
        files.sort_by(|a, b| a.path.cmp(&b.path));
        left_out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(State {
            head: self.head(),
            branch: self.branch(),
            work,
            index: staged,
            files,
            left_out,
            unmerged,
            intended,
            merging: self.merging(),
            rebasing: self.rebasing(),
        })
    }

    /// The line for [`Git::set`] that takes a path out of an index.
    pub fn without(&self, path: &str) -> String {
        format!("0 {}\t{path}\0", self.zero)
    }

    /// Set entries of an index (the checkout's own with None): `<mode> <blob>\t<path>`, each ended
    /// by a NUL.
    pub fn set(&self, index: Option<&Path>, lines: &str) -> Result<()> {
        if !lines.is_empty() {
            self.run(index, &["update-index", "-z", "--index-info"], Some(lines.as_bytes()))?;
        }
        Ok(())
    }

    /// The commit of a snapshot. Its parents keep everything it names from being collected.
    pub fn commit(&self, s: &Snapshot) -> Result<String> {
        let mut parents: Vec<String> = s.state.head.iter().cloned().collect();
        let mut keep = |tree: &str, what: &str| -> Result<()> {
            parents.push(self.run(None, &["commit-tree", tree], Some(what.as_bytes()))?);
            Ok(())
        };
        keep(&s.state.index, "gittem: the index of a snapshot\n")?;
        if !s.state.unmerged.is_empty() {
            let blob = |(i, l): (usize, &String)| Some(format!("100644 blob {}\t{i}\0", l.split(' ').nth(1)?));
            let lines: String = s.state.unmerged.iter().enumerate().filter_map(blob).collect();
            let tree = self.run(None, &["mktree", "-z", "--missing"], Some(lines.as_bytes()))?;
            keep(&tree, "gittem: the sides of a conflict\n")?;
        }
        parents.extend(s.stashes.iter().map(|x| x.oid.clone()));
        let heads = s.state.merging.iter().filter(|(k, _)| k.ends_with("_HEAD"));
        parents.extend(heads.flat_map(|(_, v)| v.lines().map(|l| l.trim().to_string())));
        let mut args = vec!["commit-tree", s.state.work.as_str()];
        for p in &parents {
            args.extend(["-p", p]);
        }
        let text = format!("gittem snapshot: {}\n\n{}\n", s.reason().replace('\n', " "), serde_json::to_string(s)?);
        self.run(None, &args, Some(text.as_bytes()))
    }

    /// The files that differ between two trees.
    pub fn diff(&self, from: &str, to: &str) -> Result<Vec<Changed>> {
        if from == to {
            return Ok(vec![]);
        }
        let out =
            self.bytes(None, &["diff-tree", "-r", "-z", "--raw", "--no-renames", "--no-abbrev", from, to], None)?;
        let text = String::from_utf8_lossy(&out);
        let mut parts = text.split('\0');
        let mut all = Vec::new();
        while let (Some(how), Some(path)) = (parts.next(), parts.next()) {
            let w: Vec<&str> = how.trim_start_matches(':').split(' ').collect();
            let [was, mode, _, oid, _] = w[..] else { bail!("diff-tree printed {how:?}") };
            all.push(Changed { path: path.into(), was: was.into(), mode: mode.into(), oid: oid.into() });
        }
        Ok(all)
    }
}
