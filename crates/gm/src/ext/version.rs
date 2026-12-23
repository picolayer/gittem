//! One version of an extension: the files of its folder, read once, and the hash that names them.
//! What a person trusts and what gm runs are both made from these bytes, so a file changed in
//! between can't slip in.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::{Context, Result, bail};

use super::manifest::{self, Manifest, Problem, problem};
use super::{FOLDER, MANIFEST};

const MAX_FILES: usize = 2_000;
const MAX_BYTES: usize = 20 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub bytes: Vec<u8>,
    pub executable: bool,
}

#[derive(Clone, Debug)]
pub struct Version {
    /// Of every file's path, mode and content.
    pub hash: String,
    /// By path inside the extension's folder.
    pub files: BTreeMap<String, File>,
    pub manifest: Result<Manifest, Vec<Problem>>,
}

impl Version {
    /// Write the files to `to`, unless they are there. A half-written copy never has that name.
    pub fn unpack(&self, to: &Path) -> Result<()> {
        if to.is_dir() {
            return Ok(());
        }
        let tmp = to.with_extension(format!("tmp-{}", uuid::Uuid::new_v4().simple()));
        for (path, f) in &self.files {
            let p = tmp.join(path);
            std::fs::create_dir_all(p.parent().unwrap_or(&tmp))?;
            std::fs::write(&p, &f.bytes)?;
            #[cfg(unix)]
            if f.executable {
                std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
            }
        }
        if let Err(e) = std::fs::rename(&tmp, to) {
            let _ = std::fs::remove_dir_all(&tmp);
            // Another gm wrote the same version a moment ago.
            anyhow::ensure!(to.is_dir(), "writing {}: {e}", to.display());
        }
        Ok(())
    }

    /// `folder` is the name of the extension's folder, which has to be its id.
    pub fn new(folder: &str, files: BTreeMap<String, File>, mut problems: Vec<Problem>) -> Version {
        let mut h = blake3::Hasher::new_derive_key("gittem extension version 1");
        for (path, f) in &files {
            for part in [path.as_bytes(), &[u8::from(f.executable)], &f.bytes] {
                h.update(&(part.len() as u64).to_le_bytes());
                h.update(part);
            }
        }
        let manifest = match files.get(MANIFEST) {
            None => Err(vec![problem("", format!("no {MANIFEST}"))]),
            Some(f) => manifest::parse(&String::from_utf8_lossy(&f.bytes)),
        };
        match &manifest {
            Ok(m) => {
                if m.id != folder {
                    problems.push(problem("id", format!("`{}` isn't the folder's name, `{folder}`", m.id)));
                }
                // A path in the command has to be a file, unless a build makes it.
                let program = m.runtime.command[0].strip_prefix("./").unwrap_or(&m.runtime.command[0]);
                let inside =
                    program.contains('/') && !program.starts_with('/') || m.runtime.command[0].starts_with("./");
                if inside && m.runtime.build.is_empty() {
                    match files.get(program) {
                        None => problems.push(problem(
                            "runtime.command[0]",
                            format!("no file `{program}` here (one git ignores doesn't count)"),
                        )),
                        Some(f) if !f.executable => problems
                            .push(problem("runtime.command[0]", format!("`{program}` isn't executable: chmod +x"))),
                        _ => {}
                    }
                }
            }
            Err(p) => problems.extend(p.iter().cloned()),
        }
        // A script named in the command and missing here would only show as a crash later.
        if let Ok(m) = &manifest
            && m.runtime.build.is_empty()
        {
            for (i, a) in m.runtime.command.iter().enumerate().skip(1) {
                let script = [".py", ".js", ".mjs", ".ts", ".rb", ".sh"].iter().any(|e| a.ends_with(e));
                if script && !a.starts_with(['/', '-']) && !files.contains_key(a.trim_start_matches("./")) {
                    problems.push(problem(format!("runtime.command[{i}]"), format!("no file `{a}` here")));
                }
            }
        }
        let manifest = if problems.is_empty() { manifest } else { Err(problems) };
        Version { hash: h.finalize().to_hex().to_string(), files, manifest }
    }
}

/// Files by extension folder, from (path inside `.gittem/extensions`, file or why it can't be
/// one). A file directly in there, such as a README, belongs to no extension.
fn group(all: impl Iterator<Item = (String, Result<File, &'static str>)>) -> BTreeMap<String, Version> {
    let mut by: BTreeMap<String, (BTreeMap<String, File>, Vec<Problem>)> = BTreeMap::new();
    for (path, file) in all {
        let (folder, rest) = match (path.split_once('/'), &file) {
            (Some((f, r)), _) => (f, r),
            // A link in place of the whole folder.
            (None, Err(_)) => (path.as_str(), ""),
            (None, Ok(_)) => continue,
        };
        let e = by.entry(folder.to_string()).or_default();
        // git makes no such path, but a tree written by hand can have one: it would be unpacked
        // outside the copy.
        let inside = std::path::Path::new(&path).components().all(|c| matches!(c, std::path::Component::Normal(_)));
        let file = if !inside || path.contains('\\') {
            Err("isn't a path inside its folder")
        } else if path.contains(crate::text::unseen) {
            Err("has a character in its name that can't be seen")
        } else {
            file
        };
        match file {
            Ok(f) => drop(e.0.insert(rest.to_string(), f)),
            Err(why) => e.1.push(problem("", format!("`{path}` {why}"))),
        }
    }
    by.into_iter()
        .map(|(id, (files, mut problems))| {
            let bytes: usize = files.values().map(|f| f.bytes.len()).sum();
            if files.len() > MAX_FILES || bytes > MAX_BYTES {
                problems.push(problem(
                    "",
                    format!(
                        "{} files and {} MB: at most {MAX_FILES} files and 20 MB (is a build output committed?)",
                        files.len(),
                        bytes >> 20
                    ),
                ));
            }
            let v = Version::new(&id, files, problems);
            (id, v)
        })
        .collect()
}

const LINK: &str = "is a symbolic link: an extension's files have to be in its folder";

fn read_file(path: &Path) -> Option<Result<File, &'static str>> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.is_symlink() {
        return Some(Err(LINK));
    }
    #[cfg(unix)]
    let executable = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 != 0;
    #[cfg(not(unix))]
    let executable = false;
    // An untracked nested repository is listed as a folder.
    if meta.is_dir() {
        return Some(Err("is a git repository of its own"));
    }
    if meta.len() as usize > MAX_BYTES {
        return Some(Err("is larger than 20 MB"));
    }
    Some(Ok(File { bytes: std::fs::read(path).ok()?, executable }))
}

/// The extensions of a checkout, as its files are now. Files git ignores (dependencies, build
/// outputs) aren't part of a version.
pub fn working(checkout: &Path) -> Result<BTreeMap<String, Version>> {
    if !checkout.join(FOLDER).is_dir() {
        return Ok(BTreeMap::new());
    }
    let list = crate::git::try_read(
        checkout,
        &["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", FOLDER],
    )?;
    let mut paths: Vec<&str> = list.split('\0').filter(|p| !p.is_empty()).collect();
    paths.sort_unstable();
    paths.dedup();
    Ok(group(paths.into_iter().filter_map(|p| {
        let inside = p.trim_end_matches('/').strip_prefix(FOLDER)?.strip_prefix('/')?;
        Some((inside.to_string(), read_file(&checkout.join(p))?))
    })))
}

/// The extensions as merged: on the default branch of `origin`, which an agent can't commit to
/// by itself. Empty when there is no remote.
pub fn merged(main: &Path) -> Result<Arc<BTreeMap<String, Version>>> {
    /// Per repository, the tree read last.
    type Last = HashMap<PathBuf, (String, Arc<BTreeMap<String, Version>>)>;
    static LAST: LazyLock<Mutex<Last>> = LazyLock::new(Default::default);
    let Some((branch, _)) = crate::branches::reviewed_ref(main) else { return Ok(Default::default()) };
    let spec = format!("{branch}:{FOLDER}");
    let Some(tree) = crate::hub::worktrees::rev(main, &spec) else { return Ok(Default::default()) };
    if let Some((t, v)) = LAST.lock().unwrap().get(main)
        && *t == tree
    {
        return Ok(v.clone());
    }
    let list = crate::git::try_read(main, &["ls-tree", "-r", "-z", &tree])?;
    // `<mode> <type> <id>\t<path>`
    let entries: Vec<(&str, &str, &str)> = list
        .split('\0')
        .filter_map(|l| {
            let (head, path) = l.split_once('\t')?;
            let mut h = head.split(' ');
            Some((h.next()?, h.nth(1)?, path))
        })
        .collect();
    let blobs = blobs(main, entries.iter().filter(|e| e.0.starts_with("100")).map(|e| e.1).collect())?;
    let v = Arc::new(group(entries.iter().map(|(mode, id, path)| {
        let file = match *mode {
            "120000" => Err(LINK),
            "160000" => Err("is a git repository of its own"),
            _ => Ok(File { bytes: blobs.get(*id).cloned().unwrap_or_default(), executable: *mode == "100755" }),
        };
        (path.to_string(), file)
    })));
    LAST.lock().unwrap().insert(main.to_path_buf(), (tree, v.clone()));
    Ok(v)
}

/// The content of each blob, by id.
fn blobs(repo: &Path, ids: Vec<&str>) -> Result<HashMap<String, Vec<u8>>> {
    let mut child = crate::git::read_command(repo)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().context("git cat-file")?;
    let asked: String = ids.iter().map(|i| format!("{i}\n")).collect();
    let writer = std::thread::spawn(move || stdin.write_all(asked.as_bytes()));
    let mut out = BufReader::new(child.stdout.take().context("git cat-file")?);
    let mut all = HashMap::new();
    for id in ids {
        // `<id> blob <size>`, the content, and a newline.
        let mut head = String::new();
        out.read_line(&mut head)?;
        let size: usize = head
            .trim()
            .rsplit(' ')
            .next()
            .and_then(|s| s.parse().ok())
            .with_context(|| format!("git cat-file: {head}"))?;
        let mut bytes = vec![0; size + 1];
        out.read_exact(&mut bytes)?;
        bytes.pop();
        all.insert(id.to_string(), bytes);
    }
    drop(out);
    let _ = writer.join();
    child.wait()?;
    Ok(all)
}

/// The one extension in `folder`, wherever it is (`gm ext validate <folder>`).
pub fn in_folder(folder: &Path) -> Result<Version> {
    let folder = folder.canonicalize().with_context(|| folder.display().to_string())?;
    let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut files = Vec::new();
    // Outside a git repository there is no list of what's ignored, but its .gitignore still counts.
    for e in ignore::WalkBuilder::new(&folder).hidden(false).require_git(false).build() {
        let e = e?;
        let rel = crate::paths::rel(&folder, e.path());
        if e.file_type().is_some_and(|t| t.is_dir()) || rel.starts_with(".git/") {
            continue;
        }
        if let Some(f) = read_file(e.path()) {
            files.push((format!("{name}/{rel}"), f));
        }
    }
    match group(files.into_iter()).remove(&name) {
        Some(v) => Ok(v),
        None => bail!("no files in {}", folder.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_hides_something_is_refused() {
        let file = |p: &str| (p.to_string(), Ok(File { bytes: b"x".to_vec(), executable: false }));
        for bad in ["a.b/main\u{202e}yp.txt", "a.b/ok\r  files added: none", "a.b/\x1b[2Kx"] {
            let v = group([file(bad)].into_iter()).remove("a.b").unwrap();
            let problems = v.manifest.unwrap_err();
            let said = problems.iter().map(|p| p.to_string()).find(|p| p.contains("can't be seen")).unwrap();
            assert!(!said.contains(crate::text::unseen), "{said:?}");
        }
    }

    #[test]
    fn a_path_that_leaves_the_folder_is_refused() {
        let file = |p: &str| (p.to_string(), Ok(File { bytes: b"x".to_vec(), executable: false }));
        for bad in ["a.b/../../evil", "a.b/x/../y", "a.b//etc/hosts/..", "a.b/..\\evil"] {
            let v = group([file("a.b/main.py"), file(bad)].into_iter()).remove("a.b").unwrap();
            assert!(!v.files.contains_key(bad.split_once('/').unwrap().1), "{bad}");
            let problems = v.manifest.unwrap_err();
            assert!(problems.iter().any(|p| p.to_string().contains("isn't a path inside")), "{bad}: {problems:?}");
        }
    }
}
