//! Reading the checks of `gittem.toml` (or of an older `.gittem/checks.yaml`): each check parsed and compiled (globs, patterns, module
//! matchers), with errors that point at the line they are about.

use std::collections::{BTreeMap, BTreeSet};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use regex::{Regex, RegexBuilder};
use serde::Deserialize;
use serde_json::{Value, json};

use super::together::{Together, When};
use super::{Check, Config, KINDS, Kind, ModPat, ParseError, Spec};

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum StrList {
    One(String),
    Many(Vec<String>),
}

impl StrList {
    fn into_vec(self) -> Vec<String> {
        match self {
            StrList::One(s) => vec![s],
            StrList::Many(v) => v,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    version: Option<u32>,
    base: Option<String>,
    checks: Option<Vec<serde_yaml_ng::Value>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCheck {
    id: String,
    kind: String,
    description: Option<String>,
    severity: Option<String>,
    paths: Option<StrList>,
    except: Option<StrList>,
    source: Option<String>,
    message: Option<String>,
    enabled: Option<bool>,
    valid: Option<StrList>,
    invalid: Option<StrList>,
    // kind-specific
    pattern: Option<String>,
    ignore_case: Option<bool>,
    /// forbid_pattern: match code only, not comments (`//`, `/* */`, `#`, `<!-- -->` by file type).
    code_only: Option<bool>,
    within_lines: Option<usize>,
    modules: Option<StrList>,
    aliases: Option<BTreeMap<String, String>>,
    dirs: Option<StrList>,
    file: Option<StrList>,
    max: Option<usize>,
    run: Option<String>,
    /// commit_message: `conventional` (the only convention so far), the types allowed, and the
    /// longest first line.
    convention: Option<String>,
    types: Option<StrList>,
    max_header: Option<usize>,
    /// change_together: what triggers it, and what must come with it.
    when: Option<BTreeMap<String, StrList>>,
    require: Option<StrList>,
    require_section: Option<String>,
    /// code: an ast-grep rule, and the languages it is for.
    language: Option<StrList>,
    rule: Option<serde_yaml_ng::Value>,
    constraints: Option<serde_yaml_ng::Value>,
    utils: Option<serde_yaml_ng::Value>,
    transform: Option<serde_yaml_ng::Value>,
}

/// A path glob: `*` stays within a directory, `**` crosses directories, `{a,b}` alternates.
/// A pattern without `/` matches the name in any directory (like .gitignore).
fn glob_pattern(p: &str) -> String {
    let p = p.trim().trim_start_matches("./");
    if p == "**" || p.starts_with("**/") {
        return p.to_string();
    }
    // `dir/` means everything under dir.
    if let Some(d) = p.strip_suffix('/') {
        return format!("{}/**", glob_pattern(d));
    }
    if p.contains('/') { p.trim_start_matches('/').to_string() } else { format!("**/{p}") }
}

pub(super) fn glob_set(pats: &[String]) -> Result<GlobSet, String> {
    let mut b = GlobSetBuilder::new();
    for p in pats {
        let g = GlobBuilder::new(&glob_pattern(p))
            .literal_separator(true)
            .build()
            .map_err(|e| format!("bad glob `{p}`: {e}"))?;
        b.add(g);
    }
    b.build().map_err(|e| e.to_string())
}

/// Lines where each item of the top-level `checks:` list starts (1-based).
fn item_lines(text: &str) -> Vec<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let Some(start) = lines.iter().position(|l| l.trim_end() == "checks:" || l.starts_with("checks:")) else {
        return vec![];
    };
    let mut indent = None;
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate().skip(start + 1) {
        let t = l.trim_start();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let ind = l.len() - t.len();
        if ind == 0 && !t.starts_with('-') {
            break; // next top-level key
        }
        if t.starts_with("- ") || t == "-" {
            let want = *indent.get_or_insert(ind);
            if ind == want {
                out.push(i + 1);
            }
        }
    }
    out
}

/// The same for the entries of `[[checks]]` in TOML.
fn entry_lines(text: &str) -> Vec<usize> {
    text.lines().enumerate().filter(|(_, l)| l.trim_start().starts_with("[[checks]]")).map(|(i, _)| i + 1).collect()
}

/// Line of `field:` (or `field =`) within an item (lines `from..to`, 1-based, `to` exclusive).
fn field_line(text: &str, from: usize, to: usize, field: &str) -> Option<usize> {
    text.lines().enumerate().skip(from.saturating_sub(1)).take(to.saturating_sub(from)).find_map(|(i, l)| {
        let t = l.trim_start().trim_start_matches("- ").trim_start();
        t.strip_prefix(field).filter(|r| r.trim_start().starts_with([':', '='])).map(|_| i + 1)
    })
}

/// The checks of a `gittem.toml`; not `found` when it has none.
pub fn parse_toml(text: &str) -> Config {
    let mut cfg = Config::none();
    let t = match text.parse::<toml::Table>() {
        Ok(t) => t,
        Err(e) => {
            cfg.found = true;
            let line = e.span().map(|s| text[..s.start.min(text.len())].matches('\n').count() + 1);
            let message = e.message().lines().collect::<Vec<_>>().join(", ");
            cfg.errors.push(ParseError { line, column: None, check: None, message });
            return cfg;
        }
    };
    cfg.base = t.get("branches").and_then(|b| b.get("checks_base")?.as_str()).map(String::from);
    match t.get("checks") {
        None => {}
        Some(toml::Value::Array(items)) => {
            cfg.found = true;
            read(&mut cfg, text, items.iter().map(crate::config::value).collect(), &entry_lines(text));
        }
        Some(_) => {
            cfg.found = true;
            cfg.errors.push(ParseError {
                line: text.lines().position(|l| l.trim_start().starts_with("[checks")).map(|i| i + 1),
                column: None,
                check: None,
                message: "each check is an entry of a list: `[[checks]]`, with two brackets".into(),
            });
        }
    }
    cfg
}

pub fn parse(text: &str) -> Config {
    let mut cfg = Config { found: true, path: crate::config::Section::Checks.old(), ..Config::none() };
    if text.lines().all(|l| l.trim().is_empty() || l.trim_start().starts_with('#')) {
        return cfg;
    }
    let raw: RawFile = match serde_yaml_ng::from_str(text) {
        Ok(r) => r,
        Err(e) => {
            let loc = e.location();
            cfg.errors.push(ParseError {
                line: loc.as_ref().map(|l| l.line()),
                column: loc.as_ref().map(|l| l.column()),
                check: None,
                message: e.to_string(),
            });
            return cfg;
        }
    };
    if let Some(v) = raw.version.filter(|v| *v != 1) {
        cfg.errors.push(ParseError {
            line: field_line(text, 1, usize::MAX, "version"),
            column: None,
            check: None,
            message: format!("unsupported version {v} (expected 1)"),
        });
    }
    cfg.base = raw.base;
    read(&mut cfg, text, raw.checks.unwrap_or_default(), &item_lines(text));
    cfg
}

/// Reads each check into `cfg`; `starts`: the line each begins on in `text`.
fn read(cfg: &mut Config, text: &str, items: Vec<serde_yaml_ng::Value>, starts: &[usize]) {
    let mut seen = BTreeSet::new();
    for (i, item) in items.into_iter().enumerate() {
        let line = starts.get(i).copied();
        let end = starts.get(i + 1).copied().unwrap_or(usize::MAX);
        let id_hint = item.get("id").and_then(|v| v.as_str()).map(String::from);
        let at = |field: &str| line.and_then(|l| field_line(text, l, end, field)).or(line);
        let mut fail = |field: &str, message: String| {
            cfg.errors.push(ParseError { line: at(field), column: None, check: id_hint.clone(), message });
        };
        let rc: RawCheck = match serde_yaml_ng::from_value(item) {
            Ok(r) => r,
            Err(e) => {
                let msg = e.to_string();
                // "unknown field `foo`, expected ..." -> point at foo.
                let field = msg.split('`').nth(1).unwrap_or("id").to_string();
                fail(&field, format!("check #{}: {msg}", i + 1));
                continue;
            }
        };
        if rc.id.trim().is_empty() || !rc.id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            fail("id", format!("check id `{}` must be non-empty and use only letters, digits, - _ .", rc.id));
            continue;
        }
        if !seen.insert(rc.id.clone()) {
            fail("id", format!("duplicate check id `{}`", rc.id));
            continue;
        }
        let Some(kind) = Kind::parse(&rc.kind) else {
            fail("kind", format!("`{}`: unknown kind `{}` (one of: {})", rc.id, rc.kind, KINDS.join(", ")));
            continue;
        };
        let severity = rc.severity.clone().unwrap_or_else(|| "error".into());
        if !matches!(severity.as_str(), "error" | "warn") {
            fail("severity", format!("`{}`: severity must be `error` or `warn`, not `{severity}`", rc.id));
            continue;
        }
        let paths = rc.paths.clone().map(StrList::into_vec).unwrap_or_else(|| vec!["**".into()]);
        let except = rc.except.clone().map(StrList::into_vec).unwrap_or_default();
        let (include, exclude) = match (glob_set(&paths), glob_set(&except)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) => {
                fail("paths", format!("`{}`: {e}", rc.id));
                continue;
            }
            (_, Err(e)) => {
                fail("except", format!("`{}`: {e}", rc.id));
                continue;
            }
        };
        let has_examples = matches!(
            kind,
            Kind::ForbidPattern
                | Kind::RequirePattern
                | Kind::ForbidImport
                | Kind::MaxLines
                | Kind::ForbidFile
                | Kind::Code
        );
        if !has_examples
            && let Some(field) = [("valid", &rc.valid), ("invalid", &rc.invalid)].iter().find(|f| f.1.is_some())
        {
            fail(field.0, format!("`{}`: a {} check has no examples to run", rc.id, rc.kind));
            continue;
        }
        let regex = |p: &Option<String>| -> Result<Regex, String> {
            let p = p.as_deref().ok_or_else(|| format!("`{}`: {} needs `pattern`", rc.id, rc.kind))?;
            RegexBuilder::new(p)
                .case_insensitive(rc.ignore_case.unwrap_or(false))
                .multi_line(true)
                .build()
                .map_err(|e| format!("`{}`: bad pattern: {e}", rc.id))
        };
        let mut params = serde_json::Map::new();
        // The paths of a change_together rule are those that trigger it.
        let mut triggers: Vec<String> = vec![];
        let spec = match kind {
            Kind::ForbidPattern | Kind::RequirePattern => match regex(&rc.pattern) {
                Ok(re) => {
                    params.insert("pattern".into(), json!(rc.pattern));
                    if kind == Kind::ForbidPattern {
                        if rc.code_only == Some(true) {
                            params.insert("code_only".into(), json!(true));
                        }
                        Spec::ForbidPattern { re, code_only: rc.code_only.unwrap_or(false) }
                    } else {
                        if let Some(n) = rc.within_lines {
                            params.insert("within_lines".into(), json!(n));
                        }
                        Spec::RequirePattern { re, within: rc.within_lines }
                    }
                }
                Err(e) => {
                    fail("pattern", e);
                    continue;
                }
            },
            Kind::ForbidImport => {
                let mods = rc.modules.clone().map(StrList::into_vec).unwrap_or_default();
                if mods.is_empty() {
                    fail("modules", format!("`{}`: forbid_import needs `modules`", rc.id));
                    continue;
                }
                let mut modules = Vec::new();
                let mut bad = None;
                for m in &mods {
                    if m.contains(['*', '?', '[', '{']) {
                        match GlobBuilder::new(m).literal_separator(true).build() {
                            Ok(g) => modules.push(ModPat::Glob(g.compile_matcher())),
                            Err(e) => bad = Some(format!("`{}`: bad module glob `{m}`: {e}", rc.id)),
                        }
                    } else {
                        modules.push(ModPat::Prefix(m.clone()));
                    }
                }
                if let Some(e) = bad {
                    fail("modules", e);
                    continue;
                }
                params.insert("modules".into(), json!(mods));
                let aliases: Vec<(String, String)> = rc.aliases.clone().unwrap_or_default().into_iter().collect();
                if !aliases.is_empty() {
                    params.insert("aliases".into(), json!(rc.aliases));
                }
                Spec::ForbidImport { modules, aliases }
            }
            Kind::RequireFile => {
                let dirs = rc.dirs.clone().map(StrList::into_vec).unwrap_or_default();
                let files = rc.file.clone().map(StrList::into_vec).unwrap_or_default();
                if dirs.is_empty() || files.is_empty() {
                    fail(
                        if dirs.is_empty() { "dirs" } else { "file" },
                        format!("`{}`: require_file needs `dirs` and `file`", rc.id),
                    );
                    continue;
                }
                let set = match glob_set(&dirs.iter().map(|d| d.trim_end_matches('/').to_string()).collect::<Vec<_>>())
                {
                    Ok(s) => s,
                    Err(e) => {
                        fail("dirs", format!("`{}`: {e}", rc.id));
                        continue;
                    }
                };
                params.insert("dirs".into(), json!(dirs));
                params.insert("file".into(), json!(files));
                let root = dirs.iter().any(|d| matches!(d.trim(), "." | "./" | "/"));
                Spec::RequireFile { dirs: set, root, files }
            }
            Kind::ForbidFile => {
                if rc.paths.is_none() {
                    fail("paths", format!("`{}`: forbid_file needs `paths`", rc.id));
                    continue;
                }
                Spec::ForbidFile
            }
            Kind::MaxLines => match rc.max {
                Some(max) if max > 0 => {
                    params.insert("max".into(), json!(max));
                    Spec::MaxLines { max }
                }
                _ => {
                    fail("max", format!("`{}`: max_lines needs `max` (a positive number)", rc.id));
                    continue;
                }
            },
            Kind::Immutable => {
                if rc.paths.is_none() {
                    fail("paths", format!("`{}`: immutable needs `paths`", rc.id));
                    continue;
                }
                Spec::Immutable
            }
            // `Kind::parse` has no name for it.
            Kind::Generated => continue,
            Kind::Command => {
                params.insert("run".into(), json!(rc.run));
                Spec::Command
            }
            Kind::Code => {
                let languages = rc.language.clone().map(StrList::into_vec).unwrap_or_default();
                let parts = [
                    ("rule", &rc.rule),
                    ("constraints", &rc.constraints),
                    ("utils", &rc.utils),
                    ("transform", &rc.transform),
                ];
                let parts = parts.into_iter().filter_map(|(k, v)| Some((k, v.clone()?))).collect();
                params.insert("language".into(), json!(languages));
                params.insert("rule".into(), json!(rc.rule));
                let raw = super::code::Raw { id: rc.id.clone(), message: rc.message.clone(), languages, parts };
                match super::code::compile(raw) {
                    Ok(c) => Spec::Code(c),
                    Err((field, e)) => {
                        fail(field, format!("`{}`: {e}", rc.id));
                        continue;
                    }
                }
            }
            Kind::ChangeTogether => {
                let raw = rc.when.clone().unwrap_or_default();
                let mut when = Vec::new();
                let mut bad =
                    raw.is_empty().then(|| "needs `when`: { added | modified | deleted | any: paths }".into());
                for (k, globs) in raw {
                    let globs = globs.into_vec();
                    match (When::parse(&k), glob_set(&globs)) {
                        (Some(w), Ok(set)) => {
                            when.push((w, set));
                            triggers.extend(globs);
                        }
                        (None, _) => bad = Some(format!("`{k}` in `when` isn't added, modified, deleted or any")),
                        (_, Err(e)) => bad = Some(e),
                    }
                }
                if let Some(e) = bad {
                    fail("when", format!("`{}`: change_together: {e}", rc.id));
                    continue;
                }
                let require = rc.require.clone().map(StrList::into_vec).unwrap_or_default();
                let section = rc.require_section.clone().filter(|s| !s.trim().is_empty());
                if require.is_empty() && section.is_none() {
                    fail("require", format!("`{}`: change_together needs `require` or `require_section`", rc.id));
                    continue;
                }
                let plain: Vec<String> = require
                    .iter()
                    .map(|r| ["{name}", "{stem}", "{dir}"].iter().fold(r.clone(), |r, p| r.replace(p, "x")))
                    .collect();
                if let Err(e) = glob_set(&plain) {
                    fail("require", format!("`{}`: {e}", rc.id));
                    continue;
                }
                params.insert("when".into(), json!(rc.when.as_ref().map(|w| w.keys().collect::<Vec<_>>())));
                if !require.is_empty() {
                    params.insert("require".into(), json!(require));
                }
                if let Some(s) = &section {
                    params.insert("require_section".into(), json!(s));
                }
                Spec::ChangeTogether(Together { when, require, section })
            }
            Kind::ContractBreaks => Spec::ContractBreaks,
            Kind::Credentials => Spec::Credentials,
            Kind::CommitMessage => {
                let convention = rc.convention.clone().unwrap_or_else(|| "conventional".into());
                if convention != "conventional" {
                    fail(
                        "convention",
                        format!(
                            "`{}`: convention `{convention}` is not known (conventional: Conventional Commits 1.0.0)",
                            rc.id
                        ),
                    );
                    continue;
                }
                let mut rules = crate::commits::Rules::default();
                if let Some(t) = rc.types.clone() {
                    rules.types = t
                        .into_vec()
                        .into_iter()
                        .map(|t| t.trim().to_ascii_lowercase())
                        .filter(|t| !t.is_empty())
                        .collect();
                }
                if let Some(n) = rc.max_header {
                    rules.max_header = n;
                }
                params.insert("convention".into(), json!(convention));
                params.insert("types".into(), json!(rules.types));
                params.insert("max_header".into(), json!(rules.max_header));
                Spec::CommitMessage(rules)
            }
        };
        let (paths, include) = match (triggers.is_empty(), glob_set(&triggers)) {
            (false, Ok(set)) => (triggers, set),
            _ => (paths, include),
        };
        cfg.checks.push(Check {
            description: rc.description.clone().unwrap_or_else(|| rc.id.clone()),
            id: rc.id,
            kind,
            severity,
            paths,
            except,
            source: rc.source,
            message: rc.message,
            enabled: rc.enabled.unwrap_or(true),
            line,
            params: Value::Object(params),
            valid: rc.valid.map(StrList::into_vec).unwrap_or_default(),
            invalid: rc.invalid.map(StrList::into_vec).unwrap_or_default(),
            include,
            exclude,
            spec,
        });
    }
}
