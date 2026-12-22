//! Importing notes written for other tools: sgx's notes, Serena's memories, architecture
//! decision records, and lessons from reverts.

use std::path::Path;

use anyhow::Result;
use serde::Deserialize;

use super::{Anchor, DIR, KINDS, Note, Resolver, add, anchor_from, render_note};

/// A note found in another tool's files, before it's anchored here.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// `sgx:.sgx/notes/x.md`
    pub from: String,
    pub kind: String,
    /// As the other tool wrote them; the first that resolves is the anchor.
    pub anchors: Vec<String>,
    /// Other places it is about, where it is shown too.
    pub also: Vec<String>,
    pub text: String,
    pub accepted: bool,
    pub author: Option<String>,
    pub created: Option<String>,
}

/// sgx's notes: front matter with `kind`, `title`, `status` (retired ones are skipped) and
/// `anchors` (`path#Name@hash`, a file or a folder), then the body.
pub fn found_sgx(root: &Path) -> Vec<Found> {
    #[derive(Deserialize)]
    struct F {
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        status: Option<String>,
        #[serde(default)]
        anchors: Vec<String>,
        #[serde(default)]
        by: Option<String>,
        #[serde(default)]
        created: Option<String>,
    }
    let mut out = Vec::new();
    for (rel, text) in md_files(root, ".sgx/notes") {
        let Some(rest) = text.trim_start().strip_prefix("---") else { continue };
        let Some((front, body)) = rest.split_once("\n---") else { continue };
        let Ok(f) = serde_yaml_ng::from_str::<F>(front) else { continue };
        if f.status.as_deref() == Some("retired") {
            continue;
        }
        let body = body.trim_start_matches('-').trim();
        let title = f.title.unwrap_or_default();
        let kind = f.kind.filter(|k| KINDS.contains(&k.as_str())).unwrap_or_else(|| "concept".into());
        // `path#Name@hash`: the hash is sgx's fingerprint.
        let anchors = f
            .anchors
            .iter()
            .map(|a| {
                a.rsplit_once('@')
                    .filter(|(p, h)| p.contains('#') && !h.contains('/'))
                    .map(|(p, _)| p)
                    .unwrap_or(a)
                    .trim_end_matches('/')
                    .to_string()
            })
            .collect();
        out.push(Found {
            from: format!("sgx:{rel}"),
            kind,
            anchors,
            also: vec![],
            text: if title.is_empty() { body.to_string() } else { format!("{title}\n\n{body}") },
            accepted: f.status.as_deref() == Some("accepted"),
            author: f.by.map(|b| b.split_whitespace().next().unwrap_or("").to_string()).filter(|b| !b.is_empty()),
            created: f.created,
        });
    }
    out
}

/// Reverts in the last year of history, as lessons on the functions they changed (X13): the change
/// that was undone, when and by whom, and the reason in the revert's message.
pub fn found_reverts(root: &Path) -> Vec<Found> {
    let Some(h) = crate::history::History::read(root) else { return Vec::new() };
    h.reverts
        .iter()
        // A revert of tests alone teaches little.
        .filter(|r| r.funcs.iter().any(|(f, _)| !crate::index::is_test_path(f)))
        .map(|r| {
            let title = format!("Reverted: {}", r.reverted.as_deref().unwrap_or(&r.subject));
            let short = &r.commit[..r.commit.len().min(10)];
            let mut text =
                format!("{title}\n\n{short} undid this change on {} (\"{}\", by {}).", r.date, r.subject, r.author);
            if let Some(why) = &r.reason {
                text.push_str(&format!(" Why: \"{why}\""));
            }
            text.push_str(" Check a new change here doesn't make it again.");
            // Code first, then tests.
            let mut anchors: Vec<String> =
                r.funcs.iter().flat_map(|(f, qs)| qs.iter().map(move |q| format!("{f}#{q}"))).collect();
            anchors.sort_by_key(|a| crate::index::is_test_path(a.split('#').next().unwrap_or(a)));
            Found {
                from: format!("revert:{}", r.commit),
                kind: "lesson".into(),
                anchors,
                also: vec![],
                text,
                accepted: false,
                author: None,
                created: Some(r.date.clone()),
            }
        })
        .collect()
}

/// Serena's memories: Markdown about the project, for the whole repository.
pub fn found_serena(root: &Path) -> Vec<Found> {
    md_files(root, ".serena/memories")
        .into_iter()
        .filter(|(_, t)| !t.trim().is_empty())
        .map(|(rel, text)| {
            let name =
                Path::new(&rel).file_stem().map(|s| s.to_string_lossy().replace(['_', '-'], " ")).unwrap_or_default();
            let text = text.trim();
            let text = if text.starts_with('#') {
                text.trim_start_matches('#').trim().to_string()
            } else {
                format!("{name}\n\n{text}")
            };
            Found {
                from: format!("serena:{rel}"),
                kind: "concept".into(),
                anchors: vec![".".into()],
                also: vec![],
                text,
                accepted: true,
                author: None,
                created: None,
            }
        })
        .collect()
}

/// Architecture decision records in the usual folders: the title, status and decision, pointing
/// to the record. Superseded, deprecated and rejected ones are skipped.
pub fn found_adr(root: &Path) -> Vec<Found> {
    const DIRS: &[&str] = &[
        "docs/adr",
        "doc/adr",
        "adr",
        "docs/adrs",
        "docs/decisions",
        "docs/architecture/decisions",
        "architecture/decisions",
        "docs/design/decisions",
    ];
    let mut out = Vec::new();
    for d in DIRS {
        for (rel, text) in md_files(root, d) {
            let name = Path::new(&rel).file_name().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
            if name == "readme.md" || name == "index.md" || name.starts_with("template") || name.contains("0000-") {
                continue;
            }
            let mut title = String::new();
            let mut status = String::new();
            let mut sections: Vec<(String, String)> = Vec::new();
            for line in text.lines() {
                let t = line.trim();
                if let Some(h) = t.strip_prefix("# ").filter(|_| title.is_empty()) {
                    title = h.trim().to_string();
                } else if let Some(h) = t.strip_prefix("## ") {
                    sections.push((h.trim().to_lowercase(), String::new()));
                } else if let Some(s) = t
                    .strip_prefix("Status:")
                    .or(t.strip_prefix("status:"))
                    .or(t.strip_prefix("* Status:"))
                    .or(t.strip_prefix("- Status:"))
                {
                    status = s.trim().trim_matches('*').trim().to_lowercase();
                } else if let Some((_, body)) = sections.last_mut() {
                    body.push_str(line);
                    body.push('\n');
                }
            }
            if status.is_empty() {
                status = sections
                    .iter()
                    .find(|(h, _)| h == "status")
                    .map(|(_, b)| b.trim().lines().next().unwrap_or("").trim_matches('*').trim().to_lowercase())
                    .unwrap_or_default();
            }
            if ["superseded", "deprecated", "rejected"].iter().any(|s| status.starts_with(s)) {
                continue;
            }
            let decision = sections
                .iter()
                .find(|(h, _)| h.starts_with("decision"))
                .or(sections.iter().find(|(h, _)| h.starts_with("context")))
                .map(|(_, b)| b.trim().to_string())
                .unwrap_or_default();
            let decision: String =
                decision.split("\n\n").next().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
            let decision = if decision.chars().count() > 600 {
                format!("{}…", decision.chars().take(599).collect::<String>())
            } else {
                decision
            };
            if title.is_empty() {
                title = Path::new(&rel).file_stem().map(|s| s.to_string_lossy().replace('-', " ")).unwrap_or_default();
            }
            let text = format!(
                "{title}\n\n{}{}The whole record: `{rel}`.",
                decision,
                if decision.is_empty() { "" } else { "\n\n" }
            );
            out.push(Found {
                from: format!("adr:{rel}"),
                kind: "decision".into(),
                anchors: vec![".".into()],
                also: vec![],
                text,
                accepted: true,
                author: None,
                created: None,
            });
        }
    }
    out
}

fn md_files(root: &Path, dir: &str) -> Vec<(String, String)> {
    let Ok(rd) = std::fs::read_dir(root.join(dir)) else { return Vec::new() };
    let mut out: Vec<(String, String)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "md") && e.path().is_file())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            std::fs::read_to_string(e.path()).ok().map(|t| (format!("{dir}/{name}"), t))
        })
        .collect();
    out.sort();
    out
}

/// What `import` wrote, or would write on a dry run.
#[derive(Debug, Default)]
pub struct Imported {
    /// (note id, empty on a dry run; the anchor it is on; where it was found)
    pub wrote: Vec<(String, String, String)>,
    /// Already imported before.
    pub skipped: usize,
    /// Found notes whose code wasn't found, so they went on its file, folder or the repository.
    pub widened: Vec<String>,
}

/// Write the found notes that aren't here yet.
pub fn import(
    rs: &mut Resolver,
    existing: &[Note],
    found: Vec<Found>,
    by_agent: Option<String>,
    dry_run: bool,
) -> Result<Imported> {
    let mut wrote = Vec::new();
    let mut skipped = 0;
    let mut widened = Vec::new();
    for f in found {
        if existing.iter().any(|n| n.front.from.as_deref() == Some(f.from.as_str())) {
            skipped += 1;
            continue;
        }
        // The first anchor that resolves; else its file, its folder, the repository.
        let mut anchor = None;
        for a in &f.anchors {
            if let Ok(x) = anchor_from(rs, a) {
                anchor = Some(x);
                break;
            }
        }
        if anchor.is_none() {
            let wider = f.anchors.iter().find_map(|a| {
                let file = a.split('#').next().unwrap_or(a);
                anchor_from(rs, file)
                    .ok()
                    .or_else(|| Path::new(file).parent().and_then(|p| anchor_from(rs, &p.to_string_lossy()).ok()))
            });
            widened.push(format!(
                "{} ({} → {})",
                f.from,
                f.anchors.join(", "),
                wider.as_ref().map(|w| w.render()).unwrap_or_else(|| ".".into())
            ));
            anchor = Some(wider.unwrap_or(Anchor::Repo));
        }
        let anchor = anchor.unwrap();
        let mut text = f.text.clone();
        if f.anchors.len() > 1 {
            text.push_str(&format!(
                "\n\nAlso about: {}.",
                f.anchors[1..].iter().map(|a| format!("`{a}`")).collect::<Vec<_>>().join(", ")
            ));
        }
        if dry_run {
            wrote.push((String::new(), anchor.render(), f.from));
            continue;
        }
        let proposed = by_agent.is_some() || !f.accepted;
        let mut n = add(rs, &anchor, &f.kind, None, &text, proposed, f.author.clone().or(by_agent.clone()))?;
        n.front.from = Some(f.from.clone());
        n.front.also = f.also.iter().filter_map(|a| anchor_from(rs, a).ok()).map(|a| a.render()).collect();
        if f.created.is_some() {
            n.front.created = f.created.clone();
        }
        std::fs::write(rs.root.join(DIR).join(format!("{}.md", n.id)), render_note(&n))?;
        wrote.push((n.id, anchor.render(), f.from));
    }
    Ok(Imported { wrote, skipped, widened })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_other_tools_notes() {
        let t = std::env::temp_dir().join(format!("gm-import-{}", uuid::Uuid::new_v4()));
        let w = |p: &str, s: &str| {
            std::fs::create_dir_all(t.join(p).parent().unwrap()).unwrap();
            std::fs::write(t.join(p), s).unwrap();
        };
        w(
            ".sgx/notes/a.md",
            "---\nkind: rule\ntitle: parseFile never throws\nstatus: accepted\nanchors:\n  - src/parse.ts#parseFile@3tx0d5jx\n  - src/v2/\nby: claude df3fe11b 2026-10-19\ncreated: 2026-10-19\n---\n\nA file comes back ok or skipped.\n",
        );
        w(".sgx/notes/b.md", "---\nkind: gotcha\ntitle: Old\nstatus: retired\nanchors:\n  - src/x.ts\n---\nGone.\n");
        w(".serena/memories/project_structure.md", "# Project structure\n\nsrc/ holds the agent.\n");
        w(
            "docs/adr/0001-use-postgres.md",
            "# 1. Use Postgres\n\nStatus: Accepted\n\n## Context\n\nWe need a database.\n\n## Decision\n\nWe use Postgres 16 for everything.\n\nMore detail.\n",
        );
        w("docs/adr/0002-use-mongo.md", "# 2. Use Mongo\n\n## Status\n\nSuperseded by 0001\n\n## Decision\n\nMongo.\n");
        w("docs/adr/template.md", "# Title\n");
        let s = found_sgx(&t);
        assert_eq!(s.len(), 1, "the retired note is skipped");
        assert_eq!(s[0].anchors, vec!["src/parse.ts#parseFile".to_string(), "src/v2".to_string()]);
        assert_eq!((s[0].kind.as_str(), s[0].accepted, s[0].author.as_deref()), ("rule", true, Some("claude")));
        assert!(s[0].text.starts_with("parseFile never throws\n\nA file comes back"), "{}", s[0].text);
        let m = found_serena(&t);
        assert_eq!((m.len(), m[0].anchors[0].as_str(), m[0].text.lines().next()), (1, ".", Some("Project structure")));
        let a = found_adr(&t);
        assert_eq!(a.len(), 1, "superseded records and templates are skipped: {a:?}");
        assert_eq!(
            a[0].text,
            "1. Use Postgres\n\nWe use Postgres 16 for everything.\n\nThe whole record: `docs/adr/0001-use-postgres.md`."
        );
        assert_eq!(a[0].from, "adr:docs/adr/0001-use-postgres.md");
        let _ = std::fs::remove_dir_all(&t);
    }
}
