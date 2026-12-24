//! gittem's settings files. A repository has one, `gittem.toml` at its root or in `.gittem/`, and a
//! person has one per machine, `~/.config/gittem/gittem.toml`.
//!
//! The files these replaced (`.gittem/project.yaml`, `.gittem/checks.yaml` and the rest) are still
//! read for a section that `gittem.toml` doesn't have; `gm config migrate` moves them over. The
//! modules that own a section parse it as YAML in the shape its old file had, so both forms go
//! through the same code: `gittem.toml` is turned into that shape here.

pub mod cli;
mod convert;
mod known;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_yaml_ng::{Mapping, Value};

/// A repository's settings, where they are by default.
pub const FILE: &str = "gittem.toml";
/// The other place they can be.
pub const NESTED: &str = ".gittem/gittem.toml";
/// The old file of the sections without one of their own.
const PROJECT: &str = ".gittem/project.yaml";
/// First line of a section's text that came from `gittem.toml`: a position in it means nothing to
/// the person who wrote the file.
const MADE: &str = "# from gittem.toml\n";

/// A section that had a file of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Checks,
    Worktrees,
    Generate,
    Services,
    Secrets,
    Quarantine,
    /// `verified_skips` and `full_suite` of `[ci]`.
    Ci,
    /// `trusted_keys` of `[ci]`, one per line.
    Keys,
    Licenses,
    Docs,
    Changelog,
    /// A person's `[hub]` and `[resources]`.
    Resources,
    /// A person's `[build_cache]`.
    BuildCache,
}

impl Section {
    const REPO: [Section; 11] = [
        Section::Checks,
        Section::Worktrees,
        Section::Generate,
        Section::Services,
        Section::Secrets,
        Section::Quarantine,
        Section::Ci,
        Section::Keys,
        Section::Licenses,
        Section::Docs,
        Section::Changelog,
    ];
    const USER: [Section; 2] = [Section::Resources, Section::BuildCache];

    /// Its name in `gittem.toml`; None for what has a reader that names its own mistakes.
    fn key(self) -> Option<&'static str> {
        Some(match self {
            Section::Checks | Section::Keys | Section::Resources | Section::BuildCache => return None,
            Section::Worktrees => "worktrees",
            Section::Generate => "generate",
            Section::Services => "services",
            Section::Secrets => "secrets",
            Section::Quarantine => "quarantine",
            Section::Ci => "ci",
            Section::Licenses => "licenses",
            Section::Docs => "docs",
            Section::Changelog => "changelog",
        })
    }

    /// The file it had.
    pub fn old(self) -> &'static str {
        match self {
            Section::Checks => ".gittem/checks.yaml",
            Section::Worktrees => ".gittem/worktrees.yaml",
            Section::Generate => ".gittem/generate.yaml",
            Section::Services => ".gittem/services.yaml",
            Section::Secrets => ".gittem/secrets.yaml",
            Section::Quarantine => ".gittem/quarantine.yaml",
            Section::Ci => ".gittem/ci.yaml",
            Section::Keys => ".gittem/verified-keys",
            Section::Licenses => ".gittem/licenses.yaml",
            Section::Docs => ".gittem/docs.yaml",
            Section::Changelog => ".gittem/changelog.yaml",
            Section::Resources => "resources.yaml",
            Section::BuildCache => "build-cache.yaml",
        }
    }
}

const USER_KEYS: &[&str] = &["hub", "resources", "build_cache"];

/// Whether `path` (repository-relative) is a settings file, of either kind.
pub fn is_file(path: &str) -> bool {
    path == FILE || path == NESTED || path == PROJECT || Section::REPO.iter().any(|s| s.old() == path)
}

type Parsed = Result<Arc<toml::Table>, String>;

/// Parses a file; the last few stay parsed, since most questions read several sections of one.
fn parsed(name: &str, text: &str) -> Parsed {
    static LAST: Mutex<Vec<(String, Parsed)>> = Mutex::new(Vec::new());
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, p)) = last.iter().find(|(t, _)| t == text) {
        return p.clone();
    }
    let p = text.parse::<toml::Table>().map(Arc::new).map_err(|e| format!("{name}: {}", said(&e, text)));
    if last.len() == 8 {
        drop(last.remove(0));
    }
    last.push((text.to_string(), p.clone()));
    p
}

/// A TOML error in one line, with the line it is on.
fn said(e: &toml::de::Error, text: &str) -> String {
    let line = e.span().map(|s| text[..s.start.min(text.len())].matches('\n').count() + 1);
    let what = e.message().lines().collect::<Vec<_>>().join(", ");
    line.map_or(what.clone(), |l| format!("line {l}: {what}"))
}

/// Which files of `paths` there are, and what they say: in the checkout, or as of a commit.
fn read(root: &Path, rev: Option<&str>, paths: &[&'static str]) -> Vec<(&'static str, String)> {
    let Some(rev) = rev else {
        return paths.iter().filter_map(|p| Some((*p, std::fs::read_to_string(root.join(p)).ok()?))).collect();
    };
    let mut args = vec!["ls-tree", "-z", "--name-only", "--full-tree", rev, "--"];
    args.extend(paths);
    let there = crate::git::read(root, &args).unwrap_or_default();
    let there: Vec<&str> = there.split('\0').collect();
    let show = |p: &str| crate::git::read(root, &["show", &format!("{rev}:{p}")]);
    paths.iter().filter(|p| there.contains(p)).filter_map(|p| Some((*p, show(p)?))).collect()
}

/// The repository's `gittem.toml` among what was read: its name and its text.
fn the_file(files: &[(&'static str, String)]) -> Result<Option<(&'static str, String)>, String> {
    let mut own = files.iter().filter(|(p, _)| *p == FILE || *p == NESTED);
    match (own.next(), own.next()) {
        // Two of them can disagree about what agents may do.
        (Some(_), Some(_)) => Err(format!("{FILE} and {NESTED} are both there: keep one")),
        (one, _) => Ok(one.cloned()),
    }
}

/// The repository's `gittem.toml` with its name and text, or why it can't be used.
pub fn file(root: &Path, rev: Option<&str>) -> Result<Option<(&'static str, String)>, String> {
    the_file(&read(root, rev, &[FILE, NESTED]))
}

/// What a section says, as YAML in the shape of its old file; `rev`: as of a commit. None: it isn't
/// set. An error: `gittem.toml` can't be read, so nobody knows what it says.
pub fn section(root: &Path, rev: Option<&str>, s: Section) -> Result<Option<String>, String> {
    let files = read(root, rev, &[FILE, NESTED, s.old()]);
    if let Some((name, text)) = the_file(&files)?
        && let Some(v) = shaped(&*parsed(name, &text)?, s)
    {
        return Ok(Some(v));
    }
    Ok(files.into_iter().find(|(p, _)| *p == s.old()).map(|(_, t)| t))
}

/// Whether the checkout sets a section, right or wrong.
pub fn has(root: &Path, s: Section) -> bool {
    !matches!(section(root, None, s), Ok(None))
}

/// A setting that was in `project.yaml`, as YAML with that key at the top.
pub fn try_project(root: &Path, rev: Option<&str>, key: &str) -> Result<Option<String>, String> {
    let files = read(root, rev, &[FILE, NESTED, PROJECT]);
    if let Some((name, text)) = the_file(&files)?
        && let Some(v) = parsed(name, &text)?.get(key)
    {
        let mut m = Mapping::new();
        m.insert(key.into(), value(v));
        return Ok(Some(made(&m)));
    }
    Ok(files.into_iter().find(|(p, _)| *p == PROJECT).map(|(_, t)| t))
}

/// The same for settings that fall back to their defaults when the file can't be read. A command
/// says on stderr what of them it didn't use.
pub fn project(root: &Path, key: &str) -> String {
    if TELL.load(Ordering::Relaxed) {
        tell(problems_of(root, key), key);
    }
    try_project(root, None, key).ok().flatten().unwrap_or_default()
}

/// Whether this process answers one command, whose stderr somebody reads.
static TELL: AtomicBool = AtomicBool::new(false);

/// From now on, settings that aren't used are named on stderr, each once.
pub fn say_problems() {
    TELL.store(true, Ordering::Relaxed);
}

fn tell(problems: Vec<String>, key: &str) {
    static TOLD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
    for p in problems {
        if !told.contains(&p) {
            eprintln!("gm: part of `{key}` isn't used: {p}");
            told.push(p);
        }
    }
}

/// Whether `key` is set to `value` at the top of the file. Read without parsing it, so a mistake
/// elsewhere doesn't turn the switch.
pub fn switch(root: &Path, key: &str, value: &str) -> bool {
    let files = read(root, None, &[FILE, NESTED, PROJECT]);
    files.iter().any(|(p, text)| match *p {
        PROJECT => crate::text::yaml_switch(text, key, value),
        _ => {
            let top = text.lines().take_while(|l| !l.trim_start().starts_with('['));
            let set = |l: &str| l.split('#').next().unwrap_or(l).split_whitespace().collect::<String>();
            let want = [format!("{key}=\"{value}\""), format!("{key}='{value}'")];
            top.map(set).any(|l| want.contains(&l))
        }
    })
}

/// Reads a section's text. An error names the place only when that is in a file somebody wrote.
pub fn yaml<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, String> {
    serde_yaml_ng::from_str(text).map_err(|e| {
        let e = e.to_string();
        let end = e.rfind(" at line ").filter(|_| text.starts_with(MADE)).unwrap_or(e.len());
        e[..end].to_string()
    })
}

fn made(m: &Mapping) -> String {
    format!("{MADE}{}", serde_yaml_ng::to_string(m).unwrap_or_default())
}

/// A TOML value as YAML. A date is the text it was written as.
pub fn value(v: &toml::Value) -> Value {
    match v {
        toml::Value::String(s) => s.as_str().into(),
        toml::Value::Integer(i) => (*i).into(),
        toml::Value::Float(f) => (*f).into(),
        toml::Value::Boolean(b) => (*b).into(),
        toml::Value::Datetime(d) => d.to_string().into(),
        toml::Value::Array(a) => Value::Sequence(a.iter().map(value).collect()),
        toml::Value::Table(t) => Value::Mapping(mapping(t)),
    }
}

fn mapping(t: &toml::Table) -> Mapping {
    t.iter().map(|(k, v)| (k.as_str().into(), value(v))).collect()
}

/// A section of a parsed `gittem.toml` in the shape of its old file.
fn shaped(t: &toml::Table, s: Section) -> Option<String> {
    let one = |key: &str, v: Value| Mapping::from_iter([(Value::from(key), v)]);
    let table = |key: &str| t.get(key).map(value);
    // Something else than a table is left as it is, for its owner to say what's wrong.
    let own = |key: &str| Some(table(key)?).map(|v| if let Value::Mapping(m) = v { m } else { one(key, v) });
    let ci = |ours: fn(&str) -> bool| {
        let m: Mapping = own("ci")?.into_iter().filter(|(k, _)| k.as_str().is_some_and(ours)).collect();
        (!m.is_empty()).then_some(m)
    };
    let m = match s {
        // Read as TOML, for the lines its errors name (`checks::load`).
        Section::Checks => return None,
        Section::Worktrees => own("worktrees")?,
        Section::Generate => own("generate")?,
        Section::Services => one("services", table("services")?),
        Section::Secrets => own("secrets")?,
        Section::Quarantine => one("tests", table("quarantine")?),
        Section::Ci => ci(|k| !matches!(k, "allow" | "trusted_keys"))?,
        Section::Keys => {
            let keys = t.get("ci")?.get("trusted_keys")?.as_array()?;
            return Some(keys.iter().filter_map(|k| k.as_str()).collect::<Vec<_>>().join("\n"));
        }
        Section::Licenses => own("licenses")?,
        Section::Docs => {
            let files = |k: Value| if k.as_str() == Some("files") { "docs".into() } else { k };
            own("docs")?.into_iter().map(|(k, v)| (files(k), v)).collect()
        }
        Section::Changelog => own("changelog")?,
        Section::Resources => {
            let mut m = Mapping::new();
            let mut each = Mapping::new();
            for (k, v) in own("resources").unwrap_or_default() {
                if k.as_str() == Some("idle_minutes") {
                    m.insert(k, v)
                } else {
                    each.insert(k, v)
                };
            }
            m.extend(own("hub").unwrap_or_default());
            if !each.is_empty() {
                m.insert("resources".into(), Value::Mapping(each));
            }
            return (!m.is_empty()).then(|| made(&m));
        }
        Section::BuildCache => own("build_cache")?,
    };
    Some(made(&m))
}

/// Top-level keys nothing reads, each with the nearest one something does.
fn unknown(t: &toml::Table, known: &[&str]) -> Vec<String> {
    t.keys()
        .filter(|k| !known.contains(&k.as_str()))
        .map(|k| {
            let near = crate::text::nearest(k, known).map(|n| format!(", did you mean `{n}`?"));
            format!("`{}` isn't a section gm knows{}", crate::text::visible(k), near.unwrap_or_default())
        })
        .collect()
}

/// Stands for every section of a file.
const ALL: &str = "*";

/// What of the repository's settings nothing reads, or not as it's written: a section or key with
/// a typo, a value that isn't allowed. Each with its file and line, and the section it's about
/// (`ALL`: about every one in the file).
fn found(root: &Path) -> Vec<(Option<String>, String)> {
    let mut out = Vec::new();
    let at = |file: &str, line: Option<usize>, p: known::Problem| {
        let line = line.map(|l| format!(" line {l}")).unwrap_or_default();
        (p.section, format!("{file}{line}: {}", p.what))
    };
    let mut new = None;
    if let Ok(Some((name, text))) = file(root, None)
        && let Ok(t) = parsed(name, &text)
    {
        let ps = known::of_file(&mapping(&t)).into_iter();
        let mut ps: Vec<_> = ps.map(|p| (known::toml_line(&text, &p.at), p)).collect();
        ps.sort_by_key(|(line, _)| *line);
        out.extend(ps.into_iter().map(|(line, p)| at(name, line, p)));
        new = Some(t);
    }
    // An old file counts for what the new one doesn't have.
    let there = |k: &str| new.as_ref().is_some_and(|t| t.contains_key(k));
    let old = Section::REPO.iter().filter_map(|s| Some((Some(s.key()?), s.old()))).chain([(None, PROJECT)]);
    for (section, path) in old {
        let Ok(text) = std::fs::read_to_string(root.join(path)) else { continue };
        if section.is_some_and(there) {
            continue;
        }
        match serde_yaml_ng::from_str::<Value>(&text) {
            Ok(Value::Null) => {}
            Ok(Value::Mapping(mut m)) => {
                let ps = match section {
                    Some(k) => known::of_old(k, &m),
                    None => {
                        m.remove("version");
                        known::of_file(&m)
                    }
                };
                for p in ps {
                    if section.is_none() && p.section.as_deref().is_some_and(there) {
                        continue;
                    }
                    out.push(at(path, known::yaml_line(&text, &p.at), p));
                }
            }
            Ok(_) => out.push((Some(section.unwrap_or(ALL).into()), format!("{path}: it isn't a set of keys"))),
            Err(e) => out.push((Some(section.unwrap_or(ALL).into()), format!("{path}: {e}"))),
        }
    }
    out
}

/// What's wrong in the settings files that can be read, for `gm config` and `gm check`.
pub fn unread(root: &Path) -> Vec<String> {
    found(root).into_iter().map(|(_, p)| p).collect()
}

/// What of the section `key` isn't used, with the reason when the whole file can't be read.
pub fn problems_of(root: &Path, key: &str) -> Vec<String> {
    if let Err(e) = try_project(root, None, key) {
        return vec![e];
    }
    let about = |s: &Option<String>| s.as_deref().is_some_and(|s| s == key || s == ALL);
    found(root).into_iter().filter(|(s, _)| about(s)).map(|(_, p)| p).collect()
}

/// Which file of the repository a new setting goes to, and what's in it now. An error when the old
/// file still has the section: writing the new one would turn all of the old one off.
pub fn to_write(root: &Path, old: &str) -> Result<(&'static str, String), String> {
    if root.join(old).exists() {
        return Err(format!("{old} is from an older gittem: run `gm config migrate` first, which moves it to {FILE}"));
    }
    let (name, text) = file(root, None)?.unwrap_or((FILE, String::new()));
    parsed(name, &text)?;
    Ok((name, text))
}

/// The old file of the settings that had none of their own.
pub fn project_file() -> &'static str {
    PROJECT
}

/// Whether the repository has settings, old or new.
pub fn any(root: &Path) -> bool {
    [FILE, NESTED, PROJECT].iter().any(|p| root.join(p).exists())
}

/// Writes the repository's file, if it still reads.
pub fn write(root: &Path, name: &str, text: &str) -> Result<(), String> {
    text.parse::<toml::Table>().map_err(|e| format!("{name} is unchanged: {}", said(&e, text)))?;
    let path = root.join(name);
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, text).map_err(|e| format!("{name}: {e}"))
}

/// `text` with `block` after a blank line at its end.
pub fn with(text: &str, block: &str) -> String {
    if text.trim().is_empty() { block.to_string() } else { format!("{}\n\n{block}", text.trim_end()) }
}

/// `text` with `block`, an entry of the list `key`, after the entries there are.
pub fn with_entry(text: &str, key: &str, block: &str) -> String {
    let (entry, below) = (format!("[[{key}]]"), [format!("[{key}."), format!("[[{key}.")]);
    let lines: Vec<&str> = text.lines().collect();
    let ours = |l: &str| l.starts_with(&entry) || below.iter().any(|b| l.starts_with(b));
    let Some(last) = lines.iter().rposition(|l| ours(l)) else { return with(text, block) };
    let mut end = (last + 1..lines.len()).find(|&i| lines[i].starts_with('[')).unwrap_or(lines.len());
    // Blank lines and comments before the next section are that one's.
    while end < lines.len() && end > last + 1 && (lines[end - 1].is_empty() || lines[end - 1].starts_with('#')) {
        end -= 1;
    }
    let after = lines[end..].join("\n");
    let head = with(&lines[..end].join("\n"), block);
    if after.trim().is_empty() { head } else { format!("{}\n\n{}\n", head.trim_end(), after.trim_matches('\n')) }
}

// ---- a person's file ----

/// The person's file on this machine. `home` is gittem's data folder: another one than `~/.gittem`
/// (`GITTEM_HOME`) has the file in it, so that two setups on a machine stay apart.
pub fn user_file(home: &Path) -> PathBuf {
    let dir = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|d| d.is_absolute());
    match dir("HOME").filter(|h| h.join(".gittem") == home) {
        Some(h) => dir("XDG_CONFIG_HOME").unwrap_or_else(|| h.join(".config")).join("gittem").join(FILE),
        None => home.join(FILE),
    }
}

/// How messages name it.
pub const USER: &str = "your gittem.toml";

/// A section of the person's file, in the shape of its old one in `home`.
pub fn user(home: &Path, s: Section) -> Result<Option<String>, String> {
    if let Ok(text) = std::fs::read_to_string(user_file(home))
        && let Some(v) = shaped(&*parsed(USER, &text)?, s)
    {
        return Ok(Some(v));
    }
    Ok(std::fs::read_to_string(home.join(s.old())).ok())
}

/// Changes the person's file and leaves the rest of it as it is. Old files move over first.
pub fn edit_user(home: &Path, change: impl FnOnce(&mut toml_edit::DocumentMut)) -> Result<(), String> {
    cli::migrate_user(home, false)?;
    let path = user_file(home);
    let old = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mut doc: toml_edit::DocumentMut =
        old.parse().map_err(|e: toml_edit::TomlError| format!("{}: {}", path.display(), e.message()))?;
    change(&mut doc);
    write_user(&path, &doc.to_string())
}

fn write_user(path: &Path, text: &str) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    crate::files::write_keeping_mode(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

pub use convert::quoted;
