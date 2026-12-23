//! The files of a checkout as they are on disk, each with git's id for its content.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use super::{Matcher, Ready};
use crate::git;

#[derive(Clone, Default)]
pub struct Files {
    /// Path to content id: tracked and untracked files, and the ignored ones generators write.
    pub ids: BTreeMap<String, String>,
    pub ignored: BTreeSet<String>,
}

fn list(root: &Path, args: &[&str]) -> Vec<String> {
    let out = git::read(root, args).unwrap_or_default();
    out.split('\0').filter(|p| !p.is_empty()).map(String::from).collect()
}

/// git's ids for files as they are now, so committing one doesn't change its id.
fn hash(root: &Path, paths: &[String]) -> Option<Vec<String>> {
    let mut child = git::read_command(root)
        .args(["hash-object", "--stdin-paths"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let text = paths.join("\n") + "\n";
    let feed = std::thread::spawn(move || stdin.write_all(text.as_bytes()));
    let out = child.wait_with_output().ok()?;
    let _ = feed.join();
    let ids: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().map(String::from).collect();
    (ids.len() == paths.len()).then_some(ids)
}

impl Files {
    /// Every file git doesn't ignore: ids from the index, and from disk for those that differ.
    pub fn read(root: &Path) -> Files {
        let mut ids = BTreeMap::new();
        for rec in list(root, &["ls-files", "-s", "-z"]) {
            // "<mode> <id> <stage>\t<path>"
            if let Some((meta, path)) = rec.split_once('\t')
                && let Some(id) = meta.split(' ').nth(1)
            {
                ids.insert(path.to_string(), id.to_string());
            }
        }
        let mut f = Files { ids, ignored: BTreeSet::new() };
        f.reread(root, list(root, &["ls-files", "-m", "-o", "--exclude-standard", "-z"]));
        f
    }

    /// The same, with the ignored files the generators write.
    pub fn with_outputs(root: &Path, all: &[Ready]) -> Files {
        let mut f = Files::read(root);
        let mut under: Vec<&str> = Vec::new();
        for o in all.iter().flat_map(|r| &r.g.outputs).filter(|o| !o.starts_with('!')) {
            // The folder before the first glob; none would list everything ignored.
            let fixed = match o.find(['*', '?', '[', '{']) {
                Some(i) => o[..i].rsplit_once('/').map_or("", |(d, _)| d),
                None => o.as_str(),
            };
            if !fixed.is_empty() {
                under.push(fixed);
            }
        }
        if under.is_empty() {
            return f;
        }
        let mut args = vec!["--literal-pathspecs", "ls-files", "-o", "-i", "--exclude-standard", "-z", "--"];
        args.extend(under);
        let found: Vec<String> =
            list(root, &args).into_iter().filter(|p| all.iter().any(|r| r.outputs.is_match(p))).collect();
        f.ignored = found.iter().cloned().collect();
        f.reread(root, found);
        f
    }

    fn reread(&mut self, root: &Path, paths: Vec<String>) {
        let (there, gone): (Vec<String>, Vec<String>) =
            paths.into_iter().partition(|p| !p.contains('\n') && root.join(p).is_file());
        for p in gone {
            self.ids.remove(&p);
        }
        if there.is_empty() {
            return;
        }
        let ids = hash(root, &there).unwrap_or_else(|| {
            let id = |p: &String| std::fs::read(root.join(p)).map(|b| blake3::hash(&b).to_hex().to_string());
            there.iter().map(|p| id(p).unwrap_or_default()).collect()
        });
        self.ids.extend(there.into_iter().zip(ids));
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.ids.keys().map(String::as_str)
    }

    pub fn matching<'a>(&'a self, m: &'a Matcher) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.ids.iter().map(|(p, i)| (p.as_str(), i.as_str())).filter(|(p, _)| m.is_match(p))
    }

    /// The paths whose content differs in `other`, or that only one has.
    pub fn differing(&self, other: &Files) -> Vec<String> {
        let mut out: BTreeSet<&String> =
            self.ids.iter().filter(|(p, i)| other.ids.get(*p) != Some(i)).map(|(p, _)| p).collect();
        out.extend(other.ids.keys().filter(|p| !self.ids.contains_key(*p)));
        out.into_iter().cloned().collect()
    }
}

/// What decides a generator's result: its command and the files it reads.
pub fn inputs_hash(files: &Files, r: &Ready) -> String {
    let mut h = blake3::Hasher::new();
    for s in [&r.g.run, &r.g.dir, r.g.stage.as_ref().unwrap_or(&String::new())] {
        h.update(s.as_bytes());
        h.update(b"\0");
    }
    feed(h, files.ids.iter().filter(|(p, _)| r.reads(p)).map(|(p, i)| (p.as_str(), i.as_str())))
}

pub fn outputs_hash(files: &Files, r: &Ready) -> String {
    feed(blake3::Hasher::new(), files.matching(&r.outputs))
}

fn feed<'a>(mut h: blake3::Hasher, files: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    for (p, i) in files {
        h.update(p.as_bytes());
        h.update(b"\0");
        h.update(i.as_bytes());
        h.update(b"\0");
    }
    h.finalize().to_hex()[..16].to_string()
}
