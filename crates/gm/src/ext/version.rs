//! One version of an extension: the files of its folder, read once, and the hash that names them.
//! What a person trusts and what gm runs are both made from these bytes, so a file changed in
//! between can't slip in.

use std::collections::BTreeMap;
use std::path::Path;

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
