//! Dead code: functions, types and files nothing refers to.
//!
//! A symbol is unreferenced when its name occurs in the code only where it is defined, and no
//! other text in the repo (a string in another file, a YAML/JSON config, a template, a CDK handler
//! path) mentions it either. Framework entry points are left out: decorated or attributed
//! definitions, `export default`, Next.js route files, test code, `main`, dunder methods, methods
//! that may implement an interface or override a base class. What's left is code a reviewer can
//! delete with little risk; `confidence` says how little.
//!
//! Files are unreferenced when nothing imports them (Python, TypeScript, JavaScript, where imports
//! resolve) and nothing mentions their module name, and they aren't an entry point by name or place.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use serde::Serialize;

use crate::index::{CodeIndex, Lang, STOP_NAMES, is_test_path, skip_dir};

const MAX_ITEMS: usize = 1500;

#[derive(Debug, Clone, Serialize)]
pub struct DeadSymbol {
    pub name: String,
    pub kind: String,
    pub path: String,
    pub line: usize,
    pub end_line: usize,
    pub lines: usize,
    pub lang: String,
    /// high: private / not exported, nothing anywhere names it. medium: exported or public, so
    /// something outside the repo might still use it.
    pub confidence: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeadFile {
    pub path: String,
    pub lines: usize,
    pub symbols: usize,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct DeadDir {
    pub dir: String,
    pub symbols: usize,
    pub lines: usize,
    pub files: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeadCodeReport {
    pub symbols: Vec<DeadSymbol>,
    pub symbols_total: usize,
    pub symbol_lines: usize,
    pub files: Vec<DeadFile>,
    pub file_lines: usize,
    pub dirs: Vec<DeadDir>,
    pub checked_symbols: usize,
    pub duration_ms: u64,
}

const NEXT_NAMES: &[&str] = &[
    "Page",
    "Layout",
    "Loading",
    "NotFound",
    "Template",
    "Default",
    "GET",
    "POST",
    "PUT",
    "PATCH",
    "DELETE",
    "HEAD",
    "OPTIONS",
    "generateMetadata",
    "generateStaticParams",
    "generateViewport",
    "middleware",
    "config",
    "metadata",
    "revalidate",
    "dynamic",
    "runtime",
    "getServerSideProps",
    "getStaticProps",
    "getStaticPaths",
];

/// Names frameworks call by convention, wherever they're defined.
const CONVENTION: &[&str] = &[
    "main",
    "init",
    "setup",
    "teardown",
    "handler",
    "lambda_handler",
    "handle",
    "run",
    "Main",
    "Configure",
    "ConfigureServices",
    "OnModelCreating",
    "Up",
    "Down",
    "BuildTargetModel",
    "Dispose",
    "ToString",
    "Equals",
    "GetHashCode",
    "render",
    "constructor",
    "setUp",
    "tearDown",
    "Program",
    "Startup",
    "App",
    "default",
];

fn decorated(lines: &[&str], line: usize, lang: Lang) -> bool {
    // Walk up over attribute/decorator lines directly above the definition.
    let mut l = line.saturating_sub(1);
    while l > 0 {
        let t = lines.get(l - 1).map(|s| s.trim_start()).unwrap_or("");
        let is_attr = match lang {
            Lang::Python | Lang::TypeScript | Lang::Tsx | Lang::JavaScript => t.starts_with('@'),
            Lang::Rust => t.starts_with("#["),
            Lang::CSharp => t.starts_with('['),
            Lang::Go => t.starts_with("//go:") || t.starts_with("//export"),
            Lang::Java | Lang::Kotlin => t.starts_with('@'),
            Lang::Php => t.starts_with("#["),
            Lang::Ruby | Lang::C => false,
        };
        if is_attr {
            return true;
        }
        // Multi-line decorator arguments: keep walking while inside them.
        if t.is_empty() || t.starts_with(')') || t.starts_with('}') || t.ends_with(',') {
            l -= 1;
            continue;
        }
        return false;
    }
    false
}

/// Count whole-word occurrences of `name` in `text`.
fn word_count(text: &str, name: &str) -> usize {
    let b = text.as_bytes();
    let w = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    text.match_indices(name)
        .filter(|(i, _)| (*i == 0 || !w(b[i - 1])) && (i + name.len() >= b.len() || !w(b[i + name.len()])))
        .count()
}

/// Text files outside the index that can name code: configs, templates, infra.
fn other_text(idx: &CodeIndex) -> Vec<String> {
    const EXT: &[&str] = &[
        "yml", "yaml", "json", "toml", "ini", "cfg", "html", "xml", "xaml", "csproj", "graphql", "gql", "sql", "tf",
        "j2", "jinja", "env", "conf", "props", "targets", "razor", "cshtml", "vue", "svelte", "proto",
    ];
    let indexed: HashSet<&str> = idx.files.iter().map(|f| f.path.as_str()).collect();
    let mut out = Vec::new();
    let walker = ignore::WalkBuilder::new(&idx.root)
        .hidden(false)
        .filter_entry(|e| e.file_name().to_str().is_none_or(|n| n != ".git" && !skip_dir(n)))
        .build();
    for e in walker.flatten() {
        if !e.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let name = e.file_name().to_string_lossy();
        let ext_ok = name.rsplit_once('.').is_some_and(|(_, x)| EXT.contains(&x))
            || matches!(name.as_ref(), "Dockerfile" | "Procfile" | "Makefile" | "justfile");
        if !ext_ok
            || e.metadata().map(|m| m.len() > 2_000_000).unwrap_or(true)
            || name.ends_with(".lock")
            || name == "package-lock.json"
        {
            continue;
        }
        let rel = e.path().strip_prefix(&idx.root).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        if indexed.contains(rel.as_str()) {
            continue;
        }
        if let Ok(t) = std::fs::read_to_string(e.path()) {
            out.push(t);
        }
    }
    out
}

/// Names found as whole words in any of `texts`.
fn mentioned(texts: &[String], names: &[String]) -> HashSet<String> {
    let mut out = HashSet::new();
    if names.is_empty() {
        return out;
    }
    let Ok(ac) = aho_corasick::AhoCorasick::new(names) else { return out };
    let w = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    for t in texts {
        let b = t.as_bytes();
        for m in ac.find_overlapping_iter(b) {
            if (m.start() == 0 || !w(b[m.start() - 1])) && (m.end() == b.len() || !w(b[m.end()])) {
                out.insert(names[m.pattern().as_usize()].clone());
            }
        }
    }
    out
}

/// Generated clients and code: regenerated, not hand-pruned.
fn is_generated(low: &str) -> bool {
    ["swagger", "openapi", "codegen", "generated", "/gen/", "_pb2", ".pb."].iter().any(|g| low.contains(g))
}

fn is_entry_file(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.split('.').next().unwrap_or(file);
    let dirs: Vec<&str> = path.split('/').collect();
    matches!(
        stem,
        "index"
            | "main"
            | "app"
            | "App"
            | "__init__"
            | "__main__"
            | "manage"
            | "setup"
            | "conftest"
            // Django and Sphinx load these by name.
            | "apps"
            | "admin"
            | "urls"
            | "models"
            | "conf"
            | "wsgi"
            | "asgi"
            | "server"
            | "cli"
            | "handler"
            | "lambda_function"
            | "page"
            | "layout"
            | "route"
            | "middleware"
            | "instrumentation"
            | "env"
            | "vite-env"
            | "global"
            | "globals"
    ) || file.contains(".config.")
        || file.ends_with(".d.ts")
        || file.contains(".stories.")
        || dirs.iter().any(|d| {
            matches!(
                *d,
                "pages"
                    | "app"
                    | "routes"
                    | "scripts"
                    | "bin"
                    | "migrations"
                    | "alembic"
                    | "versions"
                    | "lambdas"
                    | "handlers"
                    | "commands"
                    | "management"
                    | "tools"
                    | "examples"
                    | "e2e"
                    | "fixtures"
                    | "public"
                    | "stories"
            )
        })
}

/// A Python definition its framework finds without anything naming it: Sphinx's settings in
/// `conf.py`, what Django reads from `apps.py`, `admin.py` and `urls.py`, and test classes.
fn by_convention(s: &crate::index::Sym, idx: &CodeIndex) -> bool {
    if !s.path.ends_with(".py") {
        return false;
    }
    let sig = s.sig.unwrap_or("");
    if s.kind == "class" && (sig.contains("TestCase") || s.name.ends_with("Test") || s.name.ends_with("Tests")) {
        return true;
    }
    if s.container.is_some() {
        return false;
    }
    match s.path.rsplit('/').next().unwrap_or("") {
        "conf.py" => {
            s.kind != "class"
                && (s.path.split('/').any(|d| matches!(d, "docs" | "doc"))
                    || idx.file_content(s.path).is_some_and(|c| c.contains("sphinx") || c.contains("html_theme")))
        }
        "apps.py" => sig.contains("Config"),
        "admin.py" => sig.contains("Admin") || sig.contains("Inline"),
        "urls.py" => matches!(s.name, "urlpatterns" | "app_name") || s.name.starts_with("handler"),
        _ => false,
    }
}

/// Whether the file builds names that start like `name` at run time:
/// `getattr(view, "_get_next_%s" % period)` for `_get_next_month`.
fn name_is_built(content: &str, name: &str) -> bool {
    name.match_indices('_').map(|(i, _)| &name[..=i]).filter(|p| p.len() >= 4).any(|p| {
        ['"', '\'']
            .iter()
            .any(|q| ["%", "{", &q.to_string()].iter().any(|end| content.contains(&format!("{q}{p}{end}"))))
    })
}

pub fn analyze(idx: &CodeIndex) -> DeadCodeReport {
    let start = Instant::now();
    // Definitions per name across the repo.
    let mut defs: HashMap<&str, usize> = HashMap::new();
    let mut all_syms = Vec::new();
    for f in &idx.files {
        for s in idx.symbols_in(&f.path) {
            *defs.entry(s.name).or_default() += 1;
            all_syms.push(s);
        }
    }
    let checked = all_syms.len();

    // 1. Candidates by identifier counts: every occurrence of the name is a definition.
    let mut cands = Vec::new();
    for s in &all_syms {
        let name = s.name;
        if name.len() < 3
            || STOP_NAMES.contains(&name)
            || CONVENTION.contains(&name)
            || is_test_path(s.path)
            || name.starts_with("test")
            || name.starts_with("Test")
            || by_convention(s, idx)
            || name.starts_with("__")
        {
            continue;
        }
        let occurrences: usize = idx.files_using(name).iter().map(|(_, c)| *c).sum();
        if occurrences > defs.get(name).copied().unwrap_or(1) {
            continue;
        }
        cands.push(*s);
    }

    // 2. Framework and language rules, per definition.
    let mut kept: Vec<(crate::index::Sym, &'static str)> = Vec::new();
    // A file at a time, as its candidates follow each other.
    for in_file in cands.chunk_by(|a, b| a.path == b.path) {
        let Some(fi) = idx.file_index(in_file[0].path) else { continue };
        let f = &idx.files[fi];
        let text = f.text();
        let lines: Vec<&str> = text.lines().collect();
        for &s in in_file {
            let def_line = lines.get(s.line.saturating_sub(1)).copied().unwrap_or("").trim_start();
            if decorated(&lines, s.line, f.lang)
                || def_line.contains("export default")
                || def_line.contains("override ")
                || def_line.contains("impl ")
            {
                continue;
            }
            if (s.path.contains("/app/") || s.path.starts_with("app/") || s.path.contains("/pages/"))
                && NEXT_NAMES.contains(&s.name)
            {
                continue;
            }
            // Generated clients and code: regenerated, not hand-pruned.
            let low = s.path.to_lowercase();
            if is_generated(&low) {
                continue;
            }
            if f.lang == Lang::CSharp {
                let n = s.name;
                // MVVM source-generator hooks (`partial void OnXChanged`), XAML markup extensions,
                // converters and behaviors (named without their suffix in XAML), extension-method holders.
                let hook = (n.starts_with("On") && (n.ends_with("Changed") || n.ends_with("Changing")))
                    || def_line.contains("partial ");
                let xaml = [
                    "Extension",
                    "Extensions",
                    "Converter",
                    "Behavior",
                    "Effect",
                    "Renderer",
                    "Handler",
                    "TemplateSelector",
                ]
                .iter()
                .any(|x| n.ends_with(x));
                if hook || xaml {
                    continue;
                }
            }
            let method = s.container.is_some()
                || s.kind == "method"
                || s.kind == "property"
                || s.kind == "constructor"
                || s.kind == "event";
            let confidence = match f.lang {
                Lang::Python => {
                    if method {
                        // Private helpers only: public methods are framework hooks and overrides.
                        if !s.name.starts_with('_') {
                            continue;
                        }
                        if name_is_built(&text, s.name) { "medium" } else { "high" }
                    } else if s.name.starts_with('_') {
                        "high"
                    } else {
                        "medium"
                    }
                }
                Lang::TypeScript | Lang::Tsx | Lang::JavaScript => {
                    if method {
                        if !(def_line.starts_with("private ") || def_line.starts_with('#')) {
                            continue;
                        }
                        "high"
                    } else if def_line.starts_with("export ") {
                        "medium"
                    } else {
                        "high"
                    }
                }
                Lang::Rust => {
                    if method || s.kind == "module" || s.kind == "macro" {
                        continue;
                    }
                    // The compiler already flags private items: report public ones nobody uses.
                    if !def_line.starts_with("pub") {
                        continue;
                    }
                    "medium"
                }
                Lang::Go => {
                    if method {
                        continue;
                    }
                    if s.name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) { "medium" } else { "high" }
                }
                Lang::CSharp | Lang::Java => {
                    if method {
                        if !def_line.starts_with("private ") {
                            continue;
                        }
                        "high"
                    } else if def_line.contains("public ") {
                        "medium"
                    } else {
                        "high"
                    }
                }
                Lang::Kotlin | Lang::Php => {
                    if method {
                        if !def_line.contains("private ") {
                            continue;
                        }
                        "high"
                    } else if def_line.contains("private ") {
                        "high"
                    } else {
                        // Public by default in Kotlin and PHP; frameworks find classes by reflection.
                        "medium"
                    }
                }
                // Methods are called by name (`send`, `method_missing`, callbacks): only functions.
                Lang::Ruby => {
                    if method {
                        continue;
                    }
                    "medium"
                }
                Lang::C => {
                    if def_line.starts_with("static ") {
                        "high"
                    } else {
                        "medium"
                    }
                }
            };
            kept.push((s, confidence));
        }
    }

    // 3. Text mentions: the name in a string or comment in another indexed file, or the same file
    // more often than it's defined there, or in a config/template outside the index.
    let names: Vec<String> =
        kept.iter().map(|(s, _)| s.name.to_string()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let found = idx.files_containing(&names);
    let others = other_text(idx);
    let outside = mentioned(&others, &names);
    let mut defs_in_file: HashMap<(&str, &str), usize> = HashMap::new();
    for (s, _) in &kept {
        *defs_in_file.entry((s.path, s.name)).or_default() += 1;
    }
    let def_paths: HashMap<&str, HashSet<&str>> = kept.iter().fold(HashMap::new(), |mut m, (s, _)| {
        m.entry(s.name).or_default().insert(s.path);
        m
    });
    let mut symbols: Vec<DeadSymbol> = Vec::new();
    for (s, confidence) in kept {
        if outside.contains(s.name) {
            continue;
        }
        let homes = &def_paths[s.name];
        if found.get(s.name).is_some_and(|fs| fs.iter().any(|&f| !homes.contains(idx.files[f as usize].path.as_str())))
        {
            continue;
        }
        let content = idx.file_content(s.path).unwrap_or_default();
        if word_count(&content, s.name) > defs_in_file[&(s.path, s.name)] {
            continue;
        }
        let lang = idx.files[idx.file_index(s.path).unwrap_or(0)].lang.name().to_string();
        symbols.push(DeadSymbol {
            name: s.name.to_string(),
            kind: s.kind.to_string(),
            path: s.path.to_string(),
            line: s.line,
            end_line: s.end_line,
            lines: s.end_line.saturating_sub(s.line) + 1,
            lang,
            confidence,
        });
    }

    // 4. Files nothing imports.
    let imports = idx.imports();
    let mut importers = vec![0usize; idx.files.len()];
    for (fi, imp) in imports.iter().enumerate() {
        if let Some(set) = imp {
            for &t in set {
                if t != fi {
                    importers[t] += 1;
                }
            }
        }
    }
    let mut file_cands: Vec<usize> = (0..idx.files.len())
        .filter(|&i| {
            let f = &idx.files[i];
            matches!(f.lang, Lang::Python | Lang::TypeScript | Lang::Tsx | Lang::JavaScript)
                && imports[i].is_some()
                && importers[i] == 0
                && f.fan_in == 0
                && !is_test_path(&f.path)
                && !is_entry_file(&f.path)
                && !is_generated(&f.path.to_lowercase())
        })
        .collect();
    let stems: Vec<String> = file_cands
        .iter()
        .map(|&i| {
            let p = &idx.files[i].path;
            let file = p.rsplit('/').next().unwrap_or(p);
            file.split('.').next().unwrap_or(file).to_string()
        })
        .collect();
    let uniq: Vec<String> = stems.iter().cloned().collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let stem_found = idx.files_containing(&uniq);
    let stem_outside = mentioned(&others, &uniq);
    file_cands = file_cands
        .into_iter()
        .zip(stems)
        .filter(|(i, stem)| {
            !stem_outside.contains(stem) && !stem_found.get(stem).is_some_and(|fs| fs.iter().any(|&f| f as usize != *i))
        })
        .map(|(i, _)| i)
        .collect();
    let mut files: Vec<DeadFile> = file_cands
        .iter()
        .map(|&i| {
            let f = &idx.files[i];
            DeadFile { path: f.path.clone(), lines: f.lines as usize, symbols: f.symbols.len() }
        })
        .collect();
    let dead_files: HashSet<&str> = files.iter().map(|f| f.path.as_str()).collect();
    // A symbol inside a dead file is covered by the file.
    symbols.retain(|s| !dead_files.contains(s.path.as_str()));

    let mut dirs: BTreeMap<String, DeadDir> = BTreeMap::new();
    let dir_of = |p: &str| {
        let parts: Vec<&str> = p.split('/').collect();
        if parts.len() <= 2 { parts[0].to_string() } else { format!("{}/{}", parts[0], parts[1]) }
    };
    for s in &symbols {
        let d = dirs.entry(dir_of(&s.path)).or_default();
        d.symbols += 1;
        d.lines += s.lines;
    }
    for f in &files {
        let d = dirs.entry(dir_of(&f.path)).or_default();
        d.files += 1;
        d.lines += f.lines;
    }
    let mut dirs: Vec<DeadDir> = dirs
        .into_iter()
        .map(|(dir, mut d)| {
            d.dir = dir;
            d
        })
        .collect();
    dirs.sort_by_key(|a| std::cmp::Reverse(a.lines));
    dirs.truncate(60);

    let symbols_total = symbols.len();
    let symbol_lines = symbols.iter().map(|s| s.lines).sum();
    symbols.sort_by(|a, b| {
        (a.confidence != "high", std::cmp::Reverse(a.lines), &a.path).cmp(&(
            b.confidence != "high",
            std::cmp::Reverse(b.lines),
            &b.path,
        ))
    });
    symbols.truncate(MAX_ITEMS);
    let file_lines = files.iter().map(|f| f.lines).sum();
    files.sort_by_key(|a| std::cmp::Reverse(a.lines));
    files.truncate(MAX_ITEMS);
    DeadCodeReport {
        symbols,
        symbols_total,
        symbol_lines,
        files,
        file_lines,
        dirs,
        checked_symbols: checked,
        duration_ms: start.elapsed().as_millis() as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words() {
        assert_eq!(word_count("foo foo_bar foo() xfoo", "foo"), 2);
    }

    #[test]
    fn entry_files() {
        assert!(is_entry_file("dashboard/src/app/assets/page.tsx"));
        assert!(is_entry_file("src/x/__init__.py"));
        assert!(!is_entry_file("src/x/helpers.py"));
    }

    #[test]
    fn what_python_frameworks_load_is_not_dead() {
        let t = std::env::temp_dir().join(format!("gm-dead-{}", uuid::Uuid::new_v4()));
        for (p, s) in [
            ("docs/conf.py", "project = \"site\"\nhtml_theme = \"furo\"\nexclude_patterns = [\"_build\"]\n"),
            (
                "polls/apps.py",
                "from django.apps import AppConfig\n\nclass PollsConfig(AppConfig):\n    name = \"polls\"\n\ndef left_over():\n    pass\n",
            ),
            ("polls/checks.py", "class QuestionTests(Base):\n    pass\n\ndef never_called():\n    pass\n"),
            (
                "polls/dates.py",
                "class View:\n    def step(self, p):\n        return getattr(self, \"_get_next_%s\" % p)()\n\n    def _get_next_month(self):\n        pass\n\n    def _unused_helper(self):\n        pass\n",
            ),
            ("polls/use.py", "from polls import checks, dates\n\nprint(checks, dates.View().step(1))\n"),
        ] {
            std::fs::create_dir_all(t.join(p).parent().unwrap()).unwrap();
            std::fs::write(t.join(p), s).unwrap();
        }
        let r = analyze(&CodeIndex::build(&t).unwrap());
        std::fs::remove_dir_all(&t).unwrap();
        let got: std::collections::BTreeMap<_, _> = r.symbols.iter().map(|s| (s.name.as_str(), s.confidence)).collect();
        let want = [
            ("_get_next_month", "medium"),
            ("_unused_helper", "high"),
            ("left_over", "medium"),
            ("never_called", "medium"),
        ];
        assert_eq!(got.into_iter().collect::<Vec<_>>(), want, "{:?}", r.files);
        assert!(!r.files.iter().any(|f| f.path == "docs/conf.py" || f.path == "polls/apps.py"), "{:?}", r.files);
    }

    #[test]
    fn decorators() {
        let src = ["@router.get(", "    \"/x\",", ")", "def view():"];
        assert!(decorated(&src, 4, Lang::Python));
        let src = ["x = 1", "def helper():"];
        assert!(!decorated(&src, 2, Lang::Python));
    }
}
