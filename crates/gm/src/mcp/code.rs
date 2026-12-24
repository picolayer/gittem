//! Code tools that answer from syntax trees: explore, read_symbol, ast_search and file_outline.
//!
//! The hub's index (always warm) says where things are. The code itself comes from the agent's
//! own checkout when the file is there, parsed here with tree-sitter (a few ms per file), so an
//! agent in a worktree, or one that just edited the file, gets the code as it is on its disk.

use serde_json::{Value, json};

use super::checkout::{local_root, may_read, my_changed_paths};
use super::{Client, proj, urlencode};

/// A file of the agent's checkout, parsed: (content, symbols, names, occurrences).
pub(super) fn local_parse(path: &str) -> Option<(String, crate::index::FileParse)> {
    let full = local_root()?.join(path);
    let lang = crate::index::Lang::from_path(&full)?;
    let content = std::fs::read_to_string(&full).ok().filter(|_| may_read(&full))?;
    let p = crate::index::parse_source(lang, path, &content)?;
    Some((content, p))
}

/// `Container.name`, `Container::name` or `name` → (container, name).
pub(super) fn split_qualified(q: &str) -> (Option<String>, String) {
    let q = q.trim().trim_end_matches("()");
    for sep in ["::", ".", "#"] {
        if let Some((c, n)) = q.rsplit_once(sep)
            && !c.is_empty()
            && !n.is_empty()
        {
            return (Some(c.rsplit(['.', ':']).next().unwrap_or(c).to_string()), n.to_string());
        }
    }
    (None, q.to_string())
}

/// Definitions matching `id`, or `name` (optionally `Container.name`) and `path`.
pub(super) async fn find_defs(c: &Client, args: &Value) -> anyhow::Result<Vec<Value>> {
    let s = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if !s("id").is_empty() {
        let d = c.get(&format!("/code/symbols/{}{}", urlencode(&s("id")), proj(args, true))).await?;
        return Ok(vec![d["symbol"].clone()]);
    }
    let raw = s("name");
    anyhow::ensure!(
        !raw.is_empty(),
        "pass `name` (a function, method, class…; `Class.method` works) or an `id` from search_symbols"
    );
    let (container, name) = split_qualified(&raw);
    let found = c.get(&format!("/code/symbols?q={}&limit=500{}", urlencode(&name), proj(args, false))).await?;
    let path = s("path");
    let defs: Vec<Value> = found
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|x| x["name"].as_str() == Some(name.as_str()))
        .filter(|x| container.as_deref().is_none_or(|cn| x["container"].as_str() == Some(cn)))
        .filter(|x| path.is_empty() || x["path"].as_str().is_some_and(|p| p.contains(path.as_str())))
        .collect();
    anyhow::ensure!(
        !defs.is_empty(),
        "no definition named `{raw}`{}; try search_symbols",
        if path.is_empty() { String::new() } else { format!(" in a path containing `{path}`") }
    );
    // A helper of the same name in tests isn't what's meant, unless only tests define it.
    let (code, tests): (Vec<Value>, Vec<Value>) =
        defs.into_iter().partition(|x| !crate::index::is_test_path(x["path"].as_str().unwrap_or("")));
    Ok(if code.is_empty() { tests } else { code })
}

pub(super) fn def_line(x: &Value) -> String {
    let mut l = format!("{}:{}", x["path"].as_str().unwrap_or(""), x["line"]);
    let head = x["sig"]
        .as_str()
        .map(String::from)
        .unwrap_or_else(|| format!("{} {}", x["kind"].as_str().unwrap_or(""), x["name"].as_str().unwrap_or("")));
    l.push_str(&format!("  {head}"));
    if x["generated"] == true {
        l.push_str("  (generated code: the index leaves it out, so this was read now; regenerate it rather than edit)");
    }
    l
}

pub(super) fn ambiguous(defs: &[Value], tool: &str) -> String {
    let mut out = format!(
        "{} definitions match; call {tool} again with `path` (part of the file path), `Container.name`, or `id`:\n",
        defs.len()
    );
    for d in defs.iter().take(25) {
        out.push_str(&format!("  {}  (id {})\n", def_line(d), d["id"].as_str().unwrap_or("")));
    }
    if defs.len() > 25 {
        out.push_str(&format!("  … {} more\n", defs.len() - 25));
    }
    out
}

/// Lines above a declaration that belong to it: doc comments, attributes, decorators.
fn leading_lines(lines: &[&str], start: usize) -> usize {
    let mut s = start;
    while s > 1 {
        let t = lines[s - 2].trim_start();
        let belongs = ["///", "//", "/*", "*", "#[", "@", "[", "#"].iter().any(|p| t.starts_with(p)) && !t.is_empty();
        if !belongs {
            break;
        }
        s -= 1;
    }
    s
}

/// One symbol's code, numbered, from the agent's checkout when it has the file.
async fn symbol_source(c: &Client, args: &Value, d: &Value, max_lines: usize) -> anyhow::Result<String> {
    let path = d["path"].as_str().unwrap_or("").to_string();
    let name = d["name"].as_str().unwrap_or("");
    let kind = d["kind"].as_str().unwrap_or("");
    let hub_line = d["line"].as_u64().unwrap_or(1) as usize;
    let mut origin = "";
    let (content, sym) = match local_parse(&path) {
        Some((content, p)) => {
            let here = p
                .syms
                .into_iter()
                .filter(|s| s.name == name && s.kind == kind && s.container.as_deref() == d["container"].as_str())
                .min_by_key(|s| s.line.abs_diff(hub_line));
            match here {
                Some(s) => (content, s),
                None => anyhow::bail!(
                    "`{name}` is no longer in {path} in your checkout (it was at line {hub_line} when the hub indexed it); search_symbols to find where it went"
                ),
            }
        }
        None => {
            origin = " (from the hub's index; not in your checkout)";
            let f = c.get(&format!("/code/file?path={}{}", urlencode(&path), proj(args, false))).await?;
            let content = f["content"].as_str().unwrap_or("").to_string();
            let s: crate::index::Symbol =
                serde_json::from_value(d.clone()).map_err(|e| anyhow::anyhow!("bad symbol: {e}"))?;
            (content, s)
        }
    };
    if d["generated"] == true {
        origin = " (generated code, which the index leaves out: change what it's generated from)";
    }
    let lines: Vec<&str> = content.lines().collect();
    let first = leading_lines(&lines, sym.line);
    let last = sym.end_line.min(lines.len());
    let mut out = format!("{path}:{}-{}  {} {}{origin}\n", sym.line, sym.end_line, sym.kind, sym.qualified());
    let n = last + 1 - first;
    if n > max_lines {
        // Too long to show whole: a type shows its members' signatures; a function its start.
        let inner: Vec<crate::index::Symbol> = local_parse(&path)
            .map(|(_, p)| p.syms)
            .unwrap_or_default()
            .into_iter()
            .filter(|s| s.line > sym.line && s.end_line <= sym.end_line)
            .collect();
        if !inner.is_empty() {
            for l in first..=sym.line {
                out.push_str(&format!("{l}\t{}\n", lines[l - 1]));
            }
            out.push_str(&format!("… {n} lines; its members:\n"));
            for s in &inner {
                out.push_str(&format!(
                    "{}-{}\t  {}\n",
                    s.line,
                    s.end_line,
                    s.sig.clone().unwrap_or_else(|| format!("{} {}", s.kind, s.name))
                ));
            }
            out.push_str(&format!("read_symbol `{}.<member>` for one of them, or pass max_lines.\n", sym.name));
            return Ok(out);
        }
        for l in first..first + max_lines {
            out.push_str(&format!("{l}\t{}\n", lines[l - 1]));
        }
        out.push_str(&format!("… {} more lines (to {last}); pass max_lines to see more\n", n - max_lines));
        return Ok(out);
    }
    for l in first..=last {
        out.push_str(&format!("{l}\t{}\n", lines[l - 1]));
    }
    Ok(out)
}

/// Files for a question from the hub's index, then the best symbols' code from the agent's
/// checkout, within the budget.
pub(super) async fn explore(c: &Client, args: &Value) -> anyhow::Result<Value> {
    let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    anyhow::ensure!(!query.is_empty(), "pass `query`: the question or issue text");
    let budget = args.get("budget").and_then(|v| v.as_u64()).unwrap_or(6000).min(60_000) as usize;
    let mut body = json!({
        "q": query,
        "limit": args.get("limit").and_then(|v| v.as_u64()).unwrap_or(8).clamp(1, 50),
        "budget": 0,
        "tests": args.get("tests").and_then(|v| v.as_bool()).unwrap_or(false),
    });
    if let Some(p) = args.get("project").and_then(|v| v.as_str()).filter(|p| !p.is_empty()) {
        body["project"] = json!(p);
    }
    let r = c.post("/code/explore", body).await?;
    let files = r["files"].as_array().cloned().unwrap_or_default();
    if files.is_empty() {
        return Ok(Value::String(
            "Nothing in the index matches these words. Try names from the code, or search_symbols.".into(),
        ));
    }
    let mut out = String::new();
    if r["confidence"]["level"] == "low" {
        out.push_str(&format!(
            "Low confidence: {}.\n\n",
            r["confidence"]["why"].as_str().unwrap_or("nothing stands out")
        ));
    }
    for (i, f) in files.iter().enumerate() {
        let path = f["path"].as_str().unwrap_or("");
        let why: Vec<&str> =
            f["why"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
        out.push_str(&format!(
            "{}. {path}{}\n",
            i + 1,
            if why.is_empty() { String::new() } else { format!("  ({})", why.join("; ")) }
        ));
        for s in f["symbols"].as_array().map(|a| a.iter().take(3).collect::<Vec<_>>()).unwrap_or_default() {
            let name = match s["container"].as_str() {
                Some(c) => format!("{c}.{}", s["name"].as_str().unwrap_or("")),
                None => s["name"].as_str().unwrap_or("").to_string(),
            };
            out.push_str(&format!(
                "   {}-{} {name}{}\n",
                s["line"],
                s["end_line"],
                s["sig"].as_str().map(|x| format!("  {x}")).unwrap_or_default()
            ));
        }
    }
    if budget == 0 {
        return Ok(Value::String(out));
    }
    // Code in rank order, two symbols per file. The one that doesn't fit is cut to what's left of
    // the budget and ends the list, so a long best match is never passed over for a short one
    // from a file further down.
    let picks: Vec<(&Value, &Value)> = files
        .iter()
        .flat_map(|f| {
            f["symbols"]
                .as_array()
                .map(|a| a.iter().take(2).map(move |s| (f, s)).collect::<Vec<_>>())
                .unwrap_or_default()
        })
        .collect();
    let mut code = String::new();
    let mut shown = 0;
    for &(f, s) in &picks {
        let d = json!({ "id": s["id"], "name": s["name"], "kind": s["kind"], "lang": "", "path": f["path"], "line": s["line"], "end_line": s["end_line"], "container": s["container"] });
        let Ok(piece) = symbol_source(c, args, &d, 60).await else {
            shown += 1;
            continue;
        };
        shown += 1;
        if code.len() + piece.len() <= budget {
            code.push_str(&piece);
            code.push('\n');
            continue;
        }
        let room = budget.saturating_sub(code.len() + 90);
        let mut cut = String::new();
        let mut lines = piece.lines();
        let mut kept = 0;
        let mut last_shown = 0;
        for l in lines.by_ref() {
            if cut.len() + l.len() + 1 > room {
                break;
            }
            last_shown = l.split('\t').next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(last_shown);
            cut.push_str(l);
            cut.push('\n');
            kept += 1;
        }
        if kept >= 6 {
            let rest = s["end_line"].as_u64().unwrap_or(0).saturating_sub(last_shown);
            let name = match s["container"].as_str() {
                Some(c) => format!("{c}.{}", s["name"].as_str().unwrap_or("")),
                None => s["name"].as_str().unwrap_or("").to_string(),
            };
            code.push_str(&cut);
            code.push_str(&format!("… {rest} more lines: read_symbol {name}\n"));
        } else {
            shown -= 1;
        }
        break;
    }
    if !code.is_empty() {
        out.push_str("\nThe best matches' code:\n\n");
        out.push_str(&code);
    }
    let left_out = picks.len() - shown;
    if left_out > 0 {
        out.push_str(&format!("\n({left_out} more of the symbols above didn't fit the budget of {budget} characters: read_symbol them by name.)\n"));
    }
    Ok(Value::String(out.trim_end().to_string()))
}

pub(super) async fn read_symbol(c: &Client, args: &Value) -> anyhow::Result<Value> {
    let max_lines = args.get("max_lines").and_then(|v| v.as_u64()).unwrap_or(300).clamp(20, 5000) as usize;
    let defs = find_defs(c, args).await?;
    if defs.len() > 3 {
        return Ok(Value::String(ambiguous(&defs, "read_symbol")));
    }
    let mut out = String::new();
    if defs.len() > 1 {
        out.push_str(&format!("{} definitions match; all are shown.\n\n", defs.len()));
    }
    for d in &defs {
        match symbol_source(c, args, d, max_lines).await {
            Ok(s) => out.push_str(&s),
            Err(e) => out.push_str(&format!("{}: {e}\n", def_line(d))),
        }
        out.push('\n');
    }
    Ok(Value::String(out.trim_end().to_string()))
}

pub(super) async fn ast_search(c: &Client, args: &Value) -> anyhow::Result<Value> {
    let s = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let pattern = s("pattern");
    anyhow::ensure!(
        !pattern.is_empty(),
        "pass a pattern: code with $VARS for any expression, like `$X.unwrap()` or `useEffect($F, [])`"
    );
    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50).clamp(1, 500) as usize;
    let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0).min(1_000_000) as usize;
    let (lang, path) = (s("lang"), s("path"));
    // Files changed in this checkout: search their current content.
    let changed: Vec<String> = my_changed_paths()
        .split(',')
        .filter(|p| !p.is_empty() && (path.is_empty() || p.starts_with(path.as_str())))
        .map(String::from)
        .collect();
    // With changed files the hub's matches are merged with this checkout's, so the page is cut
    // after the merge: ask the hub for everything up to the page's end.
    let (hub_offset, hub_limit) = if changed.is_empty() { (offset, limit) } else { (0, offset + limit) };
    let r = c
        .get(&format!(
            "/code/ast?pattern={}&lang={}&path={}&offset={hub_offset}&limit={hub_limit}{}",
            urlencode(&pattern),
            urlencode(&lang),
            urlencode(&path),
            proj(args, false)
        ))
        .await?;
    let mut res: crate::ast::AstResult = serde_json::from_value(r).map_err(|e| anyhow::anyhow!("bad answer: {e}"))?;
    if !changed.is_empty() {
        let mut langs = Vec::new();
        for l in lang.split(',').map(str::trim).filter(|l| !l.is_empty()) {
            if let Some(x) = crate::index::Lang::from_name(l) {
                langs.push(x);
                if x == crate::index::Lang::TypeScript && !lang.contains("tsx") {
                    langs.push(crate::index::Lang::Tsx);
                }
            }
        }
        let root = local_root();
        let local: Vec<(String, crate::index::Lang, String)> = changed
            .iter()
            .filter_map(|p| {
                let full = root.as_ref()?.join(p);
                if !may_read(&full) {
                    return None;
                }
                Some((p.clone(), crate::index::Lang::from_path(&full)?, std::fs::read_to_string(&full).ok()?))
            })
            .collect();
        let files: Vec<(&str, crate::index::Lang)> = local.iter().map(|(p, l, _)| (p.as_str(), *l)).collect();
        let pattern = crate::ast::compile(&pattern, &langs);
        let mine = crate::ast::search_files(&pattern, &files, |i| local[i].2.as_str(), 0, offset + limit);
        let before = res.matches.len();
        res.matches.retain(|m| !changed.contains(&m.path));
        res.total = res.total + mine.total - (before - res.matches.len());
        res.matches.extend(mine.matches);
        res.matches.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
        res.matches = res.matches.into_iter().skip(offset).take(limit).collect();
    }
    let mut out = format!(
        "`{pattern}` in {}: {} matches in {} files (parsed {} files in {} ms)",
        res.languages.join(", "),
        res.total,
        res.files_matched,
        res.files_scanned,
        res.ms
    );
    let shown = res.matches.len();
    if offset + shown < res.total {
        out.push_str(&format!(
            "; {shown} shown (from {offset}): pass offset={} for the next ones, or narrow it with `path` or `lang`",
            offset + shown
        ));
    } else if offset > 0 {
        out.push_str(&format!("; the last {shown}, from {offset}"));
    }
    // A long page is for finding where: each match's first line, as grep gives it.
    let whole = shown <= 50;
    if !whole {
        out.push_str("; each match's first line (a limit of 50 or fewer shows them whole)");
    }
    out.push('\n');
    for e in &res.not_valid_in {
        out.push_str(&format!("not valid code in {e}\n"));
    }
    if res.languages.is_empty() {
        out.push_str("The pattern isn't valid code in any indexed language. Write it as code (an expression or statement), with $NAME for any node and $$$ for any number of them.\n");
    }
    for m in &res.matches {
        let mut text = m.text.lines();
        out.push_str(&format!("{}:{}\t{}", m.path, m.line, text.next().unwrap_or("").trim()));
        if !whole {
            out.push('\n');
            continue;
        }
        for l in text {
            out.push_str(&format!("\n\t{}", l));
        }
        if !m.vars.is_empty() && m.text.lines().count() > 1 {
            let v: Vec<String> = m.vars.iter().map(|(k, v)| format!("${k}={v}")).collect();
            out.push_str(&format!("\n\t[{}]", v.join("  ")));
        }
        out.push('\n');
    }
    Ok(Value::String(out.trim_end().to_string()))
}

pub(super) async fn outline(c: &Client, args: &Value) -> anyhow::Result<Value> {
    let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("").trim().trim_start_matches("./").to_string();
    let (lines, syms, lang, origin) = match local_parse(&path) {
        Some((content, p)) => (
            content.lines().count(),
            p.syms,
            crate::index::Lang::from_path(std::path::Path::new(&path)).map(|l| l.name()).unwrap_or(""),
            "",
        ),
        None => {
            let v = c.get(&format!("/code/file?path={}{}", urlencode(&path), proj(args, false))).await?;
            let syms: Vec<crate::index::Symbol> = serde_json::from_value(v["symbols"].clone()).unwrap_or_default();
            let lang = match v["lang"].as_str() {
                Some("python") => "python",
                Some("rust") => "rust",
                Some("typescript") => "typescript",
                Some("tsx") => "tsx",
                Some("javascript") => "javascript",
                Some("go") => "go",
                Some("csharp") => "csharp",
                _ => "",
            };
            (
                v["content"].as_str().map(|c| c.lines().count()).unwrap_or(0),
                syms,
                lang,
                " (from the hub's index; not in your checkout)",
            )
        }
    };
    // One row per symbol (and per impl / receiver group), then a page of them within the budget.
    let mut rows: Vec<String> = Vec::new();
    let mut group: Option<String> = None;
    for s in &syms {
        let mut depth = syms
            .iter()
            .filter(|o| o.line <= s.line && s.end_line <= o.end_line && (o.line, o.end_line) != (s.line, s.end_line))
            .count();
        // Rust impl blocks and Go receivers aren't symbols: group their methods under a header.
        if depth == 0 && s.container.is_some() && matches!(lang, "rust" | "go") {
            let c = s.container.clone().unwrap_or_default();
            if group.as_deref() != Some(c.as_str()) {
                rows.push(if lang == "rust" { format!("impl {c}") } else { format!("methods of {c}") });
                group = Some(c);
            }
            depth = 1;
        } else if depth == 0 {
            group = None;
        }
        let head = s.sig.clone().unwrap_or_else(|| format!("{} {}", s.kind, s.name));
        let mut row = format!("{}{}-{}\t{head}", "  ".repeat(depth), s.line, s.end_line);
        if let Some(d) = &s.doc {
            row.push_str(&format!("  // {d}"));
        }
        rows.push(row);
    }
    let (offset, limit) = super::budget::paging(args, usize::MAX);
    let all = super::budget::detail(args);
    let asked = args.get("limit").is_some();
    let mut shown: Vec<&String> = Vec::new();
    let mut size = 0;
    for r in rows.iter().skip(offset).take(if all { usize::MAX } else { limit }) {
        if !all && !asked && !shown.is_empty() && size + r.len() > super::budget::BUDGET {
            break;
        }
        size += r.len() + 1;
        shown.push(r);
    }
    let mut out = format!("{path} ({lang}, {lines} lines){origin}\n");
    let next = offset + shown.len();
    if offset > 0 || next < rows.len() {
        out.push_str(&format!(
            "rows {}–{} of {}{}\n",
            offset + 1,
            next,
            rows.len(),
            if next < rows.len() {
                format!(" (pass offset={next} for the next ones, or detail: true for all)")
            } else {
                String::new()
            }
        ));
    }
    for r in shown {
        out.push_str(r);
        out.push('\n');
    }
    Ok(Value::String(out.trim_end().to_string()))
}
