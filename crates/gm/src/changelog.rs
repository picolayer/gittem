//! A semantic changelog.
//!
//! - **What a change does**, worked out from the code rather than from commit messages. The
//!   declarations of each changed file are parsed at the base and at the head and compared, which
//!   gives public API added, removed or changed, HTTP routes and GraphQL fields added or removed,
//!   database migrations added, and dependency manifests changed. Each item says what it means for
//!   the version: a removed or changed public declaration breaks callers (major), an addition is
//!   a minor bump, anything else a patch.
//! - **Entries**, one file per change under `.gittem/changes/`, written by a person or an agent:
//!   one file per change means two branches never conflict over `CHANGELOG.md`.
//! - **A check**: a change whose public surface moved needs an entry, and a breaking one needs an
//!   entry that says so.
//! - **A release** folds the entries into `CHANGELOG.md` (Keep a Changelog) under the next
//!   version, worked out from the entries (semantic versioning).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::index::{Lang, Symbol};

/// Where entries live, relative to the repository root.
pub const DIR: &str = ".gittem/changes";
pub const FILE: &str = "CHANGELOG.md";
/// Entry types, in the order a release lists them (Keep a Changelog).
pub const TYPES: &[&str] = &["added", "changed", "deprecated", "removed", "fixed", "security"];
/// Items past this many are counted, not listed.
const MAX_ITEMS: usize = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Bump {
    #[default]
    None,
    Patch,
    Minor,
    Major,
}

impl Bump {
    pub fn name(self) -> &'static str {
        match self {
            Bump::None => "none",
            Bump::Patch => "patch",
            Bump::Minor => "minor",
            Bump::Major => "major",
        }
    }
}

/// One thing the change does to the code's surface.
#[derive(Debug, Clone, Serialize)]
pub struct Item {
    /// `api`, `route`, `migration` or `dependency`.
    pub kind: &'static str,
    /// `added`, `removed`, `changed` or `moved`.
    pub change: &'static str,
    pub path: String,
    /// The declaration's qualified name, the route (`http:GET /api/x`), or the file.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    pub bump: Bump,
}

#[derive(Debug, Default, Serialize)]
pub struct SemanticDiff {
    /// What the change is compared to (a ref), and the commit.
    pub base: Option<String>,
    pub base_sha: Option<String>,
    /// The commit compared, or `working tree`.
    pub head: String,
    pub files_changed: usize,
    pub items: Vec<Item>,
    /// Items not listed (past the limit).
    pub more: usize,
    /// The largest bump any item asks for.
    pub bump: Bump,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// An entry: one line for the changelog, with its type.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    #[serde(skip_deserializing, default)]
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    /// Whether callers break. Unset means nobody said; `false` means someone looked and callers
    /// keep working (a new optional parameter changes a signature without breaking anything).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breaking: Option<bool>,
    /// The package, app or area it belongs to, in a monorepo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip)]
    pub text: String,
}

impl Entry {
    pub fn bump(&self) -> Bump {
        match self.kind.as_str() {
            _ if self.breaking == Some(true) => Bump::Major,
            "removed" => Bump::Major,
            "added" | "changed" | "deprecated" => Bump::Minor,
            _ => Bump::Patch,
        }
    }
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

fn norm(sig: &str) -> String {
    sig.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether a declaration is part of the file's public surface, by each language's rules.
pub(crate) fn is_public(s: &Symbol, all: &[Symbol]) -> bool {
    // Declared inside a function: local to it.
    if all.iter().any(|f| {
        matches!(f.kind.as_str(), "function" | "method" | "constructor") && f.line < s.line && s.end_line <= f.end_line
    }) {
        return false;
    }
    let sig = s.sig.as_deref().unwrap_or("");
    let words: Vec<&str> = sig.split(|c: char| c.is_whitespace() || c == '(' || c == '<').collect();
    let container = s
        .container
        .as_deref()
        .and_then(|c| all.iter().find(|x| x.name == c && x.line < s.line && s.end_line <= x.end_line));
    match s.lang.as_str() {
        // `pub(crate)` and the like are not public.
        "rust" => sig.split_whitespace().any(|w| w == "pub"),
        "python" => {
            let private = |n: &str| n.starts_with('_') && !(n.starts_with("__") && n.ends_with("__"));
            !private(&s.name) && !s.container.as_deref().is_some_and(private)
        }
        "typescript" | "tsx" | "javascript" => match container {
            None => sig.starts_with("export"),
            Some(c) => {
                c.sig.as_deref().is_some_and(|cs| cs.starts_with("export"))
                    && !s.name.starts_with('#')
                    && !words.iter().any(|w| *w == "private" || *w == "protected")
            }
        },
        "go" => {
            s.name.starts_with(|c: char| c.is_uppercase())
                && s.container.as_deref().is_none_or(|c| c.starts_with(|c: char| c.is_uppercase()))
        }
        "csharp" => {
            words.iter().any(|w| *w == "public" || *w == "protected")
                && container
                    .is_none_or(|c| c.sig.as_deref().is_some_and(|cs| cs.split_whitespace().any(|w| w == "public")))
        }
        _ => false,
    }
}

/// Public declarations of one file's text: (kind, qualified name) → its declarations.
fn surface(path: &str, text: &str) -> BTreeMap<(String, String), BTreeSet<String>> {
    let mut out: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    let Some(lang) = Lang::from_path(Path::new(path)) else { return out };
    let Some(p) = crate::index::parse_source(lang, path, text) else { return out };
    for s in p.syms.iter().filter(|s| is_public(s, &p.syms)) {
        out.entry((s.kind.clone(), s.qualified())).or_default().insert(norm(s.sig.as_deref().unwrap_or(&s.name)));
    }
    out
}

fn is_migration(path: &str) -> bool {
    let p = format!("/{path}");
    ["/migrations/", "/alembic/versions/", "/db/migrate/", "/migrate/"].iter().any(|m| p.contains(m))
        && !crate::impact::is_test_path(path)
}

fn is_manifest(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    matches!(
        name,
        "package.json"
            | "Cargo.toml"
            | "pyproject.toml"
            | "go.mod"
            | "Gemfile"
            | "composer.json"
            | "pom.xml"
            | "build.gradle"
            | "build.gradle.kts"
    ) || name.ends_with(".csproj")
}

fn skipped(path: &str) -> bool {
    path.split('/').any(|c| c == ".git" || crate::index::skip_dir(c)) || path.starts_with(".gittem/")
}

/// Optional settings: which paths are libraries and which are applications, where the manifests
/// don't say.
pub const CONFIG: &str = ".gittem/changelog.yaml";

fn parent(p: &str) -> String {
    p.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default()
}

/// Which files' public declarations are an API other code calls. In a library they are. In an
/// application (a binary crate, a private package, a Go `main` package, an executable or web
/// project, a Python app) `pub` and `export` only organise its own code: its surface is its routes,
/// schema and migrations.
struct Libraries {
    root: PathBuf,
    libraries: globset::GlobSet,
    applications: globset::GlobSet,
    /// (directory, ecosystem) → whether it holds that ecosystem's manifest, and if so whether the
    /// manifest describes a library.
    dirs: HashMap<(String, &'static str), Option<bool>>,
}

impl Libraries {
    fn load(root: &Path) -> Libraries {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Config {
            libraries: Vec<String>,
            applications: Vec<String>,
        }
        let cfg: Config = std::fs::read_to_string(root.join(CONFIG))
            .ok()
            .and_then(|t| serde_yaml_ng::from_str(&t).ok())
            .unwrap_or_default();
        let set = |pats: &[String]| {
            let mut b = globset::GlobSetBuilder::new();
            for p in pats {
                if let Ok(g) = globset::Glob::new(p.trim_end_matches('/')) {
                    b.add(g);
                }
                if let Ok(g) =
                    globset::Glob::new(&format!("{}/**", p.trim_end_matches(['/', '*']).trim_end_matches('/')))
                {
                    b.add(g);
                }
            }
            b.build().unwrap_or_else(|_| globset::GlobSet::empty())
        };
        Libraries {
            root: root.into(),
            libraries: set(&cfg.libraries),
            applications: set(&cfg.applications),
            dirs: HashMap::new(),
        }
    }

    /// Whether `path`'s public declarations are API; `text` is its source.
    fn api(&mut self, path: &str, text: &str) -> bool {
        if self.libraries.is_match(path) {
            return true;
        }
        if self.applications.is_match(path) {
            return false;
        }
        let eco = match path.rsplit('.').next().unwrap_or("") {
            "rs" => "rust",
            "py" | "pyi" => "python",
            "go" => "go",
            "cs" => "csharp",
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => "js",
            _ => return false,
        };
        if eco == "go" && (path.split('/').any(|c| c == "internal") || text.lines().any(|l| l.trim() == "package main"))
        {
            return false;
        }
        let mut dir = parent(path);
        loop {
            let key = (dir.clone(), eco);
            let found = match self.dirs.get(&key) {
                Some(f) => *f,
                None => {
                    let f = self.manifest(&dir, eco);
                    self.dirs.insert(key, f);
                    f
                }
            };
            if let Some(lib) = found {
                if eco == "rust" {
                    // A binary target in a crate that is also a library.
                    let rel = if dir.is_empty() { path } else { &path[dir.len() + 1..] };
                    return lib && rel != "src/main.rs" && rel != "build.rs" && !rel.starts_with("src/bin/");
                }
                return lib;
            }
            if dir.is_empty() {
                return false;
            }
            dir = parent(&dir);
        }
    }

    /// Whether `dir` holds a manifest of `eco` and, if it does, whether that describes a library.
    fn manifest(&self, dir: &str, eco: &str) -> Option<bool> {
        let d = self.root.join(dir);
        let read = |name: &str| std::fs::read_to_string(d.join(name)).ok();
        match eco {
            // A workspace's own Cargo.toml, with no [package], describes no crate.
            "rust" => read("Cargo.toml")
                .filter(|t| t.contains("[package]"))
                .map(|t| d.join("src/lib.rs").exists() || t.contains("[lib]")),
            "js" => read("package.json").map(|t| {
                serde_json::from_str::<serde_json::Value>(&t)
                    .map(|v| v["private"] != serde_json::Value::Bool(true))
                    .unwrap_or(true)
            }),
            "go" => read("go.mod").map(|_| true),
            "python" => match read("pyproject.toml").filter(|t| t.contains("[project]") || t.contains("[tool.poetry]"))
            {
                // Not built as a package, marked private, or installed as a command.
                Some(t) => Some(
                    ![
                        "package = false",
                        "package-mode = false",
                        "Private :: Do Not Upload",
                        "[project.scripts]",
                        "[tool.poetry.scripts]",
                    ]
                    .iter()
                    .any(|m| t.contains(m)),
                ),
                None => (d.join("setup.py").exists() || d.join("setup.cfg").exists()).then_some(true),
            },
            "csharp" => std::fs::read_dir(&d)
                .ok()?
                .flatten()
                .find(|e| e.file_name().to_string_lossy().ends_with(".csproj"))
                .map(|e| {
                    let t = std::fs::read_to_string(e.path()).unwrap_or_default();
                    !["<OutputType>Exe", "<OutputType>WinExe", "Microsoft.NET.Sdk.Web", "<IsTestProject>true"]
                        .iter()
                        .any(|m| t.contains(m))
                }),
            _ => None,
        }
    }
}

/// Compare the change with its base: the working tree against the merge-base with `base` (default:
/// the default branch), or one commit `rev` against its parent.
pub fn diff(root: &Path, base: Option<&str>, rev: Option<&str>) -> Result<SemanticDiff> {
    let mut d = SemanticDiff::default();
    let (from, to): (String, Option<String>) = match rev {
        Some(r) => {
            if r.starts_with('-') {
                bail!("bad rev `{r}`");
            }
            let sha = git(root, &["rev-parse", "--verify", &format!("{r}^{{commit}}")])
                .map(|s| s.trim().to_string())
                .with_context(|| format!("no commit `{r}`"))?;
            d.head = sha[..sha.len().min(12)].to_string();
            let parent = git(root, &["rev-parse", "--verify", &format!("{sha}^")])
                .map(|s| s.trim().to_string())
                .with_context(|| format!("`{r}` has no parent"))?;
            d.base = Some(format!("{r}^"));
            d.base_sha = Some(parent.clone());
            (parent, Some(sha))
        }
        None => {
            let b = crate::checks::resolve_base(root, base, None);
            d.base = b.base.clone();
            d.base_sha = b.base_sha.clone();
            d.head = "working tree".into();
            let Some(sha) = b.base_sha else {
                bail!(b.note.unwrap_or_else(|| "no base revision".into()));
            };
            (sha, None)
        }
    };
    // Status and path of each changed file.
    let mut args = vec!["diff", "--name-status", "--no-renames", "-z", from.as_str()];
    if let Some(t) = &to {
        args.push(t.as_str());
    }
    let out = git(root, &args).context("git diff failed")?;
    let mut changed: Vec<(char, String)> = Vec::new();
    let mut it = out.split('\0').filter(|x| !x.is_empty());
    while let (Some(st), Some(p)) = (it.next(), it.next()) {
        changed.push((st.chars().next().unwrap_or('M'), p.to_string()));
    }
    if to.is_none()
        && let Some(o) = git(root, &["ls-files", "-z", "--others", "--exclude-standard"])
    {
        changed.extend(o.split('\0').filter(|x| !x.is_empty()).map(|p| ('A', p.to_string())));
    }
    changed.retain(|(_, p)| !skipped(p));
    d.files_changed = changed.len();

    let old_text = |p: &str| git(root, &["show", &format!("{from}:{p}")]);
    let new_text = |p: &str| match &to {
        Some(t) => git(root, &["show", &format!("{t}:{p}")]),
        None => std::fs::read_to_string(root.join(p)).ok(),
    };

    let mut items: Vec<Item> = Vec::new();
    let mut libs = Libraries::load(root);
    let mut removed_api: BTreeMap<(String, String), (String, String)> = BTreeMap::new();
    let mut added_api: BTreeMap<(String, String), (String, String)> = BTreeMap::new();
    let mut routes_before: BTreeMap<String, String> = BTreeMap::new();
    let mut routes_after: BTreeMap<String, String> = BTreeMap::new();
    for (st, path) in &changed {
        if is_migration(path) {
            if *st == 'A' {
                items.push(Item {
                    kind: "migration",
                    change: "added",
                    path: path.clone(),
                    name: path.clone(),
                    before: None,
                    after: None,
                    bump: Bump::Minor,
                });
            }
            continue;
        }
        if is_manifest(path) {
            items.push(Item {
                kind: "dependency",
                change: if *st == 'A' {
                    "added"
                } else if *st == 'D' {
                    "removed"
                } else {
                    "changed"
                },
                path: path.clone(),
                name: path.clone(),
                before: None,
                after: None,
                bump: Bump::Patch,
            });
            continue;
        }
        if crate::impact::is_test_path(path) || Lang::from_path(Path::new(path)).is_none() {
            continue;
        }
        let before = if *st == 'A' { None } else { old_text(path) };
        let after = if *st == 'D' { None } else { new_text(path) };
        for (text, routes) in [(&before, &mut routes_before), (&after, &mut routes_after)] {
            if let Some(t) = text {
                for p in crate::contracts::providers_in(path, t) {
                    routes.insert(p.key, path.clone());
                }
            }
        }
        let (a, b) = if libs.api(path, after.as_deref().or(before.as_deref()).unwrap_or("")) {
            (
                before.as_deref().map(|t| surface(path, t)).unwrap_or_default(),
                after.as_deref().map(|t| surface(path, t)).unwrap_or_default(),
            )
        } else {
            Default::default()
        };
        for (k, sigs) in &a {
            match b.get(k) {
                None => {
                    removed_api.insert(k.clone(), (path.clone(), sigs.iter().next().cloned().unwrap_or_default()));
                }
                Some(nb) if nb != sigs => items.push(Item {
                    kind: "api",
                    change: "changed",
                    path: path.clone(),
                    name: k.1.clone(),
                    before: Some(sigs.iter().cloned().collect::<Vec<_>>().join("; ")),
                    after: Some(nb.iter().cloned().collect::<Vec<_>>().join("; ")),
                    bump: Bump::Major,
                }),
                Some(_) => {}
            }
        }
        for (k, sigs) in &b {
            if !a.contains_key(k) {
                added_api.insert(k.clone(), (path.clone(), sigs.iter().next().cloned().unwrap_or_default()));
            }
        }
    }
    // A declaration removed from one file and added to another moved: its import path changed.
    for (k, (from_path, sig)) in removed_api {
        match added_api.remove(&k) {
            Some((to_path, new_sig)) => items.push(Item {
                kind: "api",
                change: "moved",
                path: to_path.clone(),
                name: k.1,
                before: Some(format!("{from_path}: {sig}")),
                after: Some(format!("{to_path}: {new_sig}")),
                bump: Bump::Major,
            }),
            None => items.push(Item {
                kind: "api",
                change: "removed",
                path: from_path,
                name: k.1,
                before: Some(sig),
                after: None,
                bump: Bump::Major,
            }),
        }
    }
    for (k, (path, sig)) in added_api {
        items.push(Item {
            kind: "api",
            change: "added",
            path,
            name: k.1,
            before: None,
            after: Some(sig),
            bump: Bump::Minor,
        });
    }
    for (key, path) in &routes_before {
        if !routes_after.contains_key(key) {
            items.push(Item {
                kind: "route",
                change: "removed",
                path: path.clone(),
                name: key.clone(),
                before: None,
                after: None,
                bump: Bump::Major,
            });
        }
    }
    for (key, path) in &routes_after {
        if !routes_before.contains_key(key) {
            items.push(Item {
                kind: "route",
                change: "added",
                path: path.clone(),
                name: key.clone(),
                before: None,
                after: None,
                bump: Bump::Minor,
            });
        }
    }
    items.sort_by(|a, b| {
        b.bump.cmp(&a.bump).then(a.kind.cmp(b.kind)).then(a.path.cmp(&b.path)).then(a.name.cmp(&b.name))
    });
    d.bump = items.iter().map(|i| i.bump).max().unwrap_or(if d.files_changed > 0 { Bump::Patch } else { Bump::None });
    if items.len() > MAX_ITEMS {
        d.more = items.len() - MAX_ITEMS;
        items.truncate(MAX_ITEMS);
    }
    d.items = items;
    Ok(d)
}

/// Read one entry file: YAML front matter between `---` lines, then the text.
pub fn parse_entry(id: &str, text: &str) -> Result<Entry> {
    let body = text.trim_start();
    let rest = body.strip_prefix("---").context("an entry starts with `---` and its front matter")?;
    let (front, after) = rest.split_once("\n---").context("front matter isn't closed with `---`")?;
    let mut e: Entry = serde_yaml_ng::from_str(front).context("front matter")?;
    e.id = id.to_string();
    e.text = after.trim_start_matches(['-']).trim().to_string();
    if !TYPES.contains(&e.kind.as_str()) {
        bail!("type `{}` is not one of {}", e.kind, TYPES.join(", "));
    }
    if e.text.is_empty() {
        bail!("no text after the front matter");
    }
    Ok(e)
}

pub fn render_entry(e: &Entry) -> String {
    let mut front = format!("type: {}\n", e.kind);
    if let Some(b) = e.breaking {
        front.push_str(&format!("breaking: {b}\n"));
    }
    if let Some(s) = &e.scope {
        front.push_str(&format!("scope: {s}\n"));
    }
    format!("---\n{front}---\n{}\n", e.text.trim())
}

/// The entries waiting for a release, oldest first; unreadable ones are reported with their file,
/// not skipped. Hidden files (an editor's, or macOS's `._name.md`) aren't entries.
pub fn entries(root: &Path) -> (Vec<Entry>, Vec<String>) {
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    let Ok(rd) = std::fs::read_dir(root.join(DIR)) else { return (ok, bad) };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|x| x == "md")
                && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
        })
        .collect();
    files.sort_by_key(|p| (std::fs::metadata(p).and_then(|m| m.modified()).ok(), p.clone()));
    for p in files {
        let id = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match std::fs::read_to_string(&p).map_err(anyhow::Error::from).and_then(|t| parse_entry(&id, &t)) {
            Ok(e) => ok.push(e),
            Err(e) => bad.push(format!("{DIR}/{id}.md: {e:#}")),
        }
    }
    (ok, bad)
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let t = out.trim_matches('-');
    t[..t.len().min(60)].trim_end_matches('-').to_string()
}

/// Write an entry for the current branch; returns its path.
pub fn add(root: &Path, e: &Entry) -> Result<PathBuf> {
    if !TYPES.contains(&e.kind.as_str()) {
        bail!("type `{}` is not one of {}", e.kind, TYPES.join(", "));
    }
    if e.text.trim().is_empty() {
        bail!("an entry needs its text");
    }
    let dir = root.join(DIR);
    std::fs::create_dir_all(&dir)?;
    let branch = git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|b| b.trim().to_string())
        .filter(|b| b != "HEAD")
        .unwrap_or_else(|| "change".into());
    let stem = if e.id.is_empty() { slug(&branch) } else { slug(&e.id) };
    let stem = if stem.is_empty() { "change".to_string() } else { stem };
    let path = std::iter::once(stem.clone())
        .chain((2..).map(|n| format!("{stem}-{n}")))
        .map(|s| dir.join(format!("{s}.md")))
        .find(|p| !p.exists())
        .unwrap();
    std::fs::write(&path, render_entry(e))?;
    Ok(path)
}

/// A first draft of an entry from what the change does; a person or agent rewrites the text.
pub fn draft(d: &SemanticDiff) -> Option<Entry> {
    let api: Vec<&Item> = d.items.iter().filter(|i| i.kind == "api" || i.kind == "route").collect();
    if api.is_empty() {
        return None;
    }
    let breaking = api.iter().any(|i| i.bump == Bump::Major);
    let kind = if api.iter().all(|i| i.change == "removed") {
        "removed"
    } else if api.iter().all(|i| i.change == "added") {
        "added"
    } else {
        "changed"
    };
    let names: Vec<String> = api
        .iter()
        .take(6)
        .map(|i| format!("`{}`", i.name.trim_start_matches("http:").trim_start_matches("graphql:")))
        .collect();
    let more = if api.len() > 6 { format!(" and {} more", api.len() - 6) } else { String::new() };
    let verb = match kind {
        "added" => "Added",
        "removed" => "Removed",
        _ => "Changed",
    };
    Some(Entry {
        id: String::new(),
        kind: kind.into(),
        breaking: breaking.then_some(true),
        scope: None,
        text: format!("{verb} {}{more}.", names.join(", ")),
    })
}

#[derive(Debug, Serialize)]
pub struct Check {
    pub ok: bool,
    pub problems: Vec<String>,
    /// Entries this change adds or edits.
    pub entries: Vec<Entry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<Entry>,
}

/// Does the change have the entries its semantic diff asks for? Changes inside the code need none;
/// a new or changed public surface needs one; a breaking change needs one marked breaking (or of
/// type `removed`).
pub fn check(root: &Path, d: &SemanticDiff) -> Check {
    let (all, bad) = entries(root);
    let mut mine: BTreeSet<String> = BTreeSet::new();
    if let Some(sha) = &d.base_sha {
        if let Some(o) = git(root, &["diff", "--name-only", "-z", sha.as_str(), "--", DIR]) {
            mine.extend(o.split('\0').filter(|x| !x.is_empty()).map(str::to_string));
        }
        if let Some(o) = git(root, &["ls-files", "-z", "--others", "--exclude-standard", "--", DIR]) {
            mine.extend(o.split('\0').filter(|x| !x.is_empty()).map(str::to_string));
        }
    }
    let entries: Vec<Entry> = all.into_iter().filter(|e| mine.contains(&format!("{DIR}/{}.md", e.id))).collect();
    let mut problems: Vec<String> = bad;
    let surface = d.items.iter().any(|i| i.kind == "api" || i.kind == "route" || i.kind == "migration");
    if surface && entries.is_empty() {
        problems.push("the change adds to or changes the public surface but has no changelog entry".into());
    }
    // A change that can break callers needs someone to say whether it does.
    if d.bump == Bump::Major
        && !entries.is_empty()
        && !entries.iter().any(|e| e.breaking.is_some() || e.kind == "removed")
    {
        let first = d
            .items
            .iter()
            .find(|i| i.bump == Bump::Major)
            .map(|i| format!("{} {} `{}`", i.change, i.kind, i.name))
            .unwrap_or_default();
        problems.push(format!("the change can break callers ({first}): mark its entry `breaking: true`, or `breaking: false` if callers keep working"));
    }
    Check { ok: problems.is_empty(), problems, entries, draft: if surface { draft(d) } else { None } }
}

/// `x.y.z` from the newest `## [x.y.z]` heading.
pub fn current_version(changelog: &str) -> Option<(u64, u64, u64)> {
    changelog.lines().filter_map(|l| l.strip_prefix("## [")).filter_map(|l| l.split(']').next()).find_map(|v| {
        let mut p = v.trim_start_matches('v').split('.').map(|x| x.parse::<u64>().ok());
        Some((p.next()??, p.next()??, p.next().flatten().unwrap_or(0)))
    })
}

/// The next version for a bump. Before 1.0 a breaking change bumps the minor version.
pub fn next_version((ma, mi, pa): (u64, u64, u64), bump: Bump) -> (u64, u64, u64) {
    match bump {
        Bump::Major if ma == 0 => (0, mi + 1, 0),
        Bump::Major => (ma + 1, 0, 0),
        Bump::Minor if ma == 0 && mi == 0 => (0, 1, 0),
        Bump::Minor => (ma, mi + 1, 0),
        Bump::Patch => (ma, mi, pa + 1),
        Bump::None => (ma, mi, pa),
    }
}

pub(crate) fn today() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut tm) };
    format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}

const HEADER: &str = "# Changelog\n\nAll notable changes to this project are documented in this file.\n\nThe format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).\n\n## [Unreleased]\n";

/// The section a release adds.
pub fn render_section(version: &str, date: &str, entries: &[Entry]) -> String {
    let mut s = format!("## [{version}] - {date}\n");
    for t in TYPES {
        let of: Vec<&Entry> = entries.iter().filter(|e| e.kind == *t).collect();
        if of.is_empty() {
            continue;
        }
        let mut title = t.to_string();
        title[..1].make_ascii_uppercase();
        s.push_str(&format!("\n### {title}\n\n"));
        // Breaking first.
        let brk = |e: &&&Entry| e.breaking == Some(true);
        for e in of.iter().filter(brk).chain(of.iter().filter(|e| !brk(e))) {
            let scope = e.scope.as_deref().map(|s| format!("**{s}:** ")).unwrap_or_default();
            let brk = if e.breaking == Some(true) { "**Breaking:** " } else { "" };
            let mut lines = e.text.lines();
            s.push_str(&format!("- {brk}{scope}{}\n", lines.next().unwrap_or("")));
            for l in lines {
                s.push_str(&format!("  {l}\n"));
            }
        }
    }
    s
}

#[derive(Debug, Serialize)]
pub struct Release {
    pub version: String,
    /// The tag the release gets (`v{version}` unless `release: tag:` says otherwise).
    pub tag: String,
    pub bump: Bump,
    pub section: String,
    pub entries: usize,
    pub written: bool,
    /// Files whose version it set (or would set), from `release: files:`.
    pub files: Vec<crate::release::Set>,
    /// The commits since the last release, when there is a tag to count from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commits: Option<crate::release::Commits>,
    /// Where the commits ask for a bigger version than the entries.
    pub notes: Vec<String>,
}

/// Fold the waiting entries into `CHANGELOG.md` under the next version (or `version`), and delete
/// them. With `dry_run`, only say what it would write.
pub fn release(root: &Path, version: Option<&str>, dry_run: bool) -> Result<Release> {
    let (es, bad) = entries(root);
    if !bad.is_empty() {
        bail!("fix these entries first:\n  {}", bad.join("\n  "));
    }
    if es.is_empty() {
        bail!("no entries in {DIR}: nothing to release");
    }
    let path = root.join(FILE);
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let bump = es.iter().map(Entry::bump).max().unwrap_or(Bump::Patch);
    let version = match version {
        Some(v) => v.trim_start_matches('v').to_string(),
        None => {
            let (a, b, c) = next_version(current_version(&existing).unwrap_or((0, 0, 0)), bump);
            format!("{a}.{b}.{c}")
        }
    };
    if existing.contains(&format!("## [{version}]")) {
        bail!("{FILE} already has a section for {version}");
    }
    let settings = crate::release::settings(root)?;
    let tag = crate::release::tag(&settings, &version);
    // Every version file must take the version before anything is written.
    let files = crate::release::set_versions(root, &settings.files, &version, true)?;
    let commits = crate::release::commits(root, &settings);
    let notes = commits.as_ref().map(|c| crate::release::disagreements(c, bump)).unwrap_or_default();
    let section = render_section(&version, &today(), &es);
    if !dry_run {
        let base = if existing.trim().is_empty() { HEADER.to_string() } else { existing.clone() };
        let out = match base.find("## [Unreleased]") {
            Some(i) => {
                // After the Unreleased heading and anything written under it by hand.
                let end = base[i + 1..].find("\n## [").map(|j| i + 1 + j + 1).unwrap_or(base.len());
                format!("{}\n\n{section}\n{}", base[..end].trim_end(), &base[end..])
            }
            None => match base.find("\n## [") {
                Some(i) => format!("{}\n\n{section}\n{}", base[..i].trim_end(), &base[i + 1..]),
                None => format!("{}\n\n{section}", base.trim_end()),
            },
        };
        let out = crate::release::link_refs(&(out.trim_end().to_string() + "\n"), &version, &tag);
        std::fs::write(&path, out)?;
        crate::release::set_versions(root, &settings.files, &version, false)?;
        for e in &es {
            let _ = std::fs::remove_file(root.join(DIR).join(format!("{}.md", e.id)));
        }
    }
    Ok(Release { version, tag, bump, section, entries: es.len(), written: !dry_run, files, commits, notes })
}

pub fn render_diff(d: &SemanticDiff) -> String {
    let mut s = format!(
        "{} against {}{}: {} files changed\n",
        d.head,
        d.base.as_deref().unwrap_or("?"),
        d.base_sha.as_deref().map(|x| format!(" ({})", &x[..x.len().min(9)])).unwrap_or_default(),
        d.files_changed
    );
    if d.items.is_empty() {
        s.push_str(
            "No change to the public surface: no new, removed or changed public declarations, routes or migrations.\n",
        );
    }
    for i in &d.items {
        let what = match (&i.before, &i.after) {
            (Some(b), Some(a)) => format!("{b}  ->  {a}"),
            (None, Some(a)) => a.clone(),
            (Some(b), None) => b.clone(),
            (None, None) => i.name.clone(),
        };
        s.push_str(&format!("  {:<5} {:<7} {:<10} {}  {}\n", i.bump.name(), i.change, i.kind, i.path, what));
    }
    if d.more > 0 {
        s.push_str(&format!("  ... and {} more\n", d.more));
    }
    s.push_str(&format!("Version bump it asks for: {}\n", d.bump.name()));
    if let Some(n) = &d.note {
        s.push_str(&format!("{n}\n"));
    }
    s
}

/// `gm changelog`.
#[derive(clap::Subcommand)]
pub enum Cmd {
    /// What the change does to the public surface (the default): declarations, routes and
    /// migrations added, removed or changed, and the version bump that asks for.
    Diff {
        /// Compare with the merge-base of this ref (default: the default branch).
        #[arg(long)]
        base: Option<String>,
        /// Compare this one commit with its parent instead of the working tree with the base.
        #[arg(long)]
        rev: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Fail when the change moves the public surface without an entry, or breaks callers without
    /// an entry that says so. Prints a draft entry to start from.
    Check {
        #[arg(long)]
        base: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Write an entry for this branch in .gittem/changes/. Without TEXT, writes the draft worked
    /// out from the change, for you to edit.
    Add {
        /// added, changed, deprecated, removed, fixed or security. Default: from the change.
        #[arg(long = "type", short = 't')]
        kind: Option<String>,
        /// It breaks callers (a major bump; minor before 1.0).
        #[arg(long)]
        breaking: bool,
        /// It changes a public signature, but callers keep working.
        #[arg(long, conflicts_with = "breaking")]
        not_breaking: bool,
        /// Package, app or area, in a monorepo.
        #[arg(long)]
        scope: Option<String>,
        /// File name (default: the branch name).
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        base: Option<String>,
        text: Vec<String>,
    },
    /// The entries waiting for the next release, and the version they ask for.
    Pending {
        #[arg(long)]
        json: bool,
    },
    /// Fold the entries into CHANGELOG.md under the next version and delete them.
    Release {
        /// The version (default: worked out from the entries, semantic versioning).
        #[arg(long)]
        version: Option<String>,
        /// Print the section; change nothing.
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
}

/// Run `gm changelog`; returns the exit code.
pub fn run(repo: &Path, cmd: Option<Cmd>) -> Result<i32> {
    let root = git(repo, &["rev-parse", "--show-toplevel"])
        .map(|s| PathBuf::from(s.trim()))
        .with_context(|| format!("{} is not in a git checkout", repo.display()))?;
    match cmd.unwrap_or(Cmd::Diff { base: None, rev: None, json: false }) {
        Cmd::Diff { base, rev, json } => {
            let d = diff(&root, base.as_deref(), rev.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&d)?);
            } else {
                print!("{}", render_diff(&d));
            }
            Ok(0)
        }
        Cmd::Check { base, json } => {
            let d = diff(&root, base.as_deref(), None)?;
            let c = check(&root, &d);
            if json {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "diff": d, "check": c }))?);
            } else if c.ok {
                println!(
                    "changelog: ok ({} entr{} for a {} change)",
                    c.entries.len(),
                    if c.entries.len() == 1 { "y" } else { "ies" },
                    d.bump.name()
                );
            } else {
                print!("{}", render_diff(&d));
                for p in &c.problems {
                    println!("changelog: {p}");
                }
                if let Some(e) = &c.draft {
                    println!(
                        "\nStart from this draft (edit the text to say what it means for users):\n  gm changelog add -t {}{} \"{}\"",
                        e.kind,
                        if e.breaking == Some(true) { " --breaking" } else { "" },
                        e.text.replace('"', "\\\"")
                    );
                }
            }
            Ok(if c.ok { 0 } else { 1 })
        }
        Cmd::Add { kind, breaking, not_breaking, scope, id, base, text } => {
            let breaking = if breaking {
                Some(true)
            } else if not_breaking {
                Some(false)
            } else {
                None
            };
            let text = text.join(" ");
            let drafted = if text.trim().is_empty() || kind.is_none() {
                draft(&diff(&root, base.as_deref(), None)?)
            } else {
                None
            };
            let mut e =
                Entry { id: id.unwrap_or_default(), kind: kind.clone().unwrap_or_default(), breaking, scope, text };
            if let Some(dr) = drafted {
                if e.kind.is_empty() {
                    e.kind = dr.kind;
                }
                if e.breaking.is_none() && kind.is_none() {
                    e.breaking = dr.breaking;
                }
                if e.text.trim().is_empty() {
                    e.text = dr.text;
                }
            }
            if e.kind.is_empty() {
                bail!("the change has no public surface to draft from: give --type and the text");
            }
            if e.text.trim().is_empty() {
                bail!("give the entry's text");
            }
            let p = add(&root, &e)?;
            println!("{}", p.strip_prefix(&root).unwrap_or(&p).display());
            Ok(0)
        }
        Cmd::Pending { json } => {
            let (es, bad) = entries(&root);
            let bump = es.iter().map(Entry::bump).max().unwrap_or_default();
            let cur = current_version(&std::fs::read_to_string(root.join(FILE)).unwrap_or_default());
            let next = next_version(cur.unwrap_or((0, 0, 0)), bump);
            let commits = crate::release::commits(&root, &crate::release::settings(&root)?);
            let notes = commits.as_ref().map(|c| crate::release::disagreements(c, bump)).unwrap_or_default();
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "entries": es.iter().map(|e| serde_json::json!({ "id": e.id, "type": e.kind, "breaking": e.breaking, "scope": e.scope, "text": e.text })).collect::<Vec<_>>(), "invalid": bad, "bump": bump, "current": cur.map(|(a, b, c)| format!("{a}.{b}.{c}")), "next": format!("{}.{}.{}", next.0, next.1, next.2), "commits": commits, "notes": notes })
                    )?
                );
            } else {
                for e in &es {
                    println!(
                        "{:<10} {}{}{}",
                        e.kind,
                        if e.breaking == Some(true) { "[breaking] " } else { "" },
                        e.scope.as_deref().map(|s| format!("{s}: ")).unwrap_or_default(),
                        e.text.lines().next().unwrap_or("")
                    );
                }
                for b in &bad {
                    println!("invalid: {b}");
                }
                println!(
                    "{} entr{}; next version {}.{}.{} ({})",
                    es.len(),
                    if es.len() == 1 { "y" } else { "ies" },
                    next.0,
                    next.1,
                    next.2,
                    bump.name()
                );
                if let Some(c) = &commits {
                    println!(
                        "{} commit{} since {}: {} ({} not in the Conventional Commits form)",
                        c.count,
                        if c.count == 1 { "" } else { "s" },
                        c.since,
                        c.bump.name(),
                        c.unreadable
                    );
                }
                for n in &notes {
                    println!("note: {n}");
                }
            }
            Ok(if bad.is_empty() { 0 } else { 1 })
        }
        Cmd::Release { version, dry_run, json } => {
            let r = release(&root, version.as_deref(), dry_run)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
                return Ok(0);
            }
            print!("{}", r.section);
            println!(
                "\n{} {} ({} entries, {} bump)",
                if r.written { "wrote" } else { "would write" },
                r.version,
                r.entries,
                r.bump.name()
            );
            for f in &r.files {
                println!(
                    "{} the version in {}: {} -> {}",
                    if r.written { "set" } else { "would set" },
                    f.path,
                    f.was,
                    r.version
                );
            }
            for n in &r.notes {
                println!("note: {n}");
            }
            if r.written {
                let mut add = vec![FILE.to_string(), DIR.to_string()];
                add.extend(r.files.iter().map(|f| f.path.clone()));
                println!(
                    "\nNext: git add {} && git commit -m \"chore(release): {}\" && git tag -a {} -m \"{}\" && git push origin HEAD {}",
                    add.join(" "),
                    r.tag,
                    r.tag,
                    r.tag,
                    r.tag
                );
            }
            Ok(0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(dir: &Path, args: &[&str]) {
        let o = Command::new(crate::sysdetect::git())
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "init.defaultBranch=main",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    }

    #[test]
    fn public_surface_per_language() {
        let names = |path: &str, src: &str| {
            let mut v = surface(path, src).into_keys().map(|(_, n)| n).collect::<Vec<_>>();
            v.sort();
            v
        };
        assert_eq!(names("a.rs", "pub fn a() {}\nfn b() {}\npub(crate) fn c() {}\npub struct D;\n"), vec!["D", "a"]);
        assert_eq!(
            names(
                "a.py",
                "def a():\n    def inner():\n        pass\n\ndef _b():\n    pass\n\nclass C:\n    def __init__(self):\n        pass\n    def _p(self):\n        pass\n    def m(self):\n        pass\n"
            ),
            vec!["C", "C.__init__", "C.m", "a"]
        );
        assert_eq!(
            names(
                "a.ts",
                "export function a() {}\nfunction b() {}\nexport class C {\n  m() {}\n  private p() {}\n}\nclass D {\n  n() {}\n}\n"
            ),
            vec!["C", "C.m", "a"]
        );
        assert_eq!(names("a.go", "package a\nfunc A() {}\nfunc b() {}\n"), vec!["A"]);
    }

    #[test]
    fn diff_entries_check_and_release() {
        let t = std::env::temp_dir().join(format!("gm-changelog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("src")).unwrap();
        g(&t, &["init", "-q"]);
        std::fs::write(t.join("src/lib.rs"), "pub fn keep(a: u32) {}\npub fn gone() {}\nfn private() {}\n").unwrap();
        std::fs::write(
            t.join("src/api.py"),
            "router = APIRouter()\n\n@router.get(\"/items\")\ndef items():\n    pass\n",
        )
        .unwrap();
        std::fs::write(t.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        std::fs::write(t.join("pyproject.toml"), "[project]\nname = \"x\"\n").unwrap();
        std::fs::write(t.join("src/main.rs"), "pub fn run() {}\n").unwrap();
        std::fs::create_dir_all(t.join("web")).unwrap();
        std::fs::write(t.join("web/package.json"), "{\"private\": true}\n").unwrap();
        std::fs::write(t.join("web/app.ts"), "export function old() {}\n").unwrap();
        g(&t, &["add", "."]);
        g(&t, &["commit", "-qm", "base"]);
        g(&t, &["checkout", "-qb", "feat/new-thing"]);
        // A body-only change, a changed signature, a removal, an addition, a new route, a migration.
        std::fs::write(
            t.join("src/lib.rs"),
            "pub fn keep(a: u32, b: bool) {}\nfn private() { let _ = 1; }\npub fn fresh() {}\n",
        )
        .unwrap();
        std::fs::write(t.join("src/api.py"), "router = APIRouter()\n\n@router.get(\"/items\")\ndef items():\n    pass\n\n@router.post(\"/items\")\ndef create():\n    pass\n").unwrap();
        std::fs::create_dir_all(t.join("db/migrations")).unwrap();
        std::fs::write(t.join("db/migrations/0002_add.sql"), "alter table x add y int;\n").unwrap();
        // In applications (a binary target, a private package) exports aren't an API.
        std::fs::write(t.join("src/main.rs"), "pub fn start() {}\n").unwrap();
        std::fs::write(t.join("web/app.ts"), "export function renamed() {}\n").unwrap();
        let d = diff(&t, Some("main"), None).unwrap();
        let got: Vec<(&str, &str, &str)> = d.items.iter().map(|i| (i.change, i.kind, i.name.as_str())).collect();
        assert!(got.contains(&("changed", "api", "keep")), "{got:?}");
        assert!(got.contains(&("removed", "api", "gone")), "{got:?}");
        assert!(got.contains(&("added", "api", "fresh")), "{got:?}");
        assert!(got.contains(&("added", "api", "create")), "{got:?}");
        assert!(got.contains(&("added", "migration", "db/migrations/0002_add.sql")), "{got:?}");
        assert!(!got.iter().any(|g| ["private", "run", "start", "old", "renamed"].contains(&g.2)), "{got:?}");
        assert!(got.iter().any(|g| g.0 == "added" && g.1 == "route" && g.2.contains("POST")), "{got:?}");
        assert!(!got.iter().any(|g| g.1 == "route" && g.2.contains("GET")), "an unchanged route isn't listed: {got:?}");
        assert_eq!(d.bump, Bump::Major);

        // No entry: the check fails and offers a draft.
        let c = check(&t, &d);
        assert!(!c.ok && c.draft.is_some(), "{c:?}");
        // An entry that doesn't say it breaks anything: still not enough.
        add(
            &t,
            &Entry { id: String::new(), kind: "added".into(), breaking: None, scope: None, text: "New things.".into() },
        )
        .unwrap();
        let c = check(&t, &d);
        assert!(!c.ok && c.problems[0].contains("can break callers"), "{c:?}");
        add(
            &t,
            &Entry {
                id: String::new(),
                kind: "changed".into(),
                breaking: Some(true),
                scope: Some("core".into()),
                text: "`keep` takes a flag; `gone` is gone.".into(),
            },
        )
        .unwrap();
        let c = check(&t, &d);
        assert!(c.ok, "{c:?}");
        assert!(t.join(DIR).join("feat-new-thing-2.md").is_file());

        // Release: 0.x, breaking → 0.1.0 from nothing, then 0.2.0.
        let r = release(&t, None, false).unwrap();
        assert_eq!(r.version, "0.1.0");
        let log = std::fs::read_to_string(t.join(FILE)).unwrap();
        assert!(log.contains("## [Unreleased]\n\n## [0.1.0] - "), "{log}");
        assert!(
            log.contains("### Added\n\n- New things.\n")
                && log.contains("### Changed\n\n- **Breaking:** **core:** `keep` takes a flag"),
            "{log}"
        );
        assert!(entries(&t).0.is_empty());
        add(&t, &Entry { id: "fix".into(), kind: "fixed".into(), breaking: None, scope: None, text: "A fix.".into() })
            .unwrap();
        let r = release(&t, None, false).unwrap();
        assert_eq!(r.version, "0.1.1");
        let log = std::fs::read_to_string(t.join(FILE)).unwrap();
        assert!(log.find("## [0.1.1]").unwrap() < log.find("## [0.1.0]").unwrap(), "{log}");
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn versions() {
        assert_eq!(next_version((1, 2, 3), Bump::Major), (2, 0, 0));
        assert_eq!(next_version((0, 4, 1), Bump::Major), (0, 5, 0));
        assert_eq!(next_version((1, 2, 3), Bump::Minor), (1, 3, 0));
        assert_eq!(next_version((1, 2, 3), Bump::Patch), (1, 2, 4));
        assert_eq!(
            current_version("# Changelog\n\n## [Unreleased]\n\n## [1.4.0] - 2026-01-01\n## [1.3.0]\n"),
            Some((1, 4, 0))
        );
        assert!(parse_entry("x", "---\ntype: nope\n---\nhi\n").is_err());
        let e = parse_entry("x", "---\ntype: fixed\nscope: web\n---\nA fix.\n").unwrap();
        assert_eq!((e.kind.as_str(), e.scope.as_deref(), e.text.as_str()), ("fixed", Some("web"), "A fix."));
        assert_eq!(parse_entry("x", &render_entry(&e)).unwrap(), e);
        // Someone looked: a signature changed, callers keep working.
        let e = parse_entry("y", "---\ntype: changed\nbreaking: false\n---\nAn optional flag.\n").unwrap();
        assert_eq!((e.breaking, e.bump()), (Some(false), Bump::Minor));
    }

    #[test]
    fn entries_name_the_file_that_is_wrong_and_skip_hidden_ones() {
        let t = std::env::temp_dir().join(format!("gm-changelog-entries-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let d = t.join(DIR);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("good.md"), "---\ntype: fixed\n---\nA fix.\n").unwrap();
        std::fs::write(d.join("bad.md"), "---\ntype: nope\n---\nhi\n").unwrap();
        std::fs::write(d.join("binary.md"), [0xff, 0xfe, 0x00]).unwrap();
        // What macOS leaves next to a file copied to another filesystem.
        std::fs::write(d.join("._good.md"), [0x00, 0x05, 0x16, 0x07, 0xff]).unwrap();
        let (ok, mut bad) = entries(&t);
        bad.sort();
        assert_eq!(ok.len(), 1);
        assert_eq!(bad.len(), 2, "{bad:?}");
        assert!(bad[0].starts_with(".gittem/changes/bad.md: type `nope`"), "{bad:?}");
        assert!(bad[1].starts_with(".gittem/changes/binary.md: "), "{bad:?}");
        let _ = std::fs::remove_dir_all(&t);
    }
}
