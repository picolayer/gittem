//! Draft checks from prose rules: "use pnpm, not npm", "max 400 lines per file", "never edit
//! migrations", "no `console.log` in src", "every package has a README", "`crates/` must not
//! import from `web/`". Heuristic on purpose: a draft is shown with its YAML for a person to
//! review and paste into `.gittem/checks.yaml`, never applied on its own.

use std::sync::OnceLock;

use regex::Regex;
use serde::Serialize;

use super::{Check, CheckDef};
use crate::rules::{RuleFile, RuleRef, UnifiedRule, normalize, same_rule, similarity};

#[derive(Debug, Clone, Serialize)]
pub struct Draft {
    pub id: String,
    pub kind: &'static str,
    /// high: the rule maps one to one onto the check. medium: review the paths/pattern.
    pub confidence: &'static str,
    /// One item of the `checks:` list, ready to paste.
    pub yaml: String,
    pub explain: String,
}

struct Res {
    pkg: Regex,
    pkg_neg: Regex,
    max_lines: Regex,
    every: Regex,
    import_in: Regex,
    subject_import: Regex,
    import_from: Regex,
    import_bare: Regex,
    commit: Regex,
    span: Regex,
    neg: Regex,
}

fn res() -> &'static Res {
    static R: OnceLock<Res> = OnceLock::new();
    R.get_or_init(|| Res {
        pkg: Regex::new(r"\buse (pnpm|yarn|npm|bun)\b.*?\b(?:not|instead of|over|rather than)\b.*?\b(pnpm|yarn|npm|bun)\b").unwrap(),
        pkg_neg: Regex::new(r"\b(?:never|don't|do not|no)\s+(?:use\s+)?(npm|yarn|bun)\b").unwrap(),
        max_lines: Regex::new(r"(?:max(?:imum)?|under|at most|no more than|less than|fewer than|below|<=?|limit(?:ed)? to|exceed)\s*(?:of\s*)?(\d{2,5})\s*(?:lines|loc)\b").unwrap(),
        every: Regex::new(r"\b(?:every|each|all)\s+([\w/*.-]+?)s?\s+(?:\w+\s+)?(?:must |should |needs to |has to )?(?:have|has|contain|contains|include|includes|need|needs|ship|ships)\s+(?:an?\s+|its own\s+|their own\s+)?(\S+)").unwrap(),
        import_in: Regex::new(r"\bimport(?:s|ing)?\s+(?:anything\s+|code\s+|modules?\s+)?(?:from\s+)?(\S+)\s+(?:in|inside|within|into)\s+(\S+)").unwrap(),
        subject_import: Regex::new(r"^(?:code\s+in\s+|files\s+in\s+)?(\S+)\s+(?:must not|should not|shouldn't|never|cannot|can't|may not|does not|doesn't|do not|don't)\s+(?:ever\s+)?import(?:s)?\s+(?:anything\s+|code\s+)?(?:from\s+)?(\S+)").unwrap(),
        import_from: Regex::new(r"\bimport\s+(\S+)\s+from\s+(\S+)").unwrap(),
        import_bare: Regex::new(r"\bimport(?:ing)?\s+(?:from\s+)?(\S+)").unwrap(),
        commit: Regex::new(r"\b(?:commit|committing|check in|checking in|add|push)\s+(?:any\s+)?(\S+)").unwrap(),
        span: Regex::new(r"`([^`]+)`").unwrap(),
        neg: Regex::new(r"\b(?:never|no|not|don't|dont|do not|avoid|without|forbid|forbidden|ban|banned|must not|mustn't|shouldn't|disallow)\b").unwrap(),
    })
}

pub fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn clean(tok: &str) -> String {
    tok.trim_start_matches(['`', '"', '\'', '('])
        .trim_end_matches(['`', '"', '\'', ',', ';', ':', ')', '!', '?', '.'])
        .to_string()
}

/// A path-ish token -> glob, scoped to the rule file's directory.
fn path_glob(tok: &str, scope: &str) -> String {
    let t = clean(tok);
    let t = t.trim_start_matches("./");
    let g = if t.contains(['*', '{']) {
        if t.contains('/') || t.starts_with("**") { t.to_string() } else { format!("**/{t}") }
    } else if t.contains('.') && !t.ends_with('/') && !t.contains('/') {
        t.to_string() // a file name
    } else {
        format!("{}/**", t.trim_end_matches('/'))
    };
    scoped(&g, scope)
}

fn scoped(g: &str, scope: &str) -> String {
    if scope.is_empty() {
        g.to_string()
    } else if let Some(rest) = g.strip_prefix("**/") {
        format!("{scope}/**/{rest}")
    } else {
        format!("{scope}/{g}")
    }
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').chars().take(40).collect()
}

/// Source-file globs for a language named or implied in the rule.
fn lang_paths(t: &str, hint: &str) -> String {
    let has = |w: &str| t.contains(w) || hint.contains(w);
    if has("console.") || has("typescript") || has(".tsx") || has(".ts") || has("react") || has("javascript") {
        "**/*.{ts,tsx,js,jsx}".into()
    } else if has("unwrap") || has("println!") || has("dbg!") || has("rust") || has(".rs") || has("unsafe") {
        "**/*.rs".into()
    } else if has("python") || has(".py") || has("print(") {
        "**/*.py".into()
    } else if has(" go ") || has(".go") || has("fmt.print") {
        "**/*.go".into()
    } else {
        "**/*.{rs,ts,tsx,js,jsx,py,go}".into()
    }
}

/// Regex for a forbidden code snippet: escaped, word-bounded when it starts/ends with a word char.
fn snippet_regex(s: &str) -> String {
    let s = s.trim();
    let (body, call) = match s.strip_suffix("()") {
        Some(b) => (b, true),
        None => (s, false),
    };
    let mut r = regex::escape(body);
    if body.chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_') {
        r = format!(r"\b{r}");
    }
    if call {
        r.push_str(r"\(");
    } else if body.chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_') {
        r.push_str(r"\b");
    }
    r
}

fn looks_like_path(s: &str) -> bool {
    s.contains('/') || s.ends_with("/**")
}

fn looks_like_file(s: &str) -> bool {
    let s = s.trim();
    (s.starts_with('.') && s.len() > 1 && !s.contains(' ') && !s.contains('('))
        || (s.contains('.')
            && !s.contains(' ')
            && !s.contains('(')
            && s.rsplit('.').next().is_some_and(|e| {
                matches!(
                    e,
                    "json"
                        | "lock"
                        | "lockb"
                        | "yaml"
                        | "yml"
                        | "toml"
                        | "env"
                        | "pem"
                        | "key"
                        | "md"
                        | "sqlite"
                        | "zip"
                )
            }))
}

const LOCKFILES: &[(&str, &[&str])] = &[
    ("npm", &["package-lock.json"]),
    ("yarn", &["yarn.lock"]),
    ("pnpm", &["pnpm-lock.yaml"]),
    ("bun", &["bun.lockb", "bun.lock"]),
];

fn lockfiles(pm: &str) -> Vec<&'static str> {
    LOCKFILES.iter().find(|(p, _)| *p == pm).map(|(_, f)| f.to_vec()).unwrap_or_default()
}

/// One item of the `checks:` list.
pub fn item(id: &str, description: &str, kind: &str, body: &[(&str, String)], source: Option<&str>) -> String {
    let mut y = format!("- id: {id}\n  description: {}\n  kind: {kind}\n", q(description));
    for (k, v) in body {
        y.push_str(&format!("  {k}: {v}\n"));
    }
    if let Some(s) = source {
        y.push_str(&format!("  source: {}\n", q(s)));
    }
    y
}

fn list(items: &[String]) -> String {
    if items.len() == 1 {
        q(&items[0])
    } else {
        format!("[{}]", items.iter().map(|s| q(s)).collect::<Vec<_>>().join(", "))
    }
}

/// Draft a check for a prose rule, if it is mechanically checkable.
/// `scope` is the rule file's directory ("" at the root); `source` is `path:line`.
pub fn draft(text: &str, scope: &str, source: Option<&str>) -> Option<Draft> {
    let r = res();
    let t = text.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'");
    let spans: Vec<String> = r.span.captures_iter(text).map(|c| c[1].trim().to_string()).collect();
    let negated = r.neg.is_match(&t);
    let mk = |id: String, kind: &'static str, confidence: &'static str, body: Vec<(&str, String)>, explain: String| {
        Draft { yaml: item(&id, text.trim(), kind, &body, source), id, kind, confidence, explain }
    };

    // 1. Package manager: "use pnpm, not npm" -> no npm/yarn/bun lockfiles.
    if let Some(c) = r.pkg.captures(&t) {
        let (good, bad) = (c[1].to_string(), c[2].to_string());
        let files: Vec<String> =
            LOCKFILES.iter().filter(|(p, _)| *p != good).flat_map(|(_, f)| f.iter().map(|s| s.to_string())).collect();
        return Some(mk(
            format!("{good}-only"),
            "forbid_file",
            "high",
            vec![("paths", list(&files.iter().map(|f| scoped(f, scope)).collect::<Vec<_>>()))],
            format!("A {bad} lockfile shows up when someone (or an agent) runs {bad} instead of {good}."),
        ));
    }
    if let Some(c) = r.pkg_neg.captures(&t).filter(|_| !t.contains("script")) {
        let bad = c[1].to_string();
        let files: Vec<String> = lockfiles(&bad).into_iter().map(|f| scoped(f, scope)).collect();
        return Some(mk(
            format!("no-{bad}"),
            "forbid_file",
            "high",
            vec![("paths", list(&files))],
            format!("Using {bad} leaves its lockfile behind."),
        ));
    }

    // 2. File length: "keep files under 400 lines".
    if let Some(c) = r.max_lines.captures(&t).filter(|_| {
        !["function", "method", "line length", "characters", "chars", "columns", "pr ", "diff", "commit"]
            .iter()
            .any(|w| t.contains(w))
    }) {
        let n: usize = c[1].parse().ok()?;
        let paths = spans
            .iter()
            .find(|s| s.contains('*') || s.starts_with("*."))
            .map(|s| scoped(&path_glob(s, ""), scope))
            .unwrap_or_else(|| scoped(&lang_paths(&t, ""), scope));
        return Some(mk(
            format!("max-{n}-lines"),
            "max_lines",
            "medium",
            vec![("max", n.to_string()), ("paths", q(&paths))],
            format!("Flags files longer than {n} lines."),
        ));
    }

    // 3. Immutable paths: "never edit migrations", "migrations are immutable once merged".
    let edits = ["edit", "modify", "change", "rewrite", "touch", "alter", "immutable", "append-only", "append only"];
    if t.contains("migration")
        && edits.iter().any(|w| t.contains(w))
        && (negated || t.contains("immutable") || t.contains("append"))
    {
        let paths = spans
            .iter()
            .find(|s| looks_like_path(s))
            .map(|s| path_glob(s, scope))
            .unwrap_or_else(|| scoped("**/migrations/**", scope));
        return Some(mk(
            "immutable-migrations".into(),
            "immutable",
            "high",
            vec![("paths", q(&paths))],
            "Fails when a migration that exists on the base branch is modified or deleted; new migrations are fine."
                .into(),
        ));
    }
    if negated
        && ["edit", "modify", "touch", "change"].iter().any(|w| t.contains(&format!("{w} ")))
        && let Some(p) = spans.iter().find(|s| looks_like_path(s) || looks_like_file(s))
    {
        let g = path_glob(p, scope);
        return Some(mk(
            format!("immutable-{}", slug(p)),
            "immutable",
            "medium",
            vec![("paths", q(&g))],
            format!("Fails when {p} changes vs the base branch."),
        ));
    }

    // 4. Import boundaries.
    if t.contains("import") && negated {
        let tokens = |a: &str, b: &str| (a.to_string(), b.to_string());
        let pair = r
            .import_in
            .captures(&t)
            .map(|c| tokens(&c[1], &c[2]))
            .map(|(m, p)| (m, Some(p)))
            .or_else(|| r.subject_import.captures(&t).map(|c| (c[2].to_string(), Some(c[1].to_string()))))
            .or_else(|| r.import_from.captures(&t).map(|c| (c[2].to_string(), None)))
            .or_else(|| r.import_bare.captures(&t).map(|c| (c[1].to_string(), None)));
        if let Some((m, p)) = pair {
            // Prefer the original-case code spans when they line up.
            let pick = |tok: &str| {
                spans.iter().find(|s| s.to_lowercase() == clean(tok)).cloned().unwrap_or_else(|| clean(tok))
            };
            let module = pick(&m);
            let module = module.trim_end_matches('/').to_string();
            if !module.is_empty() && !["anything", "the", "from", "it", "them", "code"].contains(&module.as_str()) {
                let paths = p.map(|p| path_glob(&pick(&p), scope)).unwrap_or_else(|| scoped("**", scope));
                let mods = if module.contains('/')
                    && !module.contains('*')
                    && !module.starts_with('@')
                    && !module.starts_with('.')
                {
                    vec![module.clone(), format!("{module}/**")]
                } else {
                    vec![module.clone()]
                };
                return Some(mk(
                    format!("no-import-{}", slug(&module)),
                    "forbid_import",
                    "medium",
                    vec![("paths", q(&paths)), ("modules", list(&mods))],
                    format!(
                        "Flags imports of {module} (Rust use/include, TS/JS import/require, Python import, Go import). Add `aliases` if the code uses path aliases like @/."
                    ),
                ));
            }
        }
    }

    // 5. Every X has a Y: "every package has a README".
    if let Some(c) = r.every.captures(&t) {
        let subj = clean(&c[1]);
        let obj = clean(&c[2]);
        let file =
            spans.iter().find(|s| looks_like_file(s) || s.to_lowercase().starts_with("readme")).cloned().or_else(
                || match obj.as_str() {
                    o if o.starts_with("readme") => Some("README.md".into()),
                    o if o.starts_with("license") => Some("LICENSE".into()),
                    o if o.starts_with("changelog") => Some("CHANGELOG.md".into()),
                    o if o.contains('.') => Some(o.to_string()),
                    _ => None,
                },
            );
        let dirs = spans.iter().find(|s| looks_like_path(s)).map(|s| s.trim_end_matches('/').to_string()).or_else(
            || match subj.as_str() {
                "package" => Some("packages/*".into()),
                "crate" => Some("crates/*".into()),
                "app" => Some("apps/*".into()),
                "service" => Some("services/*".into()),
                "lib" | "librarie" | "library" => Some("libs/*".into()),
                "plugin" => Some("plugins/*".into()),
                _ => None,
            },
        );
        if let (Some(file), Some(dirs)) = (file, dirs) {
            return Some(mk(
                format!("{}-in-{}", slug(&file), slug(dirs.trim_end_matches("/*"))),
                "require_file",
                "medium",
                vec![("dirs", q(&scoped(&dirs, scope))), ("file", q(&file))],
                format!("Every directory matching {dirs} must contain {file}."),
            ));
        }
    }

    // 6. Files that must never be committed: "never commit .env files".
    if negated {
        if let Some(c) = r.commit.captures(&t) {
            let tok = clean(&c[1]);
            let f = spans
                .iter()
                .find(|s| looks_like_file(s))
                .cloned()
                .or_else(|| looks_like_file(&tok).then(|| tok.clone()))
                .or_else(|| (tok.starts_with("secret") || tok.starts_with("env")).then(|| ".env".to_string()));
            if let Some(f) = f {
                let mut paths = vec![scoped(&f, scope)];
                if f == ".env" {
                    paths.push(scoped(".env.*", scope));
                }
                let mut body = vec![("paths", list(&paths))];
                if f == ".env" {
                    body.push(("except", q("**/.env.example")));
                }
                return Some(mk(
                    format!("no-{}", slug(&f)),
                    "forbid_file",
                    "high",
                    body,
                    format!("Fails when {f} is in the tree (gitignored files are not checked)."),
                ));
            }
        }
        if let Some(f) = spans.iter().find(|s| looks_like_file(s) && (t.starts_with("no ") || t.contains(" no "))) {
            return Some(mk(
                format!("no-{}", slug(f)),
                "forbid_file",
                "medium",
                vec![("paths", q(&scoped(f, scope)))],
                format!("Fails when {f} is in the tree."),
            ));
        }
    }

    // 7. Forbidden code: "no `console.log` in src", "never use `unwrap()` in library code".
    if negated {
        const KNOWN: &[&str] = &[
            "console.log",
            "console.debug",
            "debugger",
            "dbg!",
            "println!",
            "todo!",
            "unimplemented!",
            ".only(",
            "@ts-ignore",
            "eslint-disable",
        ];
        let snippet = spans
            .iter()
            .find(|s| !looks_like_path(s) && !looks_like_file(s) && s.len() <= 60)
            .cloned()
            .or_else(|| KNOWN.iter().find(|k| t.contains(**k)).map(|k| k.to_string()));
        if let Some(snip) = snippet {
            let where_ = spans.iter().find(|s| looks_like_path(s)).cloned().or_else(|| {
                Regex::new(r"\b(?:in|inside|under|within)\s+(src|lib|app|apps|packages|crates|server|client|web|frontend|backend|components|pages)\b")
                    .ok()?
                    .captures(&t)
                    .map(|c| c[1].to_string())
            });
            let paths = match where_ {
                Some(w) => {
                    let base = path_glob(&w, scope);
                    let lp = lang_paths(&t, &snip.to_lowercase());
                    match lp.strip_prefix("**/") {
                        Some(ext) if base.ends_with("/**") => format!("{base}/{ext}"),
                        _ => base,
                    }
                }
                None => scoped(&lang_paths(&t, &snip.to_lowercase()), scope),
            };
            let mut body = vec![("pattern", q(&snippet_regex(&snip))), ("paths", q(&paths))];
            if t.contains("test")
                && (t.contains("outside") || t.contains("except") || t.contains("production") || t.contains("non-test"))
            {
                body.push(("except", list(&["**/*.test.*".into(), "**/*.spec.*".into(), "**/tests/**".into()])));
            }
            return Some(mk(
                format!("no-{}", slug(&snip)),
                "forbid_pattern",
                if spans.is_empty() { "medium" } else { "high" },
                body,
                format!(
                    "Flags each line containing {snip}. Mark a deliberate exception with `gittem-allow: <id>` on the line or the line above."
                ),
            ));
        }
    }

    // 8. License headers.
    if (t.contains("license header") || t.contains("spdx") || t.contains("copyright header")) && !negated {
        return Some(mk(
            "license-header".into(),
            "require_pattern",
            "medium",
            vec![
                ("pattern", q("(?i)(SPDX-License-Identifier|copyright)")),
                ("within_lines", "5".into()),
                ("paths", q(&scoped(&lang_paths(&t, ""), scope))),
            ],
            "Each source file must mention its license in the first 5 lines.".into(),
        ));
    }
    None
}

/// Check ids that enforce a prose rule: the check's `source` names the rule's file (and line),
/// or its description says the same thing.
pub fn enforced_by(checks: &[Check], norm: &str, sources: &[(&str, usize)]) -> Vec<String> {
    checks
        .iter()
        .filter(|c| {
            let by_source = c.source.as_deref().is_some_and(|s| {
                let (path, line) = match s.rsplit_once([':', '#']) {
                    Some((p, l)) => (p, l.trim_start_matches('L').parse::<usize>().ok()),
                    None => (s, None),
                };
                sources.iter().any(|(sp, sl)| {
                    (*sp == path || sp.ends_with(&format!("/{path}")) && path.contains('/'))
                        && match line {
                            Some(l) => l == *sl,
                            None => similarity(&normalize(&c.description), norm) >= 0.3,
                        }
                })
            });
            by_source || {
                let d = normalize(&c.description);
                same_rule(&d, norm) || similarity(&d, norm) >= 0.6
            }
        })
        .map(|c| c.id.clone())
        .collect()
}

/// The checks file as seen from the rules report (definitions only, nothing is run).
#[derive(Debug, Clone, Default, Serialize)]
pub struct ChecksSummary {
    pub found: bool,
    pub path: String,
    pub defs: Vec<CheckDef>,
    pub errors: usize,
    /// Prose rules (unified) backed by at least one check.
    pub enforced_rules: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct SuggestedCheck {
    pub rule: String,
    pub scope: String,
    pub sources: Vec<RuleRef>,
    #[serde(flatten)]
    pub draft: Draft,
    /// What breaks the draft today: none where it wasn't run (a check of the change, no index yet).
    pub today: Option<Today>,
}

/// What a drafted check found on the whole repository, and what that means for its severity.
#[derive(Debug, Clone, Serialize)]
pub struct Today {
    pub violations: usize,
    pub files: usize,
    pub advice: String,
}

/// Up to this many violations are fixed with the rule; more are recorded.
const A_FEW: usize = 10;

/// What so many violations today mean for turning a check on.
pub fn advice(id: &str, violations: usize) -> String {
    match violations {
        0 => "Nothing breaks it today: `severity: error` is safe.".to_string(),
        1..=A_FEW => "Few enough to fix in the same change, with `severity: error`.".to_string(),
        _ => format!("Record them with `gm check --record {id}`: only new ones fail then."),
    }
}

/// Run every draft on the whole repository, so its severity comes from evidence.
pub fn measure(root: &std::path::Path, drafts: &mut [SuggestedCheck]) {
    let yaml: String = drafts.iter().flat_map(|d| d.draft.yaml.lines()).map(|l| format!("  {l}\n")).collect();
    let cfg = super::parse(&format!("checks:\n{yaml}"));
    let r = super::run_config(root, &cfg, super::Mode::Tree, None, None);
    for d in drafts.iter_mut() {
        let Some(c) = r.checks.iter().find(|c| c.def.id == d.draft.id) else { continue };
        if !matches!(c.status.as_str(), "pass" | "fail") || c.def.kind == super::Kind::Immutable {
            continue;
        }
        // Violations are listed up to a limit; the files among those listed are enough to say.
        let files = c.violations.iter().map(|v| v.path.as_str()).collect::<std::collections::BTreeSet<_>>().len();
        let n = c.violation_count;
        d.today = Some(Today { violations: n, files, advice: advice(&d.draft.id, n) });
    }
}

/// Mark prose rules that a check enforces, and draft checks for the checkable rest.
pub fn annotate(
    root: &std::path::Path,
    files: &mut [RuleFile],
    unified: &mut [UnifiedRule],
) -> (ChecksSummary, Vec<SuggestedCheck>) {
    let cfg = super::load(root);
    for u in unified.iter_mut() {
        let srcs: Vec<(&str, usize)> = u.sources.iter().map(|s| (s.path.as_str(), s.line)).collect();
        u.enforced_by = enforced_by(&cfg.checks, &u.norm, &srcs);
    }
    for f in files.iter_mut() {
        for r in f.rules.iter_mut() {
            // Same answer as the unified rule it was merged into, else match on its own.
            let merged = unified.iter().find(|u| u.sources.iter().any(|s| s.path == f.path && s.line == r.line));
            r.enforced_by = match merged {
                Some(u) => u.enforced_by.clone(),
                None => enforced_by(&cfg.checks, &r.norm, &[(f.path.as_str(), r.line)]),
            };
        }
    }
    let mut suggestions: Vec<SuggestedCheck> = Vec::new();
    for u in unified.iter().filter(|u| u.enforced_by.is_empty()) {
        let src = u.sources.first().map(|s| format!("{}:{}", s.path, s.line));
        // The paths a rule file is limited to say when its rules hold.
        let paths = u
            .sources
            .first()
            .and_then(|s| files.iter().find(|f| f.path == s.path))
            .filter(|f| f.path_scoped)
            .and_then(|f| f.applies_to.as_deref());
        let Some(mut d) = super::together::draft(&u.text, &u.scope, paths, src.as_deref())
            .or_else(|| draft(&u.text, &u.scope, src.as_deref()))
        else {
            continue;
        };
        // Ids must be unique across the file and the other drafts.
        let base = d.id.clone();
        let mut n = 2;
        while cfg.checks.iter().any(|c| c.id == d.id) || suggestions.iter().any(|s| s.draft.id == d.id) {
            d.id = format!("{base}-{n}");
            n += 1;
        }
        if d.id != base {
            d.yaml = d.yaml.replacen(&format!("- id: {base}\n"), &format!("- id: {}\n", d.id), 1);
        }
        suggestions.push(SuggestedCheck {
            rule: u.text.clone(),
            scope: u.scope.clone(),
            sources: u.sources.clone(),
            draft: d,
            today: None,
        });
    }
    let summary = ChecksSummary {
        found: cfg.found,
        path: super::CONFIG_PATH.into(),
        defs: cfg.checks.iter().map(Check::def).collect(),
        errors: cfg.errors.len(),
        enforced_rules: unified.iter().filter(|u| !u.enforced_by.is_empty()).count(),
    };
    (summary, suggestions)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Draft {
        draft(text, "", Some("AGENTS.md:3")).unwrap_or_else(|| panic!("no draft for {text:?}"))
    }

    /// Every draft must be a valid check.
    fn valid(dr: &Draft) {
        let yaml = format!("checks:\n{}", dr.yaml.lines().map(|l| format!("  {l}\n")).collect::<String>());
        let cfg = super::super::parse(&yaml);
        assert!(cfg.errors.is_empty(), "{yaml}\n{:?}", cfg.errors);
        assert_eq!(cfg.checks.len(), 1);
    }

    #[test]
    fn drafts() {
        let cases: &[(&str, &str, &str)] = &[
            ("Use pnpm, not npm.", "forbid_file", "package-lock.json"),
            ("Always use pnpm instead of npm or yarn", "forbid_file", "yarn.lock"),
            ("Don't use npm", "forbid_file", "package-lock.json"),
            ("Keep files under 400 lines", "max_lines", "max: 400"),
            ("Max 300 lines per file in `*.tsx`", "max_lines", "'**/*.tsx'"),
            ("Never edit migrations after they are merged", "immutable", "**/migrations/**"),
            ("Migrations in `db/migrations/` are append-only", "immutable", "db/migrations/**"),
            ("Never import from `web/` in `crates/`", "forbid_import", "paths: 'crates/**'"),
            ("`crates/` must not import from `web/`.", "forbid_import", "modules: 'web'"),
            ("Don't import lodash", "forbid_import", "modules: 'lodash'"),
            ("Every package has a README", "require_file", "dirs: 'packages/*'"),
            ("Each crate must have a `README.md`", "require_file", "'crates/*'"),
            ("Never commit .env files", "forbid_file", ".env.example"),
            ("No `console.log` in `src/`", "forbid_pattern", "paths: 'src/**/*.{ts,tsx,js,jsx}'"),
            ("Never use `unwrap()` in library code", "forbid_pattern", r"\bunwrap\("),
            ("Don't leave console.log in src outside tests", "forbid_pattern", "**/*.test.*"),
            ("Every source file starts with a license header", "require_pattern", "within_lines: 5"),
        ];
        for (text, kind, needle) in cases {
            let dr = d(text);
            assert_eq!(dr.kind, *kind, "{text}: {}", dr.yaml);
            assert!(dr.yaml.contains(needle), "{text}: expected {needle} in\n{}", dr.yaml);
            assert!(dr.yaml.contains("source: 'AGENTS.md:3'"));
            valid(&dr);
        }
    }

    #[test]
    fn not_checkable() {
        for text in [
            "Write clear commit messages",
            "Prefer small functions",
            "Ask before deleting files",
            "Run the tests before you finish",
            "Keep functions under 50 lines",
        ] {
            assert!(draft(text, "", None).is_none(), "{text}: {:?}", draft(text, "", None).map(|d| d.yaml));
        }
    }

    #[test]
    fn scoped_to_rule_dir() {
        let dr = draft("No `console.log` in `src/`", "web", None).unwrap();
        assert!(dr.yaml.contains("paths: 'web/src/**/*.{ts,tsx,js,jsx}'"), "{}", dr.yaml);
        let dr = draft("Use pnpm, not npm", "web", None).unwrap();
        assert!(dr.yaml.contains("'web/package-lock.json'"), "{}", dr.yaml);
    }

    #[test]
    fn enforced_matching() {
        let cfg = super::super::parse(
            "checks:\n  - id: pnpm\n    kind: forbid_file\n    paths: package-lock.json\n    description: Use pnpm, not npm\n  - id: x\n    kind: max_lines\n    max: 3\n    description: something else entirely\n    source: AGENTS.md:9\n",
        );
        assert!(cfg.errors.is_empty(), "{:?}", cfg.errors);
        assert_eq!(enforced_by(&cfg.checks, &normalize("use pnpm not npm"), &[("CLAUDE.md", 1)]), vec!["pnpm"]);
        assert_eq!(enforced_by(&cfg.checks, &normalize("keep it short"), &[("AGENTS.md", 9)]), vec!["x"]);
        assert!(enforced_by(&cfg.checks, &normalize("keep it short"), &[("AGENTS.md", 8)]).is_empty());
    }
}
