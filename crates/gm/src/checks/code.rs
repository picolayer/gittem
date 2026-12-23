//! Rules about the shape of the code (`kind: code`), in ast-grep's rule format, and the rules of a
//! repository's own `sgconfig.yml`. A file is parsed once for all the rules that apply to it, and
//! only when it has the words they need.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use ast_grep_config::{
    CombinedScan, DeserializeEnv, GlobalRules, RuleConfig, SerializableGlobalRule, Severity, from_str, from_yaml_string,
};
use ast_grep_core::AstGrep;
use ast_grep_core::tree_sitter::StrDoc;
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde_json::json;
use serde_yaml_ng::Value as Y;

use super::files::{Allow, Found, truncate};
use super::{ALLOW_MARKER, Check, Config, Kind, Spec, Violation};
use crate::ast::AgLang;
use crate::index::Lang;

pub(super) const SGCONFIG: &str = "sgconfig.yml";

/// A rule compiled for each language it covers.
pub(super) struct Code {
    pub rules: Vec<RuleConfig<AgLang>>,
    /// From `sgconfig.yml`: read by ast-grep's own ideas of which files count.
    pub sg: bool,
    /// Words a file must have for the rule to match: one of each list.
    words: Vec<Vec<String>>,
}

impl Code {
    /// The rules for the languages of this file: the scripts of an HTML page have up to three.
    fn rules<'a>(&'a self, path: &str) -> Vec<&'a RuleConfig<AgLang>> {
        // ast-grep leaves out hidden files, and doesn't read Rakefiles' extension as Ruby.
        if self.sg && (path.ends_with(".rake") || path.split('/').any(|p| p.starts_with('.'))) {
            return vec![];
        }
        let langs = langs_of(path);
        self.rules.iter().filter(|r| langs.contains(&r.language.0)).collect()
    }

    pub fn covers(&self, path: &str) -> bool {
        !self.rules(path).is_empty()
    }

    fn may_match(&self, text: &str) -> bool {
        self.words.iter().all(|any| any.iter().any(|w| text.contains(w.as_str())))
    }

    /// The name of a file its examples are read as.
    pub fn example(&self) -> String {
        let lang = self.rules.first().map(|r| r.language.0);
        format!("example.{}", lang.and_then(|l| extensions(l).first().copied()).unwrap_or("txt"))
    }
}

fn extensions(l: Lang) -> &'static [&'static str] {
    match l {
        Lang::Rust => &["rs"],
        Lang::Python => &["py", "pyi", "py3", "bzl"],
        Lang::TypeScript => &["ts", "mts", "cts"],
        Lang::Tsx => &["tsx"],
        Lang::JavaScript => &["js", "jsx", "mjs", "cjs"],
        Lang::Go => &["go"],
        Lang::CSharp => &["cs"],
        Lang::Java => &["java"],
        Lang::Kotlin => &["kt", "kts", "ktm"],
        Lang::Ruby => &["rb", "rbw", "gemspec", "rake"],
        Lang::Php => &["php"],
        Lang::C => &["c", "h"],
    }
}

fn is_page(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, e)| matches!(e, "html" | "htm" | "xhtml"))
}

fn langs_of(path: &str) -> Vec<Lang> {
    if is_page(path) {
        return vec![Lang::JavaScript, Lang::TypeScript, Lang::Tsx];
    }
    let ext = path.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map_or("", |x| x.1);
    Lang::ALL.into_iter().filter(|l| extensions(*l).contains(&ext)).collect()
}

/// The page's scripts in this language, everything else blank, so lines and columns stay true.
fn scripts(page: &str, lang: Lang) -> Option<String> {
    static RE: std::sync::OnceLock<(regex::Regex, regex::Regex)> = std::sync::OnceLock::new();
    let (script, attr) = RE.get_or_init(|| {
        let re = |r: &str| regex::Regex::new(r).unwrap();
        (re(r"(?is)<!--.*?-->|<script\b([^>]*)>(.*?)</script\s*>"), re(r#"(?i)\blang\s*=\s*["']?([\w-]+)"#))
    });
    let mut out: Vec<u8> = page.bytes().map(|b| if b == b'\n' { b'\n' } else { b' ' }).collect();
    let mut any = false;
    for c in script.captures_iter(page) {
        let (Some(attrs), Some(code)) = (c.get(1), c.get(2)) else { continue };
        let said = attr.captures(attrs.as_str()).map_or("js", |a| a.get(1).unwrap().as_str());
        if Lang::from_name(said) == Some(lang) && !code.is_empty() {
            out[code.range()].copy_from_slice(code.as_str().as_bytes());
            any = true;
        }
    }
    any.then(|| String::from_utf8(out).ok()).flatten()
}

/// The words a rule can't match without, as far as its form says: each list needs one of its
/// words. What isn't understood asks for nothing.
fn words(rule: &Y) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let Some(m) = rule.as_mapping() else { return out };
    for (k, v) in m {
        match (k.as_str().unwrap_or(""), v) {
            ("pattern", Y::String(p)) => out.extend(crate::ast::words(p).into_iter().map(|w| vec![w])),
            ("has" | "inside" | "follows" | "precedes", v) => out.extend(words(v)),
            ("all", Y::Sequence(of)) => out.extend(of.iter().flat_map(words)),
            ("any", Y::Sequence(of)) => {
                // The longest word of each way it can match.
                let each: Option<Vec<String>> = of
                    .iter()
                    .map(|r| words(r).into_iter().filter(|w| w.len() == 1).flatten().max_by_key(String::len))
                    .collect();
                out.extend(each.filter(|e| !e.is_empty()));
            }
            _ => {}
        }
    }
    out
}

/// An error and what caused it, in one line.
fn chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string().trim_end_matches('.').to_string();
    let mut at = e.source();
    while let Some(s) = at {
        out = format!("{out}: {}", s.to_string().trim_end_matches('.'));
        at = s.source();
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The parts of a `kind: code` check that are ast-grep's.
pub(super) struct Raw {
    pub id: String,
    pub message: Option<String>,
    pub languages: Vec<String>,
    /// `rule`, `constraints`, `utils`, `transform`.
    pub parts: Vec<(&'static str, Y)>,
}

/// Compile a check's rule for its languages. TypeScript takes in .tsx files, and a rule may be
/// valid in only one of the two (JSX isn't in .ts files).
pub(super) fn compile(raw: Raw) -> Result<Code, (&'static str, String)> {
    let rule = raw.parts.iter().find(|(k, _)| *k == "rule").map(|(_, v)| v);
    let Some(rule) = rule else { return Err(("rule", "needs `rule`: an ast-grep rule".into())) };
    if raw.languages.is_empty() {
        return Err(("language", "needs `language`, such as python or typescript".into()));
    }
    let one = |lang: Lang| {
        let mut m = serde_yaml_ng::Mapping::new();
        m.insert("id".into(), raw.id.clone().into());
        m.insert("language".into(), lang.name().into());
        m.insert("message".into(), raw.message.clone().unwrap_or_default().into());
        raw.parts.iter().for_each(|(k, v)| {
            m.insert((*k).into(), v.clone());
        });
        let text = serde_yaml_ng::to_string(&m).map_err(|e| e.to_string())?;
        from_yaml_string::<AgLang>(&text, &GlobalRules::default())
            .map_err(|e| format!("in {}: {}", lang.name(), chain(&e)))
    };
    let mut rules: Vec<RuleConfig<AgLang>> = Vec::new();
    for name in &raw.languages {
        let Some(lang) = Lang::from_name(name) else {
            let known = Lang::ALL.map(Lang::name).join(", ");
            return Err(("language", format!("`{name}` isn't a language gittem reads ({known})")));
        };
        let mut compiled = one(lang);
        if lang == Lang::TypeScript {
            compiled = match (compiled, one(Lang::Tsx)) {
                (Ok(a), Ok(b)) => Ok(a.into_iter().chain(b).collect()),
                (Err(_), Ok(b)) => Ok(b),
                (a, Err(_)) => a,
            };
        }
        for r in compiled.map_err(|e| ("rule", e))? {
            if !rules.iter().any(|x| x.language == r.language) {
                rules.push(r);
            }
        }
    }
    Ok(Code { rules, sg: false, words: words(rule) })
}

/// Run every code rule that covers a file on it, parsing it once: what each found, by its place in
/// `checks`.
pub(super) fn scan(checks: &[(usize, &Check)], path: &str, text: &str, ids: &HashSet<&str>) -> Vec<(usize, Found)> {
    let of: Vec<(usize, &Check, &Code, Vec<&RuleConfig<AgLang>>)> = checks
        .iter()
        .filter_map(|(i, c)| match &c.spec {
            Spec::Code(code) => Some((*i, *c, code, code.rules(path))).filter(|x| !x.3.is_empty()),
            _ => None,
        })
        .collect();
    let lines: Vec<&str> = text.lines().collect();
    let may: Vec<_> = of.iter().filter(|(_, _, c, _)| c.may_match(text)).collect();
    let mut hits: BTreeMap<usize, Vec<(usize, String, String)>> = BTreeMap::new();
    for lang in langs_of(path) {
        let run: Vec<(usize, &RuleConfig<AgLang>)> =
            may.iter().flat_map(|x| x.3.iter().map(|r| (x.0, *r))).filter(|(_, r)| r.language.0 == lang).collect();
        if run.is_empty() {
            continue;
        }
        let of_page = if is_page(path) { scripts(text, lang) } else { Some(text.to_string()) };
        let Some(Ok(root)) = of_page.map(|t| AstGrep::<StrDoc<AgLang>>::try_new(&t, AgLang(lang))) else { continue };
        let scan = CombinedScan::new(run.iter().map(|x| x.1).collect());
        for (rule, nodes) in scan.scan(&root, false).matches {
            let Some((i, _)) = run.iter().find(|x| std::ptr::eq(x.1, rule)) else { continue };
            for n in nodes {
                hits.entry(*i).or_default().push((n.start_pos().line(), rule.get_message(&n), n.text().to_string()));
            }
        }
    }
    of.iter()
        .map(|(i, c, _, _)| {
            let mut allow = Allow::new(&lines, ids, &c.id);
            let mut violations = Vec::new();
            let mut hits = hits.remove(i).unwrap_or_default();
            hits.sort();
            for (line, message, code) in hits {
                if allow.at(line) {
                    continue;
                }
                violations.push(Violation {
                    path: path.to_string(),
                    line: Some(line + 1),
                    excerpt: lines.get(line).map(|l| truncate(l, 200)),
                    message: if message.trim().is_empty() {
                        format!("`{}` is not allowed here", truncate(code.lines().next().unwrap_or(""), 60))
                    } else {
                        message
                    },
                });
            }
            let idle = if text.contains(ALLOW_MARKER) { allow.idle() } else { vec![] };
            (*i, Found { violations, idle })
        })
        .collect()
}

/// [`scan`] over many files, on all cores, each read by `text` when it's its turn: by check, what
/// it found in each file it covers.
pub(super) fn scan_all(
    checks: &[Check],
    files: &[&str],
    text: impl Fn(&str) -> Option<String> + Sync,
    ids: &HashSet<&str>,
) -> BTreeMap<usize, Vec<(String, Found)>> {
    let code: Vec<(usize, &Check)> =
        checks.iter().enumerate().filter(|(_, c)| c.enabled && matches!(c.spec, Spec::Code(_))).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(files.len().div_ceil(8).max(1));
    let one = || {
        let mut out = Vec::new();
        while let Some(path) = files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            let Some(text) = text(path) else { continue };
            let of: Vec<(usize, &Check)> = code.iter().filter(|(_, c)| c.applies_to(path)).copied().collect();
            out.extend(scan(&of, path, &text, ids).into_iter().map(|(i, f)| (i, path.to_string(), f)));
        }
        out
    };
    let mut out: BTreeMap<usize, Vec<(String, Found)>> = BTreeMap::new();
    std::thread::scope(|s| {
        let hs: Vec<_> = (0..threads).map(|_| s.spawn(one)).collect();
        for (i, path, f) in hs.into_iter().flat_map(|h| h.join().unwrap_or_default()) {
            out.entry(i).or_default().push((path, f));
        }
    });
    out.values_mut().for_each(|v| v.sort_by(|a, b| a.0.cmp(&b.0)));
    out
}

// ---------------------------------------------------------------------------------------------
// sgconfig.yml

/// A rule's `files:` or `ignores:`, matched as ast-grep does: `*` crosses folders. Each is a glob,
/// or `{ glob, caseInsensitive }`.
fn globs(of: Option<&Y>) -> Result<Option<(GlobSet, Vec<String>)>, String> {
    let Some(of) = of.and_then(Y::as_sequence) else { return Ok(None) };
    let mut b = GlobSetBuilder::new();
    let mut names = Vec::new();
    for g in of {
        let ci = g.get("caseInsensitive").and_then(Y::as_bool).unwrap_or(false);
        let Some(g) = g.as_str().or_else(|| g.get("glob")?.as_str()) else { continue };
        b.add(GlobBuilder::new(g).case_insensitive(ci).build().map_err(|e| e.to_string())?);
        names.push(g.to_string());
    }
    Ok(Some((b.build().map_err(|e| e.to_string())?, names)))
}

fn yaml_files(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out: Vec<_> = ignore::WalkBuilder::new(dir)
        .standard_filters(false)
        .build()
        .flatten()
        .map(|e| e.into_path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "yml" || e == "yaml"))
        .collect();
    out.sort();
    out
}

/// Add the rules of the repository's `sgconfig.yml`, each as a check of its own.
pub(super) fn add_sgconfig(root: &Path, cfg: &mut Config) {
    let Ok(text) = std::fs::read_to_string(root.join(SGCONFIG)) else { return };
    // What can't be read is a note, not a mistake in the checks: ast-grep may well read it, with
    // its own grammars.
    let skip = |notes: &mut Vec<String>, file: &str, why: String| notes.push(format!("{file}: not run here: {why}"));
    let doc: Y = match serde_yaml_ng::from_str(&text) {
        Ok(d) => d,
        Err(e) => return skip(&mut cfg.notes, SGCONFIG, e.to_string()),
    };
    let dirs = |k: &str| -> Vec<String> {
        doc.get(k).and_then(Y::as_sequence).into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect()
    };
    for k in ["customLanguages", "languageGlobs", "languageInjections"] {
        if doc.get(k).is_some() {
            cfg.notes.push(format!(
                "{SGCONFIG}: `{k}` isn't read here, so rules that need it find less than `ast-grep scan`"
            ));
        }
    }
    let rel = |p: &Path| p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/");
    let mut utils: Vec<SerializableGlobalRule<AgLang>> = Vec::new();
    for f in dirs("utilDirs").iter().flat_map(|d| yaml_files(&root.join(d))) {
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        match from_str(&text) {
            Ok(u) => utils.push(u),
            Err(e) => skip(&mut cfg.notes, &rel(&f), chain(&e)),
        }
    }
    let globals = match DeserializeEnv::parse_global_utils(utils) {
        Ok(g) => g,
        Err(e) => {
            skip(&mut cfg.notes, SGCONFIG, format!("its utilDirs: {}", chain(&e)));
            GlobalRules::default()
        }
    };
    let mut other: BTreeSet<String> = BTreeSet::new();
    for f in dirs("ruleDirs").iter().flat_map(|d| yaml_files(&root.join(d))) {
        let (file, text) = (rel(&f), std::fs::read_to_string(&f).unwrap_or_default());
        // One rule a document: a mistake in one leaves the others.
        for part in documents(&text) {
            let raw: Y = match serde_yaml_ng::from_str(part) {
                Ok(Y::Null) => continue,
                Ok(r) => r,
                Err(e) => {
                    skip(&mut cfg.notes, &file, e.to_string());
                    continue;
                }
            };
            let lang = raw.get("language").and_then(Y::as_str).unwrap_or("");
            if !lang.is_empty() && Lang::from_name(lang).is_none() {
                other.insert(lang.to_string());
                continue;
            }
            let id = raw.get("id").and_then(Y::as_str).unwrap_or("").to_string();
            let rules = match from_yaml_string::<AgLang>(part, &globals) {
                Ok(r) => r,
                Err(e) => {
                    skip(&mut cfg.notes, &file, format!("`{id}`: {}", chain(&e)));
                    continue;
                }
            };
            for rule in rules {
                if cfg.checks.iter().any(|c| c.id == rule.id) {
                    skip(&mut cfg.notes, &file, format!("another rule is called `{}` too", rule.id));
                    continue;
                }
                match check_of(rule, &raw, &file) {
                    Ok(c) => cfg.checks.push(c),
                    Err(e) => skip(&mut cfg.notes, &file, e),
                }
            }
        }
    }
    if !other.is_empty() {
        let of: Vec<String> = other.into_iter().collect();
        cfg.notes.push(format!(
            "{SGCONFIG}: rules for {} aren't run here: gittem doesn't read those languages",
            of.join(", ")
        ));
    }
    cfg.found = true;
}

/// The documents of a YAML file, split at `---` lines.
fn documents(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut from, mut at) = (0, 0);
    for l in text.split_inclusive('\n') {
        if l.trim_end() == "---" {
            out.push(&text[from..at]);
            from = at + l.len();
        }
        at += l.len();
    }
    out.push(&text[from..]);
    out
}

fn check_of(rule: RuleConfig<AgLang>, raw: &Y, file: &str) -> Result<Check, String> {
    let script = matches!(rule.language.0, Lang::JavaScript | Lang::TypeScript | Lang::Tsx);
    let pages: &[&str] = if script { &["html", "htm", "xhtml"] } else { &[] };
    let exts: Vec<String> = extensions(rule.language.0).iter().chain(pages).map(|e| format!("**/*.{e}")).collect();
    let by_language = super::parse::glob_set(&exts)?;
    let (include, paths) = globs(raw.get("files"))?.unwrap_or((by_language, exts));
    let (exclude, except) = globs(raw.get("ignores"))?.unwrap_or_default();
    let said = |s: &str| (!s.trim().is_empty()).then(|| s.lines().next().unwrap_or("").to_string());
    let words = raw.get("rule").map(words).unwrap_or_default();
    Ok(Check {
        id: rule.id.clone(),
        description: said(&rule.message)
            .or_else(|| said(rule.note.as_deref().unwrap_or("")))
            .unwrap_or_else(|| rule.id.clone()),
        kind: Kind::Code,
        severity: if rule.severity == Severity::Error { "error" } else { "warn" }.into(),
        paths,
        except,
        source: Some(file.to_string()),
        message: None,
        enabled: rule.severity != Severity::Off,
        line: None,
        params: json!({ "language": rule.language.0.name(), "from": SGCONFIG }),
        valid: vec![],
        invalid: vec![],
        include,
        exclude,
        spec: Spec::Code(Code { rules: vec![rule], sg: true, words }),
    })
}
