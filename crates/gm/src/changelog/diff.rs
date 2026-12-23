//! What a change does to the code's surface, worked out from the code: public declarations parsed
//! at the base and at the head and compared, routes, migrations and manifests; and that as text.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::git;
use crate::index::{Lang, Symbol};

use super::members::{Members, members};
use super::{Bump, Item, SemanticDiff};

/// Items past this many are counted, not listed.
const MAX_ITEMS: usize = 400;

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

/// What changed in the members of the containers that are public before and after; a container that
/// is itself added, removed or moved says it all.
fn member_items(path: &str, a: &Members, b: &Members, both: impl Fn(&str) -> bool) -> Vec<Item> {
    let mut items = Vec::new();
    let keys: BTreeSet<_> = a.keys().chain(b.keys()).filter(|(container, _)| both(container)).collect();
    for k in keys {
        let (before, after) = (a.get(k), b.get(k));
        let (change, bump) = match (before, after) {
            (Some(x), Some(y)) if x.same(y) => continue,
            (Some(_), Some(_)) => ("changed", Bump::Major),
            (Some(_), None) => ("removed", Bump::Major),
            (None, Some(y)) => ("added", if y.adding_breaks { Bump::Major } else { Bump::Minor }),
            (None, None) => continue,
        };
        // A field on its own doesn't say whose it is.
        let shown = |m: Option<&super::members::Member>| m.map(|m| format!("{}: {}", k.0, m.shown));
        items.push(Item {
            kind: "api",
            change,
            path: path.to_string(),
            name: format!("{}.{}", k.0, k.1),
            before: shown(before),
            after: shown(after),
            bump,
        });
    }
    items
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
            let sha = git::read(root, &["rev-parse", "--verify", &format!("{r}^{{commit}}")])
                .map(|s| s.trim().to_string())
                .with_context(|| format!("no commit `{r}`"))?;
            d.head = sha[..sha.len().min(12)].to_string();
            let parent = git::read(root, &["rev-parse", "--verify", &format!("{sha}^")])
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
            d.base_reason = b.reason.clone();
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
    let out = git::read(root, &args).context("git diff failed")?;
    let mut changed: Vec<(char, String)> = Vec::new();
    let mut it = out.split('\0').filter(|x| !x.is_empty());
    while let (Some(st), Some(p)) = (it.next(), it.next()) {
        changed.push((st.chars().next().unwrap_or('M'), p.to_string()));
    }
    if to.is_none()
        && let Some(o) = git::read(root, &["ls-files", "-z", "--others", "--exclude-standard"])
    {
        changed.extend(o.split('\0').filter(|x| !x.is_empty()).map(|p| ('A', p.to_string())));
    }
    changed.retain(|(_, p)| !skipped(p));
    d.files_changed = changed.len();

    let old_text = |p: &str| git::read(root, &["show", &format!("{from}:{p}")]);
    let new_text = |p: &str| match &to {
        Some(t) => git::read(root, &["show", &format!("{t}:{p}")]),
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
        let api = libs.api(path, after.as_deref().or(before.as_deref()).unwrap_or(""));
        let (a, b) = if api {
            (
                before.as_deref().map(|t| surface(path, t)).unwrap_or_default(),
                after.as_deref().map(|t| surface(path, t)).unwrap_or_default(),
            )
        } else {
            Default::default()
        };
        if api && let (Some(old), Some(new), Some(lang)) = (&before, &after, Lang::from_path(Path::new(path))) {
            let has = |s: &BTreeMap<(String, String), BTreeSet<String>>, c: &str| s.keys().any(|(_, n)| n == c);
            items.extend(member_items(path, &members(lang, old), &members(lang, new), |c| has(&a, c) && has(&b, c)));
        }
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
    // Contract files, by their format's rules; routes are above. Only what is sure to break.
    let paths: Vec<String> = changed.iter().map(|(_, p)| p.clone()).collect();
    let sides = crate::breaking::Sides { root, from: &from, to: to.as_deref() };
    for c in crate::breaking::compare(&sides, &paths, false).changes {
        if c.level == crate::breaking::Level::Breaking {
            items.push(Item {
                kind: "contract",
                change: if c.what.starts_with("removed") { "removed" } else { "changed" },
                before: Some(c.say()),
                after: None,
                path: c.path,
                name: c.name,
                bump: Bump::Major,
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

/// How many items the text output lists before it says how many more there are.
pub const SHOWN: usize = 40;

/// The diff as text: every item with `all`, else the first [`SHOWN`] (the biggest bumps first).
pub fn render_diff(d: &SemanticDiff, all: bool) -> String {
    let mut s = format!(
        "{} against {}{}: {} files changed\n",
        d.head,
        d.base.as_deref().unwrap_or("?"),
        match (d.base_sha.as_deref(), d.base_reason.as_deref()) {
            (Some(x), Some(why)) => format!(" ({}, {why})", &x[..x.len().min(9)]),
            (Some(x), None) => format!(" ({})", &x[..x.len().min(9)]),
            (None, _) => String::new(),
        },
        d.files_changed
    );
    if d.items.is_empty() {
        s.push_str(
            "No change to the public surface: no new, removed or changed public declarations, routes or migrations.\n",
        );
    }
    let shown = if all { d.items.len() } else { d.items.len().min(SHOWN) };
    for i in &d.items[..shown] {
        let what = match (&i.before, &i.after) {
            (Some(b), Some(a)) => format!("{b}  ->  {a}"),
            (None, Some(a)) => a.clone(),
            (Some(b), None) => b.clone(),
            (None, None) => i.name.clone(),
        };
        s.push_str(&format!("  {:<5} {:<7} {:<10} {}  {}\n", i.bump.name(), i.change, i.kind, i.path, what));
    }
    let left = d.items.len() - shown;
    if left > 0 {
        s.push_str(&format!(
            "  ... and {} more: --all lists them{}\n",
            left + d.more,
            if d.more > 0 { format!(" (the first {})", d.items.len()) } else { String::new() }
        ));
    } else if d.more > 0 {
        s.push_str(&format!("  ... and {} more\n", d.more));
    }
    s.push_str(&format!("Version bump it asks for: {}\n", d.bump.name()));
    if let Some(n) = &d.note {
        s.push_str(&format!("{n}\n"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text lists the first items and says how to see the rest; `--all` lists every one.
    #[test]
    fn text_output_lists_the_first_items() {
        let item = |i: usize| Item {
            kind: "api",
            change: "added",
            path: "src/lib.rs".into(),
            name: format!("f{i}"),
            before: None,
            after: Some(format!("pub fn f{i}()")),
            bump: Bump::Minor,
        };
        let d = SemanticDiff {
            head: "working tree".into(),
            items: (0..SHOWN + 5).map(item).collect(),
            ..Default::default()
        };
        let short = render_diff(&d, false);
        assert!(short.contains("pub fn f39()") && !short.contains("pub fn f40()"), "{short}");
        assert!(short.contains("... and 5 more: --all lists them\n"), "{short}");
        let all = render_diff(&d, true);
        assert!(all.contains("pub fn f44()") && !all.contains("more"), "{all}");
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
}
