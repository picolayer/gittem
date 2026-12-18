//! What an answer from the code index may be missing (X9): the commit and time the index was
//! built at, code files changed since then and waiting for the next build, files the answer
//! cites that differ on disk from what the index read, and files the index couldn't read.
//!
//! Every code route sends it in the `x-gittem-index` header; object answers also carry it as
//! `index`. `gm mcp` turns it into a line under an answer, only when something may be missing.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};

use super::projects::Project;
use crate::index::{CodeIndex, Lang, Skip};
use crate::sysdetect::now_ms;

/// Files named in a report's lists; the totals count the rest.
const SHOWN: usize = 10;
/// Cited files checked against the disk, at most.
const CHECKED: usize = 200;

/// The report for one answer. `scope`: the folder the answer covers, when it covers one.
pub fn report(p: &Project, idx: &CodeIndex, answer: &Value, scope: Option<&str>) -> Value {
    let mut cited = BTreeSet::new();
    paths(answer, &mut cited);
    let changed: Vec<&str> =
        cited.iter().take(CHECKED).map(String::as_str).filter(|f| idx.disk_differs(f) == Some(true)).collect();

    // Pending files the answer cites first, then the oldest changes.
    let pending = p.pending();
    let mut shown: Vec<&str> = pending.iter().map(|(f, _)| f.as_str()).filter(|f| cited.contains(*f)).collect();
    for (f, _) in &pending {
        if shown.len() >= SHOWN {
            break;
        }
        if !shown.contains(&f.as_str()) {
            shown.push(f);
        }
    }
    shown.truncate(SHOWN);

    // What the index couldn't read, where it matters to this answer: inside its folder, or in
    // the languages of the files it cites. Generated files only when the answer covers a folder.
    let scope = scope.map(|s| s.trim_matches('/')).filter(|s| !s.is_empty() && *s != ".");
    let langs: BTreeSet<&'static str> =
        cited.iter().filter_map(|f| Lang::from_path(std::path::Path::new(f))).map(|l| l.name()).collect();
    let here: Vec<(&str, Skip)> = idx
        .unparsed()
        .into_iter()
        .filter(|(f, why)| match scope {
            Some(s) => f.starts_with(&format!("{s}/")),
            None => {
                *why != Skip::Generated
                    && Lang::from_path(std::path::Path::new(f)).is_some_and(|l| langs.contains(l.name()))
            }
        })
        .collect();

    let watched = p.watched_at.load(Ordering::Relaxed) > 0;
    let building = p.building();
    let state = if !changed.is_empty() || !pending.is_empty() || building {
        "behind"
    } else if !watched {
        "unwatched"
    } else {
        "current"
    };
    json!({
        "state": state,
        "root": idx.root.display().to_string(),
        "commit": idx.commit,
        "branch": idx.branch,
        "indexed_at": idx.indexed_at,
        "age_ms": now_ms().saturating_sub(idx.indexed_at),
        "watching": watched,
        "reindexing": building,
        "pending": { "total": pending.len(), "files": shown },
        "changed": changed,
        "unparsed": {
            "total": idx.unparsed_counts().values().sum::<usize>(),
            "by_reason": idx.unparsed_counts(),
            "here_total": here.len(),
            "here": here.iter().take(SHOWN).map(|(f, why)| json!({ "path": f, "why": why.why() })).collect::<Vec<_>>(),
        },
    })
}

/// Every `path` and `file` string in an answer.
fn paths(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                match (k.as_str(), x) {
                    ("path" | "file", Value::String(s)) if !s.is_empty() => {
                        out.insert(s.clone());
                    }
                    _ => paths(x, out),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| paths(x, out)),
        _ => {}
    }
}

/// JSON with everything outside printable ASCII escaped, so it fits in an HTTP header.
pub fn header_value(v: &Value) -> String {
    let s = v.to_string();
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if (' '..='~').contains(&c) {
            out.push(c);
        } else {
            let mut buf = [0u16; 2];
            for u in c.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{u:04x}"));
            }
        }
    }
    out
}

fn strs(v: &Value) -> Vec<&str> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default()
}

/// What `gm mcp` adds under an answer: empty when nothing may be missing.
pub fn note(r: &Value) -> String {
    let names = |v: &[&str]| v.iter().map(|s| format!("`{s}`")).collect::<Vec<_>>().join(", ");
    let mut out: Vec<String> = Vec::new();
    let changed = strs(&r["changed"]);
    if !changed.is_empty() {
        let (it, has) = if changed.len() == 1 { ("it", "has") } else { ("them", "have") };
        out.push(format!(
            "{} {has} changed on disk since gittem indexed {it}: lines here may be off, so read {it} before editing.",
            names(&changed)
        ));
    }
    let listed = strs(&r["pending"]["files"]);
    let others: Vec<&str> = listed.iter().copied().filter(|f| !changed.contains(f)).collect();
    let n = others.len() + (r["pending"]["total"].as_u64().unwrap_or(0) as usize).saturating_sub(listed.len());
    let reindexing = r["reindexing"] == true;
    if n > 0 {
        let more = if n > others.len() { format!(" and {} more", n - others.len()) } else { String::new() };
        let (s, are) = if n == 1 { ("", "isn't") } else { ("s", "aren't") };
        out.push(format!(
            "{n} other file{s} changed since the last index and {are} in this answer yet: {}{more}.{}",
            names(&others),
            if reindexing { " gittem is reindexing now." } else { "" }
        ));
    } else if reindexing && changed.is_empty() {
        out.push("gittem is reindexing: ask again in a moment for the latest.".into());
    }
    if r["state"] == "unwatched" {
        out.push("gittem isn't watching this checkout, so edits since the last index aren't in this answer.".into());
    }
    let here: Vec<String> = r["unparsed"]["here"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|x| format!("`{}` ({})", x["path"].as_str().unwrap_or(""), x["why"].as_str().unwrap_or("")))
                .collect()
        })
        .unwrap_or_default();
    if !here.is_empty() {
        let total = r["unparsed"]["here_total"].as_u64().unwrap_or(here.len() as u64) as usize;
        let more = if total > here.len() { format!(" and {} more", total - here.len()) } else { String::new() };
        let it = if total == 1 { "it" } else { "them" };
        out.push(format!("gittem couldn't index {}{more}, so anything in {it} is missing here.", here.join(", ")));
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_values_are_ascii() {
        let v = json!({ "pending": { "files": ["src/café.py", "a/日本.rs", "x/😀.go"] } });
        let h = header_value(&v);
        assert!(h.chars().all(|c| (' '..='~').contains(&c)), "{h}");
        assert_eq!(serde_json::from_str::<Value>(&h).unwrap(), v);
    }

    #[test]
    fn notes_say_only_what_may_be_missing() {
        let clean = json!({ "state": "current", "pending": { "total": 0, "files": [] }, "changed": [], "reindexing": false, "unparsed": { "here": [], "here_total": 0 } });
        assert_eq!(note(&clean), "");
        let behind = json!({ "state": "behind", "pending": { "total": 13, "files": ["a.py", "b.py"] }, "changed": ["a.py"], "reindexing": true, "unparsed": { "here": [{ "path": "big.py", "why": "over 8 MB" }], "here_total": 1 } });
        assert_eq!(
            note(&behind),
            "`a.py` has changed on disk since gittem indexed it: lines here may be off, so read it before editing. 12 other files changed since the last index and aren't in this answer yet: `b.py` and 11 more. gittem is reindexing now. gittem couldn't index `big.py` (over 8 MB), so anything in it is missing here."
        );
    }
}
