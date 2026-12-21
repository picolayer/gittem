//! Edits by anchor (X17): replace a function, class or block, insert code before or after it, or
//! delete it, named by its anchor instead of by matching its text; and renames through the
//! project's language server, previewed first and applied from the preview.
//!
//! Every edit is refused when it would leave the file unparsable, or touch a generated file that
//! says not to edit it. A delete is refused while the code is still used, with the uses listed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use super::context::NotesRequest;
use super::lsp::TextEdit;
use super::state::SharedHub;
use crate::index::Lang;
use crate::notes::{Anchor, Span};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct EditRequest {
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    /// replace | insert_before | insert_after | delete | rename | apply (a rename's preview)
    pub action: String,
    #[serde(default)]
    pub anchor: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub new_name: Option<String>,
    /// For `apply`: the preview's id.
    #[serde(default)]
    pub preview: Option<String>,
}

/// A rename shown but not written: per file, the content it was computed from (by hash) and
/// the content after.
struct Preview {
    at: Instant,
    root: PathBuf,
    files: Vec<(String, String, String)>,
}

const PREVIEW_KEEP: Duration = Duration::from_secs(30 * 60);

fn previews() -> &'static Mutex<HashMap<String, Preview>> {
    static P: OnceLock<Mutex<HashMap<String, Preview>>> = OnceLock::new();
    P.get_or_init(Default::default)
}

fn digest(s: &str) -> String {
    blake3::hash(s.as_bytes()).to_hex()[..16].to_string()
}

/// Blocking (files, git, a language server): call from `spawn_blocking`.
pub fn edit(hub: &SharedHub, q: &EditRequest) -> Result<Value, String> {
    if q.action == "apply" {
        return apply(hub, q.preview.as_deref().ok_or("`preview` is required: the id a rename's preview gave")?);
    }
    let place = NotesRequest { cwd: q.cwd.clone(), project: q.project.clone(), ..Default::default() };
    let (_, root, idx) = super::context::notes_place(hub, &place)?;
    let written = q
        .anchor
        .as_deref()
        .ok_or("`anchor` is required: `path#Class.method`, or `path:LINE` for the block or function at that line")?;
    let written = Path::new(written)
        .strip_prefix(&root)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| written.to_string());
    let mut rs = crate::notes::Resolver::new(&root, &idx);
    rs.disk = true;
    let a = crate::notes::anchor_from(&mut rs, &written).map_err(|e| e.to_string())?;
    let Some(span) = rs.span(&a) else {
        return Err(format!(
            "`{}` is a {}: edits take a function, class or block (`path#Class.method`, or `path:LINE`)",
            a.render(),
            if matches!(a, Anchor::Dir(_) | Anchor::Repo) { "folder" } else { "file" }
        ));
    };
    if let Some((line, true)) = super::context::generated(&root, &span.path) {
        return Err(format!(
            "`{}` is generated and says not to edit it (\"{line}\"): change what it's generated from and run its generator",
            span.path
        ));
    }
    match q.action.as_str() {
        "rename" => rename(hub, &root, &span, q.new_name.as_deref().ok_or("`new_name` is required for rename")?),
        "replace" | "insert_before" | "insert_after" | "delete" => {
            splice(hub, &root, &idx, &span, &q.action, q.code.as_deref())
        }
        other => {
            Err(format!("action `{other}` is not one of replace, insert_before, insert_after, delete, rename, apply"))
        }
    }
}

/// `code` without its common indentation, then indented by `indent`; ends with a newline.
fn reindent(code: &str, indent: &str) -> String {
    let code = code.trim_matches('\n');
    let common =
        code.lines().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    let mut out = String::with_capacity(code.len() + 64);
    for l in code.lines() {
        if l.trim().is_empty() {
            out.push('\n');
        } else {
            out.push_str(indent);
            out.push_str(&l[common.min(l.len() - l.trim_start().len())..]);
            out.push('\n');
        }
    }
    out
}

/// Where the comments and attributes right above `start` begin (`/// docs`, `#[test]`,
/// `@decorator`, `[Fact]`): they belong to the code below them.
fn preamble_start(text: &str, start: usize, lang: Lang) -> usize {
    let mut at = start;
    while at > 0 {
        let prev = text[..at - 1].rfind('\n').map_or(0, |i| i + 1);
        let l = text[prev..at - 1].trim();
        let attached = l.starts_with("//")
            || l.starts_with("/*")
            || l.starts_with("*")
            || (lang == Lang::Rust && l.starts_with("#["))
            || (matches!(lang, Lang::Python | Lang::Ruby) && l.starts_with('#'))
            || (matches!(lang, Lang::Java | Lang::Kotlin) && l.starts_with('@'))
            || (lang == Lang::Php && l.starts_with("#["))
            || (matches!(lang, Lang::TypeScript | Lang::Tsx | Lang::JavaScript) && l.starts_with('@'))
            || (lang == Lang::CSharp && l.starts_with('[') && l.ends_with(']'));
        if l.is_empty() || !attached {
            break;
        }
        at = prev;
    }
    at
}

/// The bytes to remove to delete `start..end` (whole lines) cleanly: one of the blank-line gaps
/// around it goes too, or both at the end of the file.
fn delete_range(text: &str, start: usize, end: usize) -> (usize, usize) {
    let blank_before: usize =
        text[..start].split_inclusive('\n').rev().take_while(|l| l.trim().is_empty()).map(str::len).sum();
    let blank_after: usize = text[end..].split_inclusive('\n').take_while(|l| l.trim().is_empty()).map(str::len).sum();
    if end + blank_after >= text.len() {
        // A file that keeps something ends with that line's newline.
        ((start - blank_before).min(start), text.len())
    } else {
        (start, end + blank_after)
    }
}

fn line_of(text: &str, byte: usize) -> usize {
    text[..byte].matches('\n').count() + 1
}

fn splice(
    hub: &SharedHub,
    root: &Path,
    idx: &crate::index::CodeIndex,
    span: &Span,
    action: &str,
    code: Option<&str>,
) -> Result<Value, String> {
    let text = &span.text;
    let lang = Lang::from_path(Path::new(&span.path)).ok_or("not a language gittem parses")?;
    let what =
        if span.block { format!("the block at {}:{}", span.path, span.line) } else { format!("`{}`", span.qual) };
    let code = || code.filter(|c| !c.trim().is_empty()).ok_or(format!("`code` is required for {action}"));
    // Between a new definition and its neighbour: PEP 8's two lines at a Python module's top
    // level, one elsewhere; none inside a function.
    let gap = if span.block {
        ""
    } else if lang == Lang::Python && span.indent.is_empty() {
        "\n\n"
    } else {
        "\n"
    };
    // Its doc comment and attributes: deleted with it, and an insert goes above them. A
    // replacement that brings its own replaces them too.
    let pre = if span.block { span.start } else { preamble_start(text, span.start, lang) };
    let (new, at, written) = match action {
        "replace" => {
            let c = reindent(code()?, &span.indent);
            let first = c.trim_start();
            let own = first.starts_with("//")
                || first.starts_with("/*")
                || first.starts_with("#[")
                || first.starts_with('@')
                || first.starts_with('[')
                || (matches!(lang, Lang::Python | Lang::Ruby) && first.starts_with('#'));
            let from = if own { pre } else { span.start };
            (format!("{}{}{}", &text[..from], c, &text[span.end..]), from, c)
        }
        "insert_before" => {
            let c = reindent(code()?, &span.indent);
            (format!("{}{}{gap}{}", &text[..pre], c, &text[pre..]), pre, c)
        }
        "insert_after" => {
            let c = reindent(code()?, &span.indent);
            (format!("{}{gap}{}{}", &text[..span.end], c, &text[span.end..]), span.end + gap.len(), c)
        }
        _ => {
            if !span.block {
                let (uses, by) = uses_outside(hub, root, idx, span);
                if !uses.is_empty() {
                    let n = uses.len();
                    return Err(format!(
                        "{what} is still used in {n} place{} ({by}): {}{}. Change or remove those first; `find_references` lists them. Nothing was deleted.",
                        if n == 1 { "" } else { "s" },
                        uses.iter().take(8).cloned().collect::<Vec<_>>().join(", "),
                        if n > 8 { format!(", and {} more", n - 8) } else { String::new() }
                    ));
                }
            }
            let (a, b) = delete_range(text, pre, span.end);
            (format!("{}{}", &text[..a], &text[b..]), a, String::new())
        }
    };
    if let (None, Some((line, near))) = (crate::notes::syntax_error(lang, text), crate::notes::syntax_error(lang, &new))
    {
        return Err(format!(
            "The edit would leave `{}` unparsable at line {line}{}. Nothing was written.",
            span.path,
            if near.is_empty() { String::new() } else { format!(": `{near}`") }
        ));
    }
    std::fs::write(root.join(&span.path), &new).map_err(|e| format!("{}: {e}", span.path))?;
    super::lsp::files_changed(hub, &[root.join(&span.path)]);
    let first = line_of(&new, at.min(new.len()));
    let last = first + written.matches('\n').count().saturating_sub(1);
    let mut warnings = Vec::new();
    if action == "replace" && !span.block {
        let still = crate::index::parse_source(lang, &span.path, &new)
            .map(|p| p.syms.iter().any(|s| s.name == span.name))
            .unwrap_or(true);
        if !still {
            warnings.push(format!("the new code doesn't define `{}`: code that uses it still calls it by that name (rename moves every use)", span.name));
        }
    }
    let verb = match action {
        "replace" => "Replaced",
        "insert_before" => "Inserted before",
        "insert_after" => "Inserted after",
        _ => "Deleted",
    };
    let excerpt: String = if written.is_empty() {
        String::new()
    } else {
        new.lines()
            .enumerate()
            .skip(first - 1)
            .take((last - first + 1).min(30))
            .map(|(i, l)| format!("{:>5}  {l}\n", i + 1))
            .collect()
    };
    let summary = if action == "delete" {
        format!("{verb} {what} ({}:{}–{}).", span.path, span.line, span.end_line)
    } else {
        format!("{verb} {what}: {}:{first}–{last} now reads:", span.path)
    };
    Ok(json!({
        "path": span.path,
        "action": action,
        "lines": if written.is_empty() { Value::Null } else { json!([first, last]) },
        "warnings": warnings,
        "text": format!("{summary}\n{excerpt}{}", warnings.iter().map(|w| format!("Note: {w}.\n")).collect::<String>()).trim_end().to_string(),
    }))
}

/// Where a symbol is used outside its own code, and how that was found: from the language
/// server when one answers, else by its name in the files that import its file.
fn uses_outside(hub: &SharedHub, root: &Path, idx: &crate::index::CodeIndex, span: &Span) -> (Vec<String>, String) {
    let inside = |p: &str, l: usize| p == span.path && l >= span.line && l <= span.end_line;
    let a = super::lsp::references(hub, root, &span.path, span.def_line, &span.name, Duration::from_secs(5));
    if a.status == "ok" {
        let by = format!("found by {}", a.server.as_deref().unwrap_or("the language server"));
        return (
            a.refs.iter().filter(|r| !inside(&r.path, r.line)).map(|r| format!("{}:{}", r.path, r.line)).collect(),
            by,
        );
    }
    let container = span.qual.rsplit_once('.').map(|(c, _)| c.rsplit('.').next().unwrap_or(c));
    let Some(i) =
        idx.symbol_at(&span.path, &span.name, container).or_else(|| idx.symbol_at(&span.path, &span.name, None))
    else {
        return (Vec::new(), String::new());
    };
    let (refs, _, _) = idx.references(i, 500, false);
    let by = format!(
        "by its name in files that import `{}`; no language server answered, so some may be another `{}`",
        span.path, span.name
    );
    (refs.iter().filter(|r| !inside(&r.path, r.line)).map(|r| format!("{}:{}", r.path, r.line)).collect(), by)
}

/// `text` with the edits applied (1-based lines, UTF-16 columns), or why they don't fit.
pub fn apply_edits(text: &str, edits: &[TextEdit]) -> Result<String, String> {
    let starts: Vec<usize> = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let offset = |line: usize, col: usize| -> Result<usize, String> {
        let s = *starts.get(line.checked_sub(1).ok_or("line 0")?).ok_or(format!("line {line} is past the end"))?;
        let l = &text[s..starts.get(line).copied().unwrap_or(text.len())];
        let mut units = 0;
        for (b, ch) in l.char_indices() {
            if units >= col - 1 {
                return Ok(s + b);
            }
            units += ch.len_utf16();
        }
        if units >= col - 1 { Ok(s + l.len()) } else { Err(format!("column {col} is past the end of line {line}")) }
    };
    let mut spans: Vec<(usize, usize, &str)> = edits
        .iter()
        .map(|e| Ok((offset(e.line, e.col)?, offset(e.end_line, e.end_col)?, e.text.as_str())))
        .collect::<Result<_, String>>()?;
    spans.sort_by_key(|x| std::cmp::Reverse(x.0));
    let mut out = text.to_string();
    let mut limit = usize::MAX;
    for (a, b, t) in spans {
        if b > limit || a > b {
            return Err("edits overlap".into());
        }
        out.replace_range(a..b, t);
        limit = a;
    }
    Ok(out)
}

fn valid_name(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
        && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

fn rename(hub: &SharedHub, root: &Path, span: &Span, new_name: &str) -> Result<Value, String> {
    if span.block {
        return Err("a block has no name: rename takes a function, class or method".into());
    }
    if !valid_name(new_name) {
        return Err(format!("`{new_name}` isn't a name"));
    }
    // A server that missed an edit would miss its uses: tell it about every file git sees changed
    // (the watcher does too, but a project added a moment ago may not be watched yet).
    let changed: Vec<PathBuf> = std::process::Command::new("git")
        .args(["status", "--porcelain", "-z", "--untracked-files=normal"])
        .current_dir(root)
        .output()
        .map(|o| {
            let out = String::from_utf8_lossy(&o.stdout).into_owned();
            let mut paths = Vec::new();
            let mut it = out.split('\0');
            while let Some(e) = it.next() {
                if e.len() > 3 {
                    paths.push(root.join(&e[3..]));
                    // A rename or copy is followed by its old path.
                    if (e.starts_with('R') || e.starts_with('C'))
                        && let Some(old) = it.next()
                    {
                        paths.push(root.join(old));
                    }
                }
            }
            paths.into_iter().filter(|p| Lang::from_path(p).is_some()).collect()
        })
        .unwrap_or_default();
    if !changed.is_empty() {
        super::lsp::files_changed(hub, &changed);
    }
    let r = super::lsp::rename(hub, root, &span.path, span.def_line, &span.name, new_name, Duration::from_secs(30));
    match r.status.as_str() {
        "ok" => {}
        "unsupported" => {
            return Err(format!(
                "Renaming needs the project's language server, so that every use is found and nothing else changes: {}.",
                r.detail.unwrap_or_default()
            ));
        }
        "loading" => {
            return Err(format!(
                "{} is still reading the project: ask again in a moment.",
                r.server.unwrap_or_default()
            ));
        }
        _ => {
            return Err(format!(
                "{} won't rename `{}`: {}",
                r.server.unwrap_or_else(|| "The language server".into()),
                span.qual,
                r.detail.unwrap_or_default()
            ));
        }
    }
    if r.edits.iter().all(|(_, e)| e.is_empty()) {
        return Err(format!("{} found nothing to rename", r.server.unwrap_or_default()));
    }
    let mut files = Vec::new();
    let mut shown = String::new();
    let mut total = 0;
    for (rel, es) in &r.edits {
        if let Some((line, true)) = super::context::generated(root, rel) {
            return Err(format!(
                "the rename would change `{rel}`, which is generated and says not to edit it (\"{line}\"): rename in what it's generated from"
            ));
        }
        let old = std::fs::read_to_string(root.join(rel)).map_err(|e| format!("{rel}: {e}"))?;
        let new = apply_edits(&old, es).map_err(|e| format!("{rel}: {e}"))?;
        total += es.len();
        let mut lines: Vec<usize> = es.iter().map(|e| e.line).collect();
        lines.dedup();
        shown.push_str(&format!("{rel} ({} change{}):\n", es.len(), if es.len() == 1 { "" } else { "s" }));
        let nl: Vec<&str> = new.lines().collect();
        for l in lines.iter().take(4) {
            shown.push_str(&format!("{l:>7}  {}\n", nl.get(l - 1).map(|s| s.trim()).unwrap_or("")));
        }
        if lines.len() > 4 {
            shown.push_str(&format!("         … {} more lines\n", lines.len() - 4));
        }
        files.push((rel.clone(), digest(&old), new));
    }
    let id = digest(&format!(
        "{}{}{}{:?}",
        root.display(),
        span.qual,
        new_name,
        files.iter().map(|f| (&f.0, &f.1)).collect::<Vec<_>>()
    ))[..10]
        .to_string();
    {
        let mut p = previews().lock().unwrap();
        p.retain(|_, v| v.at.elapsed() < PREVIEW_KEEP);
        p.insert(id.clone(), Preview { at: Instant::now(), root: root.to_path_buf(), files: files.clone() });
    }
    let n = files.len();
    Ok(json!({
        "action": "rename",
        "preview": id,
        "server": r.server,
        "files": files.iter().map(|f| f.0.clone()).collect::<Vec<_>>(),
        "changes": total,
        "text": format!(
            "Renaming `{}` to `{new_name}` ({}, nothing written yet) changes {total} place{} in {n} file{}:\n{shown}Apply it with action `apply` and preview `{id}`. It's refused if any of these files changes first.",
            span.qual,
            r.server.as_deref().unwrap_or("language server"),
            if total == 1 { "" } else { "s" },
            if n == 1 { "" } else { "s" },
        ).trim_end().to_string(),
    }))
}

fn apply(hub: &SharedHub, id: &str) -> Result<Value, String> {
    let p = previews()
        .lock()
        .unwrap()
        .remove(id)
        .ok_or(format!("no preview `{id}`: previews last 30 minutes and apply once; ask for the rename again"))?;
    for (rel, before, _) in &p.files {
        let now = std::fs::read_to_string(p.root.join(rel)).map_err(|e| format!("{rel}: {e}"))?;
        if digest(&now) != *before {
            return Err(format!("`{rel}` changed since the preview: nothing was written. Ask for the rename again"));
        }
    }
    for (rel, _, after) in &p.files {
        std::fs::write(p.root.join(rel), after).map_err(|e| format!("{rel}: {e}"))?;
    }
    super::lsp::files_changed(hub, &p.files.iter().map(|f| p.root.join(&f.0)).collect::<Vec<_>>());
    let n = p.files.len();
    Ok(
        json!({ "action": "apply", "files": p.files.iter().map(|f| f.0.clone()).collect::<Vec<_>>(), "text": format!("Applied the rename to {n} file{}.", if n == 1 { "" } else { "s" }) }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reindents_and_applies_edits() {
        assert_eq!(reindent("def f():\n    return 1\n", "    "), "    def f():\n        return 1\n");
        assert_eq!(reindent("\n        x = 1\n\n        y = 2\n", "  "), "  x = 1\n\n  y = 2\n");
        let t = "let héllo = 1;\nhéllo + héllo\n";
        // UTF-16 columns: `é` is one unit.
        let e = |l, c, el, ec| TextEdit { line: l, col: c, end_line: el, end_col: ec, text: "x".into() };
        assert_eq!(apply_edits(t, &[e(1, 5, 1, 10), e(2, 1, 2, 6), e(2, 9, 2, 14)]).unwrap(), "let x = 1;\nx + x\n");
        assert!(apply_edits(t, &[e(1, 5, 1, 10), e(1, 7, 1, 9)]).is_err(), "overlapping edits are refused");
        assert!(valid_name("make_pure") && valid_name("$el") && !valid_name("a-b") && !valid_name("1x"));
        // Deleting the middle function takes one gap; the last takes the gap before it.
        let t = "a = 1\n\n\ndef f():\n    pass\n\n\ndef g():\n    pass\n";
        let (s, e) = (t.find("def f").unwrap(), t.find("\n\n\ndef g").unwrap() + 1);
        let (a, b) = delete_range(t, s, e);
        assert_eq!(format!("{}{}", &t[..a], &t[b..]), "a = 1\n\n\ndef g():\n    pass\n");
        let s = t.find("def g").unwrap();
        let (a, b) = delete_range(t, s, t.len());
        assert_eq!(format!("{}{}", &t[..a], &t[b..]), "a = 1\n\n\ndef f():\n    pass\n");
        let r = "struct S;\n\n/// Adds.\n#[inline]\nfn add() {}\n";
        assert_eq!(preamble_start(r, r.find("fn add").unwrap(), Lang::Rust), r.find("/// Adds").unwrap());
    }
}
