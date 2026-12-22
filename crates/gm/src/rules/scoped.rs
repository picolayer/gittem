//! The repository's own agent rules that apply to one file: rule files scoped to paths by their
//! front matter (`.claude/rules/*.md` with `paths:`, `.cursor/rules/*.mdc` with `globs:`,
//! `.github/instructions/*.instructions.md` with `applyTo:`), and the `CLAUDE.md`, `AGENTS.md`
//! and `GEMINI.md` of the folders holding it. Rules every session already loads (the root's
//! instruction files, rule files without paths) aren't repeated.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

use super::parse::parse;

/// One rule file that applies to a path, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Scoped {
    /// The rule file, from the repository root.
    pub file: String,
    /// Why it applies: the globs that match, or the folder it's in.
    pub why: String,
    /// What it's about: its description, else its first heading, else its first rule.
    pub about: String,
    /// Its first rules, as written.
    pub rules: Vec<String>,
}

/// Folders of path-scoped rule files, with the extension each reads.
const SCOPED_DIRS: &[(&str, &str)] =
    &[(".claude/rules", ".md"), (".cursor/rules", ".mdc"), (".github/instructions", ".instructions.md")];

/// How many of the repository's files to count a rule's breadth on.
const SAMPLE: usize = 2000;

/// Instruction files an agent reads in the folder it works in.
const FOLDER_FILES: &[&str] = &["CLAUDE.md", "AGENTS.md", "GEMINI.md"];

/// A rule file read and its globs compiled, kept while the file is unchanged.
struct Compiled {
    globs: Vec<String>,
    set: GlobSet,
    /// The longest literal start among its globs.
    literal: usize,
    text: String,
    /// How many of the repository's files it covers, once counted.
    breadth: Option<usize>,
}

type Cache = HashMap<std::path::PathBuf, (Option<std::time::SystemTime>, Compiled)>;
static COMPILED: Mutex<Option<Cache>> = Mutex::new(None);
static FOLDERS: Mutex<Option<HashMap<std::path::PathBuf, usize>>> = Mutex::new(None);

/// The rule files that apply to `rel` (a path from the repository root), most specific first:
/// the ones that cover the fewest of the repository's files (a rule for `**/*refund*.py` before
/// one for `src/**/*.py`). `files` lists the repository's files; it is called only when a rule
/// file is new or changed. When it gives none, longest literal globs and nearest folders first.
pub fn applying_to(root: &Path, rel: &str, files: &dyn Fn() -> Vec<String>) -> Vec<Scoped> {
    matching(root, Some(rel), files)
}

/// Read and measure every rule file ahead of the first file an agent opens (at session start),
/// so that answer only matches paths.
pub fn warm(root: &Path, files: &dyn Fn() -> Vec<String>) {
    matching(root, None, files);
}

/// The rule files matching `rel`, or, with none, every rule file read, compiled and measured.
fn matching(root: &Path, rel: Option<&str>, files: &dyn Fn() -> Vec<String>) -> Vec<Scoped> {
    // Breadth only orders the rules, so an even sample of the files is enough.
    let mut sample: Option<Vec<String>> = None;
    let mut sampled = || -> Vec<String> {
        sample
            .get_or_insert_with(|| {
                let all = files();
                let step = (all.len() / SAMPLE).max(1);
                all.into_iter().step_by(step).collect()
            })
            .clone()
    };
    let mut out: Vec<(usize, Scoped)> = Vec::new();
    for (dir, ext) in SCOPED_DIRS {
        let mut found = Vec::new();
        collect(&root.join(dir), ext, 0, &mut found);
        found.sort();
        for f in found {
            let mtime = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
            let mut cache = COMPILED.lock().unwrap();
            let cache = cache.get_or_insert_with(HashMap::new);
            if cache.get(&f).is_none_or(|(t, _)| *t != mtime || mtime.is_none()) {
                let Ok(text) = std::fs::read_to_string(&f) else { continue };
                let globs = scope(&text);
                let (set, literal) = glob_set(&globs);
                let c = Compiled { globs, set, literal, breadth: None, text };
                cache.insert(f.clone(), (mtime, c));
            }
            let Some((_, c)) = cache.get_mut(&f) else { continue };
            if rel.is_some_and(|r| !c.set.is_match(r)) {
                continue;
            }
            let breadth = match c.breadth {
                Some(n) => n,
                None => {
                    let all = sampled();
                    let n = if all.is_empty() {
                        usize::MAX - c.literal
                    } else {
                        all.iter().filter(|p| c.set.is_match(p.as_str())).count()
                    };
                    c.breadth = Some(n);
                    n
                }
            };
            if rel.is_none() {
                continue;
            }
            let file = f.strip_prefix(root).unwrap_or(&f).to_string_lossy().replace('\\', "/");
            let shown: Vec<&str> = c.globs.iter().map(String::as_str).take(4).collect();
            let more = if c.globs.len() > 4 { format!(" and {} more", c.globs.len() - 4) } else { String::new() };
            out.push((breadth, summary(file, format!("its paths ({}{more}) match", shown.join(", ")), &c.text)));
        }
    }
    let Some(rel) = rel else { return vec![] };
    // The instruction files of the folders holding it, below the root.
    let mut dir = String::new();
    let parts: Vec<&str> = rel.split('/').collect();
    for part in parts.iter().take(parts.len().saturating_sub(1)) {
        dir = if dir.is_empty() { part.to_string() } else { format!("{dir}/{part}") };
        for name in FOLDER_FILES {
            let file = format!("{dir}/{name}");
            let Ok(text) = std::fs::read_to_string(root.join(&file)) else { continue };
            let key = root.join(&dir);
            if !named_exactly(&key, name) {
                continue;
            }
            let known = FOLDERS.lock().unwrap().as_ref().and_then(|m| m.get(&key).copied());
            let breadth = known.unwrap_or_else(|| {
                let all = sampled();
                let inside = format!("{dir}/");
                let n = if all.is_empty() {
                    usize::MAX - dir.len()
                } else {
                    all.iter().filter(|f| f.starts_with(&inside)).count()
                };
                FOLDERS.lock().unwrap().get_or_insert_with(HashMap::new).insert(key, n);
                n
            });
            out.push((breadth, summary(file, format!("it is in `{dir}/`"), &text)));
        }
    }
    out.sort_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.file.cmp(&y.file)));
    out.into_iter().map(|(_, s)| s).collect()
}

/// Whether `dir` holds a file named exactly `name`. On a file system that ignores case (macOS,
/// Windows), opening `AGENTS.md` also opens a doc named `agents.md`, which isn't a rule file.
fn named_exactly(dir: &Path, name: &str) -> bool {
    std::fs::read_dir(dir).is_ok_and(|rd| rd.flatten().any(|e| e.file_name() == name))
}

fn collect(dir: &Path, ext: &str, depth: usize, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < 4 {
                collect(&p, ext, depth + 1, out);
            }
        } else if p.to_string_lossy().ends_with(ext) && out.len() < 500 {
            out.push(p);
        }
    }
}

/// The globs a rule file's front matter scopes it to (`paths`, `globs` or `applyTo`; a list, or a
/// string of comma-separated globs). None for a rule file every session loads.
fn scope(text: &str) -> Vec<String> {
    globs(text, &["paths", "globs", "applyTo"], true)
}

/// A file's front matter, read as YAML; none when it has no front matter.
pub(crate) fn front_matter(text: &str) -> Option<Result<serde_yaml_ng::Value, String>> {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return None;
    }
    let front: Vec<&str> = lines.take_while(|l| l.trim() != "---").collect();
    Some(serde_yaml_ng::from_str(&front.join("\n")).map_err(|e| e.to_string()))
}

/// The globs in the first of `keys` a front matter sets. `lenient`: when it isn't valid YAML
/// (`globs: **/*.ts`, as Cursor writes it: a value can't start with `*`), read its lines as they are.
pub(super) fn globs(text: &str, keys: &[&str], lenient: bool) -> Vec<String> {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return vec![];
    }
    let front: Vec<&str> = lines.take_while(|l| l.trim() != "---").collect();
    let raw: Vec<String> = match serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&front.join("\n")) {
        Ok(v) => {
            if v.get("alwaysApply").and_then(|a| a.as_bool()) == Some(true) {
                return vec![];
            }
            match keys.iter().find_map(|k| v.get(*k)) {
                Some(serde_yaml_ng::Value::String(s)) => split_globs(s),
                Some(serde_yaml_ng::Value::Sequence(a)) => {
                    a.iter().filter_map(|x| x.as_str().map(String::from)).collect()
                }
                _ => vec![],
            }
        }
        Err(_) if lenient => plain_globs(&front, keys),
        Err(_) => vec![],
    };
    raw.into_iter()
        .map(|g| g.trim().trim_start_matches("./").to_string())
        .filter(|g| !g.is_empty() && g != "**" && g != "**/*")
        .collect()
}

/// Front matter read line by line: `key: value`, or `key:` and a list below it.
fn plain_globs(front: &[&str], keys: &[&str]) -> Vec<String> {
    let bare = |v: &str| v.trim().trim_matches(['"', '\'']).to_string();
    let field = |l: &str| l.split_once(':').map(|(k, v)| (k.trim().to_string(), bare(v)));
    if front.iter().filter_map(|l| field(l)).any(|(k, v)| k == "alwaysApply" && v == "true") {
        return vec![];
    }
    let at = |key: &str| front.iter().position(|l| field(l).is_some_and(|(k, _)| k == key));
    let Some(i) = keys.iter().find_map(|k| at(k)) else { return vec![] };
    let value = field(front[i]).map(|(_, v)| v).unwrap_or_default();
    if !value.is_empty() {
        return split_globs(value.trim_start_matches('[').trim_end_matches(']')).iter().map(|g| bare(g)).collect();
    }
    front[i + 1..].iter().map_while(|l| l.trim().strip_prefix("- ")).map(bare).collect()
}

/// `a/**/*.{ts,tsx},b/*.py` → `a/**/*.{ts,tsx}`, `b/*.py`: commas inside braces stay.
fn split_globs(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth) = (Vec::new(), String::new(), 0usize);
    for c in s.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    out.push(cur);
    out
}

/// The globs as one set, and the longest literal start among them. A glob without a `/` matches
/// the file's name in any folder.
fn glob_set(globs: &[String]) -> (GlobSet, usize) {
    let mut b = GlobSetBuilder::new();
    let mut literal = 0;
    for g in globs {
        let full = if g.contains('/') { g.clone() } else { format!("**/{g}") };
        if let Ok(m) = GlobBuilder::new(&full).literal_separator(true).build() {
            b.add(m);
            literal = literal.max(g.find(['*', '?', '[', '{']).unwrap_or(g.len()));
        }
    }
    (b.build().unwrap_or_else(|_| GlobSet::empty()), literal)
}

fn summary(file: String, why: String, text: &str) -> Scoped {
    let p = parse(text);
    let rules: Vec<String> = p.rules.iter().take(3).map(|r| r.text.clone()).collect();
    let about = p
        .description
        .clone()
        .or_else(|| p.headings.first().map(|h| h.text.clone()))
        .or_else(|| rules.first().cloned())
        .unwrap_or_default();
    Scoped { file, why, about, rules }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_rules_that_apply_to_a_file() {
        let d = std::env::temp_dir().join(format!("gm-scoped-{}", uuid::Uuid::new_v4()));
        let w = |p: &str, s: &str| {
            let p = d.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        w(
            ".claude/rules/billing.md",
            "---\npaths:\n  - \"services/billing/**/*.py\"\n  - \"lib/money/*.{py,pyi}\"\n---\n# Billing\n\n- Keep invoice totals in integer cents.\n- Never round money with float.\n",
        );
        w(".claude/rules/everywhere.md", "# Style\n\n- Use pnpm.\n");
        w(".claude/rules/web.md", "---\npaths: \"web/**/*.{ts,tsx},docs/web/**\"\n---\n- Use the design tokens.\n");
        w(
            ".cursor/rules/tests.mdc",
            "---\ndescription: How tests are written\nglobs: test_*.py\nalwaysApply: false\n---\n- Use fixtures.\n",
        );
        w("CLAUDE.md", "- Root rules every session loads.\n");
        w("services/AGENTS.md", "# Services\n\n- Run the service's own tests.\n");
        w("services/billing/CLAUDE.md", "- Keep handlers thin.\n");

        let repo = [
            "services/billing/invoices/test_totals.py",
            "services/billing/invoices/totals.py",
            "services/billing/api.py",
            "services/search/test_query.py",
            "services/search/query.py",
            "lib/money/round.pyi",
            "web/src/App.tsx",
        ];
        let listing = || repo.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        warm(&d, &listing);
        let got = applying_to(&d, "services/billing/invoices/test_totals.py", &listing);
        let files: Vec<&str> = got.iter().map(|s| s.file.as_str()).collect();
        // Fewest files covered first: tests (2), billing's folder (3), billing's paths (4),
        // services' folder (5).
        assert_eq!(
            files,
            [".cursor/rules/tests.mdc", "services/billing/CLAUDE.md", ".claude/rules/billing.md", "services/AGENTS.md"]
        );
        assert_eq!(got[0].about, "How tests are written");
        assert_eq!(got[2].why, "its paths (services/billing/**/*.py, lib/money/*.{py,pyi}) match");
        assert_eq!(got[2].about, "Billing");
        assert_eq!(got[2].rules[0], "Keep invoice totals in integer cents.");
        assert_eq!(got[3].why, "it is in `services/`");
        // A changed rule file is read again.
        w(".claude/rules/web.md", "---\npaths: \"web/**/*.{ts,tsx}\"\n---\n- Use the design tokens and the theme.\n");
        let web = applying_to(&d, "web/src/App.tsx", &listing);
        assert_eq!(web[0].rules, ["Use the design tokens and the theme."]);

        let files = |rel: &str| applying_to(&d, rel, &listing).into_iter().map(|s| s.file).collect::<Vec<_>>();
        assert_eq!(files("lib/money/round.pyi"), [".claude/rules/billing.md"]);
        assert!(files("lib/money/sub/round.py").is_empty(), "`*` stays in one folder");
        assert_eq!(files("web/src/App.tsx"), [".claude/rules/web.md"]);
        assert!(files("README.md").is_empty(), "the root's files and unscoped rules are loaded anyway");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn reads_globs_that_are_not_valid_yaml() {
        let g = |front: &str| scope(&format!("---\n{front}\n---\n- A rule.\n"));
        assert_eq!(g("description: TS\nglobs: **/*.ts\nalwaysApply: false"), ["**/*.ts"]);
        assert_eq!(g("globs: *.ts,web/**/*.{js,jsx}"), ["*.ts", "web/**/*.{js,jsx}"]);
        assert_eq!(g("paths:\n  - **/*.sql\n  - 'db/**'\nother: 1"), ["**/*.sql", "db/**"]);
        assert!(g("globs: **/*.ts\nalwaysApply: true").is_empty());
        assert!(globs("---\npaths: **/*.ts\n---\n", &["paths"], false).is_empty());
    }

    #[test]
    fn a_doc_named_like_a_rule_file_is_not_one() {
        let d = std::env::temp_dir().join(format!("gm-scoped-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(d.join("docs/guide")).unwrap();
        // A page about agents, which a case-insensitive file system also opens as `AGENTS.md`.
        std::fs::write(
            d.join("docs/guide/agents.md"),
            "# The agent's view

- Start the agent in its worktree.
",
        )
        .unwrap();
        let none = || Vec::new();
        assert!(applying_to(&d, "docs/guide/concepts.md", &none).is_empty());
        std::fs::write(
            d.join("docs/AGENTS.md"),
            "- Keep pages short.
",
        )
        .unwrap();
        let files: Vec<String> = applying_to(&d, "docs/guide/concepts.md", &none).into_iter().map(|s| s.file).collect();
        assert_eq!(files, ["docs/AGENTS.md"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
