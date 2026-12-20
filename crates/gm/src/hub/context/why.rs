//! Why code is like it is (X14): the notes on an anchor, the commits that changed it and the
//! docs that name it.

use std::time::Duration;

use serde_json::{Value, json};

use super::{Hub, NotesRequest, notes_place, relative, within};
use crate::notes::Anchor;

/// Why code is like it is (X14): the notes on it, inside it and around it; the commits that
/// changed its lines, newest first, with their pull requests; the docs that name it. Each cited.
/// `anchor` (or `path`): a folder, a file, `path#Symbol` or `path:LINE`.
pub fn why(hub: &Hub, q: &NotesRequest) -> Result<Value, String> {
    let (p, root, idx) = notes_place(hub, q)?;
    let written = q
        .anchor
        .as_deref()
        .or(q.path.as_deref())
        .ok_or("`anchor` is required: a folder, a file, `path#Symbol` or `path:LINE`")?;
    let written = relative(&root, written).unwrap_or_else(|| written.to_string());
    let mut rs = crate::notes::Resolver::new(&root, &idx);
    rs.disk = true;
    let a = crate::notes::anchor_from(&mut rs, &written).map_err(|e| e.to_string())?;
    let ar = a.render();
    let lines = rs.print_now(&a, Some("body")).and_then(|x| x.1);

    // Notes on it, inside it, and around it (its class, file, folders, the repository).
    let v = hub.context.notes(&idx, &root);
    let mut notes: Vec<(u8, Value)> = Vec::new();
    for n in &v.notes {
        let nr = n.anchor().render();
        let inside = |outer: &str, inner: &str| match &a {
            _ if outer == "." => inner != ".",
            _ => {
                inner.starts_with(&format!("{outer}#"))
                    || inner.starts_with(&format!("{outer}."))
                    || inner.starts_with(&format!("{outer} >"))
                    || inner.starts_with(&format!("{outer}/"))
            }
        };
        let relation = if nr == ar {
            (0, "on it")
        } else if inside(&ar, &nr) {
            (1, "inside it")
        } else if inside(&nr, &ar) {
            (2, "around it")
        } else {
            continue;
        };
        notes.push((relation.0, json!({ "id": n.id, "kind": n.front.kind, "anchor": nr, "relation": relation.1, "proposed": n.proposed(), "text": n.text.trim(), "file": format!("{}/{}.md", crate::notes::DIR, n.id) })));
    }
    notes.sort_by_key(|x| x.0);
    let notes: Vec<Value> = notes.into_iter().map(|x| x.1).take(12).collect();

    // The commits that changed it: its lines (followed through history by git), else the file's
    // or the folder's.
    let web = crate::forge::detect(&root).map(|r| r.web_url);
    let fmt = "--format=%x1e%H%x1f%as%x1f%aN%x1f%s%x1f%b";
    let r2 = root.clone();
    let (scope, args): (String, Vec<String>) = match (&a, &lines) {
        (_, Some(crate::notes::Lines { path: f, first: s, last: e })) => (
            format!("lines {s}–{e} of `{f}`"),
            vec!["log".into(), "-n".into(), "12".into(), "-s".into(), format!("-L{s},{e}:{f}"), fmt.into()],
        ),
        (Anchor::File(f), _) => (
            format!("`{f}`"),
            vec!["log".into(), "--follow".into(), "-n".into(), "12".into(), fmt.into(), "--".into(), f.clone()],
        ),
        (Anchor::Dir(d), _) => {
            (format!("`{d}/`"), vec!["log".into(), "-n".into(), "12".into(), fmt.into(), "--".into(), d.clone()])
        }
        _ => (String::new(), Vec::new()),
    };
    // Line numbers are the checkout's; git follows them from HEAD's copy of the file.
    let file = lines.as_ref().map(|x| x.path.clone()).or(a.file().map(str::to_string));
    let dirty = file.as_ref().is_some_and(|f| {
        crate::git::read_command(&root).args(["diff", "--quiet", "HEAD", "--", f]).status().is_ok_and(|s| !s.success())
    });
    let log = |args: Vec<String>| -> Option<String> {
        let r = r2.clone();
        within(Duration::from_secs(10), move || {
            let o = crate::git::read_command(&r).args(&args).stderr(std::process::Stdio::null()).output().ok()?;
            o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
        })
        .flatten()
    };
    let mut scope = scope;
    let mut out = if args.is_empty() { None } else { log(args) };
    if out.as_deref().is_none_or(|o| o.trim().is_empty()) && lines.is_some() {
        // The lines aren't in HEAD's copy (new or moved by uncommitted edits): the file's history.
        if let Some(f) = &file {
            scope = format!("`{f}` (its lines aren't in the last commit yet)");
            out = log(vec![
                "log".into(),
                "--follow".into(),
                "-n".into(),
                "12".into(),
                fmt.into(),
                "--".into(),
                f.clone(),
            ]);
        }
    }
    let pr_re = regex::Regex::new(r"\(#(\d+)\)\s*$|^Merge pull request #(\d+)").unwrap();
    let commits: Vec<Value> = out
        .as_deref()
        .unwrap_or("")
        .split('\u{1e}')
        .filter(|b| !b.trim().is_empty())
        .filter_map(|b| {
            let f: Vec<&str> = b.trim_start_matches('\n').splitn(5, '\u{1f}').collect();
            let (hash, date, author, subject) = (f.first()?, f.get(1)?, f.get(2)?, f.get(3)?);
            // `-L` without a patch still prints the commit; the body runs to the next record.
            let body = reason(f.get(4).unwrap_or(&""));
            let body = if body.chars().count() > 300 {
                format!("{}…", body.chars().take(299).collect::<String>())
            } else {
                body
            };
            let pr = pr_re
                .captures(subject)
                .and_then(|c| c.get(1).or(c.get(2)))
                .and_then(|m| m.as_str().parse::<u64>().ok());
            Some(json!({
                "commit": hash.trim(),
                "date": date,
                "author": author,
                "subject": subject,
                "body": body,
                "pr": pr,
                "url": pr.and_then(|n| web.as_ref().map(|w| format!("{w}/pull/{n}"))),
            }))
        })
        .collect();

    // Docs that name the file or folder, and, for code, the docs that write its name.
    let docs_idx = hub.context.docs(&p, &idx);
    let mut docs: Vec<Value> = Vec::new();
    if let Some(f) = a.file().map(str::to_string).or(match &a {
        Anchor::Dir(d) => Some(d.clone()),
        _ => None,
    }) {
        for (doc, ls) in docs_idx.naming(&f) {
            docs.push(json!({ "doc": doc, "lines": ls, "names": f }));
        }
    }
    if let Some((name, container)) = a.symbol_name() {
        let qual = container.map(|c| format!("{c}.{name}")).unwrap_or_else(|| name.to_string());
        let needles = [format!("`{qual}`"), format!("`{qual}("), format!("`{name}`"), format!("`{name}(")];
        for doc in docs_idx.paths().take(800) {
            let Ok(text) = std::fs::read_to_string(root.join(doc)) else { continue };
            let ls: Vec<usize> = text
                .lines()
                .enumerate()
                .filter(|(_, l)| needles.iter().any(|n| l.contains(n.as_str())))
                .map(|(i, _)| i + 1)
                .take(5)
                .collect();
            if !ls.is_empty() && !docs.iter().any(|d| d["doc"] == doc) {
                docs.push(json!({ "doc": doc, "lines": ls, "names": qual }));
            }
        }
    }
    Ok(json!({
        "anchor": ar,
        "lines": lines.map(|l| json!({ "path": l.path, "start": l.first, "end": l.last })),
        "history_of": scope,
        "uncommitted": dirty,
        "notes": notes,
        "commits": commits,
        "docs": docs,
    }))
}

/// The reason in a commit message's body: its first paragraph of prose. Not trailers
/// (`Signed-off-by: …`), conversion stubs (`--HG--`, `git-svn-id: …`), or the headings and comments
/// of a pull request template (`## Summary`, `<!-- … -->`) that squash merges copy into the body.
fn reason(body: &str) -> String {
    let heading = regex::Regex::new(r"^#{1,6}(\s|$)").unwrap();
    let mut in_comment = false;
    let mut kept: Vec<&str> = Vec::new();
    for l in body.lines() {
        let t = l.trim();
        if in_comment || t.starts_with("<!--") {
            in_comment = !t.contains("-->");
            kept.push("");
            continue;
        }
        kept.push(if heading.is_match(t) { "" } else { l });
    }
    kept.join("\n")
        .split("\n\n")
        .map(str::trim)
        .find(|p| {
            !p.is_empty()
                && !p.starts_with("--HG--")
                && !p.lines().all(|l| {
                    l.contains(": ")
                        && l.split(':').next().is_some_and(|k| !k.trim().contains(' ') || k.ends_with("-by"))
                })
        })
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    #[test]
    fn reason_skips_template_headings() {
        let body = "## Summary\n\n<!-- What does this change? -->\nCache the parsed config so reloads are cheap.\n\n## Test plan\n- unit tests";
        assert_eq!(super::reason(body), "Cache the parsed config so reloads are cheap.");
        assert_eq!(
            super::reason("### Why\nThe old timeout was too short.\n\nSigned-off-by: A <a@b>"),
            "The old timeout was too short."
        );
        assert_eq!(super::reason("Signed-off-by: A <a@b>"), "");
        assert_eq!(super::reason("Fix #3 in the parser."), "Fix #3 in the parser.");
    }
}
