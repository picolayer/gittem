//! find_references: who uses a definition, exactly from the language server when it answers,
//! else by name from the hub's index and the agent's changed files.

use serde_json::Value;

use super::checkout::{local_root, may_read, my_changed_paths};
use super::code::{ambiguous, def_line, find_defs, local_parse};
use super::{Client, proj, urlencode};

pub(super) async fn find_references(c: &Client, args: &Value) -> anyhow::Result<Value> {
    let Here { v, precise, made, defs, elsewhere } = here(c, args).await?;
    let Value::String(text) = &v else { return Ok(v) };
    let root = local_root();
    let mut text = text.trim_end().to_string();
    for e in &elsewhere {
        text.push_str(&other_names(e, root.as_deref()));
    }
    let Some(root) = root else { return Ok(Value::String(text)) };
    let name = args["name"].as_str().unwrap_or("");
    if name.is_empty() || text.contains(" definitions match; call find_references again") {
        return Ok(Value::String(text));
    }
    let bare = super::code::split_qualified(name).1;
    let mut words = by_word(&root, &bare);
    words.generated.retain(|h| !defs.iter().any(|(p, l)| *p == h.0 && l.to_string() == h.1));
    // Defined only in generated code: the index has no uses to give, so the lines naming it are
    // the answer.
    if made {
        text.push_str(&if words.plain.is_empty() {
            "\n\nNo line outside generated code names it (`git grep -w`).".to_string()
        } else {
            format!(
                "\n\nUses by name (`git grep -w`; not checked by a language server or the index):\n{}",
                listing(&words.plain, &format!("`git grep -nw {bare}`"))
            )
        });
    }
    // Uses by name in a string: `patch.object(Cls, "name")`, `getattr(x, "name")`, a registry
    // of names. Not calls, so neither the index nor a language server lists them, but a rename
    // or a removal breaks them all the same.
    if !words.strings.is_empty() {
        text.push_str(&format!(
            "\n\nNamed in strings, not calls (mocks, getattr, lists of names): a rename or removal misses these unless you change them too:\n{}",
            listing(&words.strings, &format!("`git grep -nw {bare}`, the quoted ones"))
        ));
    }
    // Templates, config and SQL: no parser reads them as uses, but they name the symbol.
    if !words.outside.is_empty() {
        let hits: Vec<Hit> =
            words.outside.iter().map(|((p, l, c), kind)| (format!("{p} ({kind})"), l.clone(), c.clone())).collect();
        text.push_str(&format!(
            "\n\nNamed outside code (templates, config, SQL): a rename or removal misses these unless you change them too:\n{}",
            listing(&hits, &format!("`git grep -nw {bare}`, in templates, config and SQL"))
        ));
    }
    if !words.docs.is_empty() {
        let files: std::collections::BTreeSet<&str> = words.docs.iter().map(|h| h.0.as_str()).collect();
        let list: Vec<&str> = files.iter().take(5).copied().collect();
        text.push_str(&format!(
            "\n\nDocs name it in {} line{} of {} file{}: {}{}",
            words.docs.len(),
            if words.docs.len() == 1 { "" } else { "s" },
            files.len(),
            if files.len() == 1 { "" } else { "s" },
            list.join(", "),
            if files.len() > 5 {
                format!(", … (`git grep -lw {bare} -- '*.md' '*.rst' '*.txt'`)")
            } else {
                String::new()
            }
        ));
    }
    // A language server reads generated code; the index doesn't.
    if !precise && !words.generated.is_empty() {
        text.push_str(&format!(
            "\n\nIn generated code, which the index leaves out (change what it's generated from, then regenerate):\n{}",
            listing(&words.generated, &format!("`git grep -nw {bare}`, in generated files"))
        ));
    }
    text.push_str("\nNot covered: other repositories, deployed clients, and names built at run time.");
    let v = Value::String(text);
    let Value::String(text) = &v else { return Ok(v) };
    // What this checkout can't show: other work in flight, and the target branch since it branched.
    let q = format!(
        "/code/elsewhere?name={}&path={}{}",
        urlencode(name),
        urlencode(&root.to_string_lossy()),
        proj(args, false)
    );
    let Ok(e) = c.get(&q).await else { return Ok(v) };
    let uses: Vec<String> = e["uses"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|u| format!("- {}: {}", u["where"].as_str().unwrap_or(""), u["at"].as_str().unwrap_or("")))
        .collect();
    if uses.is_empty() {
        return Ok(v);
    }
    Ok(Value::String(format!(
        "{}\n\nAlso used where this checkout doesn't show it, on other branches and in open pull requests (a removal or rename breaks these too):\n{}",
        text.trim_end(),
        uses.join("\n")
    )))
}

/// The uses of a symbol that don't have its name (`hub::context::elsewhere`): under the name
/// another language gives it, and by its route. What was looked for is said when nothing was found.
fn other_names(e: &Value, root: Option<&std::path::Path>) -> String {
    let lines = |uses: &Value| -> Vec<Hit> {
        let all = uses.as_array().into_iter().flatten();
        let text = |v: &Value| v.as_str().unwrap_or("").to_string();
        all.map(|u| (text(&u["path"]), u["line"].to_string(), text(&u["snippet"]))).collect()
    };
    let mut out = String::new();
    let mut found = false;
    if let Some(name) = e["spelled"]["name"].as_str() {
        let mut uses = lines(&e["spelled"]["uses"]);
        // Query documents, and the files changed here.
        if let Some(root) = root {
            let w = by_word(root, name);
            for h in w.plain.into_iter().chain(w.strings) {
                let query = h.0.ends_with(".graphql") || h.0.ends_with(".gql");
                if (query || uses.iter().any(|u| u.0 == h.0)) && !uses.iter().any(|u| u.0 == h.0 && u.1 == h.1) {
                    uses.push(h);
                }
            }
            uses.sort_by(|a, b| a.0.cmp(&b.0));
        }
        found |= !uses.is_empty();
        out.push_str(&if uses.is_empty() {
            format!(
                "\n\nAlso looked for `{name}`, the name GraphQL or JSON gives it: no code in another language has it."
            )
        } else {
            format!(
                "\n\nAs `{name}`, the name GraphQL or JSON gives it (by name, in other languages):\n{}",
                listing(&uses, &format!("`git grep -nw {name}`"))
            )
        });
    }
    for r in e["routes"].as_array().into_iter().flatten() {
        let route = r["route"].as_str().unwrap_or("");
        let path = route.split_once(' ').map_or(route, |(_, p)| p);
        let path = path.split('{').next().unwrap_or(path);
        let uses = lines(&r["uses"]);
        found |= !uses.is_empty();
        out.push_str(&if uses.is_empty() {
            format!("\n\nIt handles the route `{route}`: no other file here has `{path}` in a string.")
        } else {
            format!(
                "\n\nIt handles the route `{route}`; code with that path in a string:\n{}",
                listing(&uses, &format!("`git grep -nF '{path}'`"))
            )
        });
    }
    if let Some(d) = e["framework"].as_str().filter(|_| !found) {
        out.push_str(&format!("\n\n`{d}` may hand it to a framework, which calls it without naming it."));
    }
    out
}

/// A line of the checkout that names a symbol: path, line number, code.
type Hit = (String, String, String);

/// The lines of the checkout that name a symbol as a word, by what they are.
#[derive(Default)]
struct Words {
    /// A string literal that is the name, alone or at the end of a dotted path (`"name"`,
    /// `'Class.name'`, `"pkg.mod:Class.name"`).
    strings: Vec<Hit>,
    /// In generated code (`*.pb.go`, a `Code generated … DO NOT EDIT` header).
    generated: Vec<Hit>,
    /// In templates, config and SQL, with which of them (`{{ user.get_short_name }}`).
    outside: Vec<(Hit, &'static str)>,
    /// In docs (Markdown, reStructuredText, text).
    docs: Vec<Hit>,
    /// Everything else.
    plain: Vec<Hit>,
}

/// Every line naming `name` as a word: tracked files through `git grep` for the bare word (a
/// fixed string, so 0.1-0.5 s on 20,000 files), and the checkout's new files read directly.
/// Empty when git can't search.
fn by_word(root: &std::path::Path, name: &str) -> Words {
    let mut w = Words::default();
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$') {
        return w;
    }
    let Ok(re) = regex::Regex::new(&format!(r#"["'`]([A-Za-z0-9_$]+[.:#/])*{}["'`]"#, regex::escape(name))) else {
        return w;
    };
    // Lock files name packages, not symbols (`normalize-url` for `normalize`).
    const SKIP: [&str; 8] =
        [".lock", ".min.js", ".map", ".svg", "package-lock.json", "npm-shrinkwrap.json", "pnpm-lock.yaml", "go.sum"];
    let skip = |p: &str| SKIP.iter().any(|x| p.ends_with(x));
    let Ok(out) = crate::git::read_command(root)
        .args(["grep", "-n", "-I", "-F", "-w", "-e", name, "--"])
        .arg(".")
        .args(SKIP.iter().map(|x| format!(":!*{x}")))
        .output()
    else {
        return w;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut hits: Vec<Hit> = text
        .lines()
        .filter_map(|l| {
            let (path, rest) = l.split_once(':')?;
            let (line, code) = rest.split_once(':')?;
            Some((path.to_string(), line.to_string(), code.trim().to_string()))
        })
        .collect();
    // Files git doesn't track yet (a new test that mocks the name).
    let changed = my_changed_paths();
    let mut new: Vec<&str> = changed.split(',').filter(|p| !p.is_empty() && !p.ends_with('/') && !skip(p)).collect();
    if !new.is_empty() {
        let mut a = vec!["ls-files", "--"];
        a.extend(new.iter().copied());
        let tracked: std::collections::HashSet<String> =
            crate::git::run(root, &a).unwrap_or_default().lines().map(str::to_string).collect();
        new.retain(|p| !tracked.contains(*p));
    }
    let word = regex::Regex::new(&format!(r"(^|[^A-Za-z0-9_$]){}($|[^A-Za-z0-9_$])", regex::escape(name))).ok();
    for p in new {
        let file = root.join(p);
        if !may_read(&file) {
            continue;
        }
        let Ok(content) = std::fs::read(file) else { continue };
        if content.len() > 8 << 20 || content[..content.len().min(8000)].contains(&0) {
            continue;
        }
        for (i, l) in String::from_utf8_lossy(&content).lines().enumerate() {
            if word.as_ref().is_some_and(|r| r.is_match(l)) {
                hits.push((p.to_string(), (i + 1).to_string(), l.trim().to_string()));
            }
        }
    }
    // Generated by its name or by a header in its first lines, read once per file (the headers
    // of at most 2,000 files; past that, by name only).
    let mut made: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    // Outside code a hyphen joins words into one name (`normalize-url`, `btn-normalize`), so a
    // name next to one there is another name.
    let alone = regex::Regex::new(&format!(r"(^|[^A-Za-z0-9_$-]){}($|[^A-Za-z0-9_$-])", regex::escape(name))).ok();
    for h in hits {
        let n = made.len();
        let is_made = *made.entry(h.0.clone()).or_insert_with(|| {
            let head = if n < 2000 { head_lines(&root.join(&h.0)) } else { String::new() };
            crate::index::is_generated(&h.0, &head)
        });
        if is_made {
            w.generated.push(h);
        } else if let Some(kind) = outside_kind(&h.0) {
            if alone.as_ref().is_some_and(|r| !r.is_match(&h.2)) {
                continue;
            }
            if kind == "docs" {
                w.docs.push(h);
            } else {
                w.outside.push((h, kind));
            }
        } else if re.is_match(&h.2) {
            w.strings.push(h);
        } else {
            w.plain.push(h);
        }
    }
    w
}

/// What a file that isn't code is: a template, config, SQL or docs. None for code, and for
/// files of no kind named here.
fn outside_kind(path: &str) -> Option<&'static str> {
    let file = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let ext = file.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    Some(match ext {
        "html" | "htm" | "jinja" | "jinja2" | "j2" | "hbs" | "handlebars" | "mustache" | "njk" | "liquid" | "erb"
        | "twig" | "tmpl" | "tpl" | "gotmpl" | "ejs" | "pug" | "cshtml" | "razor" => "template",
        "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf" | "json" | "jsonc" | "json5" | "properties" | "env"
        | "xml" | "csproj" | "plist" => "config",
        "sql" => "SQL",
        "md" | "mdx" | "rst" | "txt" | "adoc" => "docs",
        _ => return None,
    })
}

/// A file's first lines, where a generated file says so.
fn head_lines(path: &std::path::Path) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; 2048];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut buf)).unwrap_or(0);
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// Lines grouped by file, tests last; at most 20, and none when a common word (`"id"`, `get`)
/// gives over 200: then a count and the command that lists them.
fn listing(hits: &[Hit], how: &str) -> String {
    let mut hits: Vec<&Hit> = hits.iter().collect();
    hits.sort_by_key(|h| crate::index::is_test_path(&h.0));
    let shown = if hits.len() > 200 { 0 } else { hits.len().min(20) };
    let mut out = String::new();
    let mut last = "";
    for (path, line, code) in &hits[..shown] {
        if path != last {
            out.push_str(&format!("{path}\n"));
            last = path;
        }
        out.push_str(&format!("    {line}\t{}\n", cut(code, 160)));
    }
    if hits.len() > shown {
        let more =
            if shown == 0 { format!("{} lines", hits.len()) } else { format!("… {} more lines", hits.len() - shown) };
        out.push_str(&format!("{more} ({how})\n"));
    }
    out.trim_end().to_string()
}

/// What `here` found: its answer, whether a language server gave it, whether the definitions
/// are all in generated code, and where they are (path, line).
struct Here {
    v: Value,
    precise: bool,
    made: bool,
    defs: Vec<(String, u64)>,
    /// Per definition, its uses under other names.
    elsewhere: Vec<Value>,
}

/// The uses this checkout and the hub's index know.
async fn here(c: &Client, args: &Value) -> anyhow::Result<Here> {
    let defs = find_defs(c, args).await?;
    let at: Vec<(String, u64)> =
        defs.iter().map(|d| (d["path"].as_str().unwrap_or("").to_string(), d["line"].as_u64().unwrap_or(0))).collect();
    let made = defs.iter().all(|d| d["generated"] == true);
    let answer = |v: String, precise: bool, elsewhere: Vec<Value>| Here {
        v: Value::String(v),
        precise,
        made,
        defs: at.clone(),
        elsewhere,
    };
    // Two definitions of one name have the same uses elsewhere: said once.
    let add = |all: &mut Vec<Value>, v: &Value| {
        if !v.is_null() && !all.contains(v) {
            all.push(v.clone());
        }
    };
    let mut elsewhere: Vec<Value> = Vec::new();
    // An interface and its implementation, overloads, a declaration and its body: their uses
    // together are the answer. Many unrelated definitions need narrowing first.
    if defs.len() > 5 {
        return Ok(answer(ambiguous(&defs, "find_references"), false, vec![]));
    }
    let d = &defs[0];
    let name = d["name"].as_str().unwrap_or("").to_string();
    let all = args.get("all").and_then(|v| v.as_bool()).unwrap_or(false);
    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(100).clamp(1, 1000);
    // The language's own server first: exact uses, not same-name matches.
    let mut precise_note = String::from(
        "; matched by name, not checked by a language server (run from the project's checkout for exact uses)",
    );
    // The language server is still reading the project: say so first, and when to ask again.
    let mut loading: Option<String> = None;
    if let Some(root) = local_root() {
        let mut found: Vec<(String, u64, String, String)> = Vec::new();
        let mut server = String::new();
        let mut ok = true;
        for d in &defs {
            let q = format!(
                "/code/precise-references?path={}&file={}&line={}&name={}&wait=20",
                urlencode(&root.to_string_lossy()),
                urlencode(d["path"].as_str().unwrap_or("")),
                d["line"].as_u64().unwrap_or(0),
                urlencode(&name)
            );
            let Ok(a) = c.get(&q).await else {
                precise_note = "; matched by name, not checked by a language server".into();
                ok = false;
                break;
            };
            match a["status"].as_str() {
                Some("ok") => {
                    server = a["server"].as_str().unwrap_or("").to_string();
                    for x in a["refs"].as_array().into_iter().flatten() {
                        let item = (
                            x["path"].as_str().unwrap_or("").to_string(),
                            x["line"].as_u64().unwrap_or(0),
                            String::new(),
                            x["text"].as_str().unwrap_or("").to_string(),
                        );
                        if !found.iter().any(|r| r.0 == item.0 && r.1 == item.1) {
                            found.push(item);
                        }
                    }
                }
                Some("loading") => {
                    loading = Some(a["server"].as_str().unwrap_or("the language server").to_string());
                    precise_note = String::new();
                    ok = false;
                    break;
                }
                _ => {
                    precise_note = format!(
                        "; matched by name, not checked by a language server: {}",
                        a["detail"].as_str().unwrap_or("none answered")
                    );
                    ok = false;
                    break;
                }
            }
        }
        if ok && !server.is_empty() {
            // What the server may not see (a package re-exporting the name lazily, an alias):
            // files that import the definition, directly or through such a package, and use the
            // name, but aren't in the server's answer. Listed apart, as unconfirmed.
            let mut by_name: Vec<(String, u64, String, String)> = Vec::new();
            for d in &defs {
                let Ok(r) = c
                    .get(&format!(
                        "/code/references/{}?limit=1000&all=false{}",
                        urlencode(d["id"].as_str().unwrap_or("")),
                        proj(args, false)
                    ))
                    .await
                else {
                    continue;
                };
                add(&mut elsewhere, &r["elsewhere"]);
                for x in r["references"].as_array().into_iter().flatten().filter(|x| x["linked"] == true) {
                    by_name.push((
                        x["path"].as_str().unwrap_or("").to_string(),
                        x["line"].as_u64().unwrap_or(0),
                        String::new(),
                        x["snippet"].as_str().unwrap_or("").to_string(),
                    ));
                }
            }
            let confirmed: std::collections::HashSet<String> = found.iter().map(|r| r.0.clone()).collect();
            let aliases = aliases(&name, found.iter().chain(&by_name));
            by_name.retain(|r| !confirmed.contains(&r.0));
            by_name.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
            let view = precise_view(&defs, found, by_name, &aliases, &server, limit as usize, !elsewhere.is_empty());
            return Ok(answer(view, true, elsewhere));
        }
    }
    // Defined only in generated code, which the index doesn't read: it knows no uses.
    if made {
        let mut out = String::new();
        for d in &defs {
            out.push_str(&format!(
                "{} {} — {}\n",
                d["kind"].as_str().unwrap_or(""),
                d["name"].as_str().unwrap_or(""),
                def_line(d)
            ));
        }
        return Ok(answer(out, false, vec![]));
    }
    // (path, line, in, code)
    let mut refs: Vec<(String, u64, String, String)> = Vec::new();
    let (mut total, mut unlinked) = (0u64, 0u64);
    // Whether the list was cut at `limit`: two uses on one line count twice and show once.
    let mut limited = false;
    for d in defs.iter().filter(|d| d["generated"] != true) {
        let r = c
            .get(&format!(
                "/code/references/{}?limit={limit}&all={all}{}",
                urlencode(d["id"].as_str().unwrap_or("")),
                proj(args, false)
            ))
            .await?;
        add(&mut elsewhere, &r["elsewhere"]);
        total = total.max(r["total"].as_u64().unwrap_or(0));
        unlinked = if refs.is_empty() {
            r["unlinked"].as_u64().unwrap_or(0)
        } else {
            unlinked.min(r["unlinked"].as_u64().unwrap_or(0))
        };
        limited |= r["references"].as_array().is_some_and(|a| a.len() as u64 >= limit);
        for x in r["references"].as_array().into_iter().flatten() {
            let item = (
                x["path"].as_str().unwrap_or("").to_string(),
                x["line"].as_u64().unwrap_or(0),
                x["in_symbol"].as_str().unwrap_or("(top level)").to_string(),
                x["snippet"].as_str().unwrap_or("").to_string(),
            );
            if !refs.iter().any(|r| r.0 == item.0 && r.1 == item.1) {
                refs.push(item);
            }
        }
    }
    limited |= refs.len() as u64 > limit;
    refs.truncate(limit as usize);
    // Files changed in this checkout: use their current content instead of the hub's.
    let changed: Vec<String> = my_changed_paths().split(',').filter(|p| !p.is_empty()).map(String::from).collect();
    let mut local_note = 0;
    for path in &changed {
        let Some((content, p)) = local_parse(path) else { continue };
        refs.retain(|r| &r.0 != path);
        let Some(n) = p.names.iter().position(|x| *x == name) else { continue };
        let lines: Vec<&str> = content.lines().collect();
        for &(_, line, _) in p.occ.iter().filter(|o| o.0 as usize == n) {
            let line = line as usize;
            if p.syms.iter().any(|s| s.line == line && s.name == name) {
                continue;
            }
            let within = crate::index::enclosing_name(&p.syms, line).unwrap_or_else(|| "(top level)".into());
            refs.push((path.clone(), line as u64, within, lines.get(line - 1).unwrap_or(&"").trim().to_string()));
            local_note += 1;
        }
    }
    let mut out = String::new();
    if let Some(server) = &loading {
        out.push_str(&format!(
            "Not exact: {server} is still loading this project, so these are name matches. Ask again in about 30 s for the exact uses.\n\n"
        ));
    }
    for d in &defs {
        out.push_str(&format!(
            "{} {} — {}\n",
            d["kind"].as_str().unwrap_or(""),
            d["name"].as_str().unwrap_or(""),
            def_line(d)
        ));
    }
    for a in aliases(&name, refs.iter()).iter().chain(alias_of(&defs).iter()) {
        out.push_str(&format!("{a}\n"));
    }
    let files: std::collections::BTreeSet<&str> = refs.iter().map(|r| r.0.as_str()).collect();
    out.push_str(&format!("{} uses shown in {} files", refs.len(), files.len()));
    if !all && unlinked > 0 {
        out.push_str(&format!("; {unlinked} more same-name matches in files that don't import its file are left out (all: true shows them)"));
    }
    if limited && total as usize > refs.len() + if all { 0 } else { unlinked as usize } {
        out.push_str(&format!("; {total} in all (raise limit)"));
    }
    if local_note > 0 {
        out.push_str("; files you changed are read from your checkout");
    }
    out.push_str(&precise_note);
    out.push_str("\n\n");
    // Group by file, then by the symbol each use sits in.
    let mut order: Vec<&str> = Vec::new();
    for r in &refs {
        if !order.contains(&r.0.as_str()) {
            order.push(&r.0);
        }
    }
    for f in order {
        out.push_str(f);
        out.push('\n');
        let mut in_order: Vec<&str> = Vec::new();
        for r in refs.iter().filter(|r| r.0 == f) {
            if !in_order.contains(&r.2.as_str()) {
                in_order.push(&r.2);
            }
        }
        for within in in_order {
            out.push_str(&format!("  in {within}\n"));
            for r in refs.iter().filter(|r| r.0 == f && r.2 == within) {
                out.push_str(&format!("    {}\t{}\n", r.1, cut(&r.3, 160)));
            }
        }
    }
    Ok(answer(out.trim_end().to_string(), false, elsewhere))
}

/// Other names bound to this one at the top level (`Alias = Name`), from the uses found: their uses
/// are uses of the same thing under another name.
fn aliases<'a>(name: &str, refs: impl Iterator<Item = &'a (String, u64, String, String)>) -> Vec<String> {
    let Ok(re) = regex::Regex::new(&format!(r"^([A-Za-z_]\w*)\s*(?::\s*[\w\[\]., ]+)?=\s*{}\s*$", regex::escape(name)))
    else {
        return vec![];
    };
    // `import { name as other }`, `from m import name as other`, `use m::name as other`.
    let Ok(renamed) =
        regex::Regex::new(&format!(r"^(?:import|from|use|pub use|export)\b.*\b{}\s+as\s+(\w+)", regex::escape(name)))
    else {
        return vec![];
    };
    let mut out: Vec<String> = Vec::new();
    for r in refs {
        let line = r.3.trim();
        if let Some(m) = re.captures(line).or_else(|| renamed.captures(line)).and_then(|c| c.get(1))
            && m.as_str() != name
        {
            let line = format!(
                "Also bound to `{}` ({}:{}): its uses are uses of this under that name; find_references {} lists them.",
                m.as_str(),
                r.0,
                r.1,
                m.as_str()
            );
            if !out.contains(&line) {
                out.push(line);
            }
        }
    }
    out
}

/// Words that are values, not names of something else.
const LITERALS: [&str; 11] =
    ["True", "False", "None", "true", "false", "null", "nil", "undefined", "NaN", "Infinity", "iota"];

/// The name a definition is an alias of (`Alias = Name`), from its signature.
fn alias_of(defs: &[Value]) -> Vec<String> {
    defs.iter()
        .filter_map(|d| {
            let name = d["name"].as_str()?;
            let sig = d["sig"].as_str()?.trim();
            let target = sig.strip_prefix(name)?.trim_start().strip_prefix('=')?.trim();
            (target.starts_with(|c: char| c.is_alphabetic() || c == '_')
                && !LITERALS.contains(&target)
                && target != name
                && target.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.'))
            .then(|| {
                format!(
                    "`{name}` is another name for `{target}`: find_references {target} lists the uses under that name."
                )
            })
        })
        .collect()
}

/// References from a language server, grouped like name-based ones: by file, then by the symbol
/// each use sits in (from parsing the agent's checkout). Name matches in files that import the
/// definition (directly or through a re-exporting package) but that the server didn't list come
/// after, marked unconfirmed: with any, the answer isn't called exact. Nor is zero for a symbol
/// with `other_names` (another language's spelling, a route, a decorator).
fn precise_view(
    defs: &[Value],
    mut refs: Vec<(String, u64, String, String)>,
    unconfirmed: Vec<(String, u64, String, String)>,
    aliases: &[String],
    server: &str,
    limit: usize,
    other_names: bool,
) -> String {
    let total = refs.len();
    // Counted before the list is cut to `limit`: "93 uses in 3 files", not "in 1".
    let file_count = refs.iter().map(|r| r.0.as_str()).collect::<std::collections::BTreeSet<_>>().len();
    refs.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    // Tests last: callers in the product code first.
    refs.sort_by_key(|r| crate::index::is_test_path(&r.0));
    refs.truncate(limit);
    let mut parsed: std::collections::HashMap<String, Option<crate::index::FileParse>> = Default::default();
    for r in refs.iter_mut() {
        let p = parsed.entry(r.0.clone()).or_insert_with(|| local_parse(&r.0).map(|(_, p)| p));
        r.2 = p
            .as_ref()
            .and_then(|p| crate::index::enclosing_name(&p.syms, r.1 as usize))
            .unwrap_or_else(|| "(top level)".into());
    }
    let mut out = String::new();
    for d in defs {
        out.push_str(&format!(
            "{} {} — {}\n",
            d["kind"].as_str().unwrap_or(""),
            d["name"].as_str().unwrap_or(""),
            def_line(d)
        ));
    }
    for a in aliases.iter().cloned().chain(alias_of(defs)) {
        out.push_str(&format!("{a}\n"));
    }
    let extra: std::collections::BTreeSet<&str> = unconfirmed.iter().map(|r| r.0.as_str()).collect();
    if extra.is_empty() && total == 0 && other_names {
        out.push_str(&format!("0 uses found by {server}, which reads one language: not exact, see below"));
    } else if extra.is_empty() {
        out.push_str(&format!("{} uses in {} files (exact, from {server})", total, file_count));
    } else {
        out.push_str(&format!(
            "{} uses in {} files confirmed by {server}, and {} more in {} files that import it (directly or through a package that re-exports it) and use the name, which {server} didn't confirm: not exact",
            total,
            file_count,
            unconfirmed.len(),
            extra.len()
        ));
    }
    if total > refs.len() {
        let shown: std::collections::BTreeSet<&str> = refs.iter().map(|r| r.0.as_str()).collect();
        out.push_str(&format!("; the first {} shown, from {} of the files (raise limit)", refs.len(), shown.len()));
    }
    out.push_str("\n\n");
    let mut order: Vec<&str> = Vec::new();
    for r in &refs {
        if !order.contains(&r.0.as_str()) {
            order.push(&r.0);
        }
    }
    for f in order {
        out.push_str(f);
        out.push('\n');
        let mut in_order: Vec<&str> = Vec::new();
        for r in refs.iter().filter(|r| r.0 == f) {
            if !in_order.contains(&r.2.as_str()) {
                in_order.push(&r.2);
            }
        }
        for within in in_order {
            out.push_str(&format!("  in {within}\n"));
            for r in refs.iter().filter(|r| r.0 == f && r.2 == within) {
                out.push_str(&format!("    {}\t{}\n", r.1, cut(&r.3, 160)));
            }
        }
    }
    if !extra.is_empty() {
        out.push_str(&format!("\nUnconfirmed (same name, the file imports it; {server} didn't list them):\n"));
        let mut order: Vec<&str> = extra.into_iter().collect();
        order.sort_by_key(|p| crate::index::is_test_path(p));
        let shown = order.len().min(limit);
        for f in &order[..shown] {
            let lines: Vec<String> = unconfirmed.iter().filter(|r| r.0 == *f).map(|r| r.1.to_string()).collect();
            out.push_str(&format!("{f}  (lines {})\n", lines.join(", ")));
        }
        if order.len() > shown {
            out.push_str(&format!("… {} more files (raise limit)\n", order.len() - shown));
        }
    }
    out.trim_end().to_string()
}

fn cut(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_string();
    }
    let mut i = n - 1;
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    format!("{}…", &s[..i])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_not_another_name() {
        let of = |name: &str, sig: &str| alias_of(&[serde_json::json!({ "name": name, "sig": sig })]).len();
        assert_eq!(of("Alias", "Alias = shop.Item"), 1);
        for sig in ["RATE = 0.2", "RATE = 50", "RATE = None", "RATE = true", "RATE = RATE", "RATE = f(x)"] {
            assert_eq!(of("RATE", sig), 0, "{sig}");
        }
    }

    #[test]
    fn uses_under_another_name_are_listed_or_said_to_be_looked_for() {
        let none = serde_json::json!({ "spelled": { "name": "leafCount", "uses": [] }, "framework": "@field" });
        let text = other_names(&none, None);
        assert!(text.contains("Also looked for `leafCount`") && text.contains("`@field` may hand it"), "{text}");
        let used = [serde_json::json!({ "path": "web/beds.ts", "line": 3, "snippet": "fetch(url)" })];
        let route =
            serde_json::json!({ "routes": [{ "route": "GET /api/beds", "uses": used }], "framework": "@app.get" });
        let text = other_names(&route, None);
        assert!(text.ends_with("code with that path in a string:\nweb/beds.ts\n    3\tfetch(url)"), "{text}");
        let def = [serde_json::json!({ "name": "leaf_count", "path": "api/plants.py", "line": 3 })];
        assert!(!precise_view(&def, vec![], vec![], &[], "pyright", 10, true).contains("(exact"));
        assert!(precise_view(&def, vec![], vec![], &[], "pyright", 10, false).contains("(exact"));
    }

    #[test]
    fn lines_naming_a_symbol_are_sorted_by_what_they_are() {
        let t = std::env::temp_dir().join(format!("gm-by-word-{}", uuid::Uuid::new_v4().simple()));
        let files = [
            ("app/models.py", "def get_label(self):\n    return 1\n\nx = getattr(obj, \"get_label\")\n"),
            ("templates/base.html", "<b>{{ user.get_label }}</b>\n"),
            ("config/app.yaml", "handler: app.models.get_label\n"),
            ("db/report.sql", "SELECT get_label(id) FROM items;\n"),
            ("docs/guide.md", "Call `get_label()` for the label.\n"),
            (
                "api/items.pb.go",
                "// Code generated by protoc-gen-go. DO NOT EDIT.\npackage api\n\nfunc get_label() {}\n",
            ),
            ("app/other.py", "get_labels = 1\n"),
            ("config/deps.yaml", "uses: get_label-plugin\n"),
            ("package-lock.json", "{\"get_label\": 1}\n"),
        ];
        for (p, c) in files {
            std::fs::create_dir_all(t.join(p).parent().unwrap()).unwrap();
            std::fs::write(t.join(p), c).unwrap();
        }
        for a in [&["init", "-q"][..], &["add", "-A"]] {
            assert!(std::process::Command::new("git").args(a).current_dir(&t).status().unwrap().success());
        }
        let w = by_word(&t, "get_label");
        let at = |v: &[Hit]| v.iter().map(|h| format!("{}:{}", h.0, h.1)).collect::<Vec<_>>();
        assert_eq!(at(&w.plain), vec!["app/models.py:1"]);
        assert_eq!(at(&w.strings), vec!["app/models.py:4"]);
        assert_eq!(at(&w.generated), vec!["api/items.pb.go:4"]);
        assert_eq!(at(&w.docs), vec!["docs/guide.md:1"]);
        let outside: Vec<(String, &str)> = w.outside.iter().map(|(h, k)| (h.0.clone(), *k)).collect();
        assert_eq!(
            outside,
            vec![
                ("config/app.yaml".to_string(), "config"),
                ("db/report.sql".to_string(), "SQL"),
                ("templates/base.html".to_string(), "template")
            ]
        );
        std::fs::remove_dir_all(&t).ok();
    }
}
