//! Entries, one file per change under `.gittem/changes/`: reading and writing them, a first draft
//! from the semantic diff, and the check that a change has the entries it needs.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::git;

use super::{Bump, Check, DIR, Entry, Item, SemanticDiff, TYPES};

/// Read one entry file: YAML front matter between `---` lines, then the text.
pub fn parse_entry(id: &str, text: &str) -> Result<Entry> {
    let body = text.trim_start();
    let rest = body.strip_prefix("---").context("an entry starts with `---` and its front matter")?;
    let (front, after) = rest.split_once("\n---").context("front matter isn't closed with `---`")?;
    let mut e: Entry = serde_yaml_ng::from_str(front).context("front matter")?;
    e.id = id.to_string();
    e.text = after.trim_start_matches(['-']).trim().to_string();
    if !TYPES.contains(&e.kind.as_str()) {
        bail!("type `{}` is not one of {}", e.kind, TYPES.join(", "));
    }
    if e.text.is_empty() {
        bail!("no text after the front matter");
    }
    Ok(e)
}

pub fn render_entry(e: &Entry) -> String {
    let mut front = format!("type: {}\n", e.kind);
    if let Some(b) = e.breaking {
        front.push_str(&format!("breaking: {b}\n"));
    }
    if let Some(s) = &e.scope {
        front.push_str(&format!("scope: {s}\n"));
    }
    format!("---\n{front}---\n{}\n", e.text.trim())
}

/// The entries waiting for a release, oldest first; unreadable ones are reported with their file,
/// not skipped. Hidden files (an editor's, or macOS's `._name.md`) aren't entries.
pub fn entries(root: &Path) -> (Vec<Entry>, Vec<String>) {
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    let Ok(rd) = std::fs::read_dir(root.join(DIR)) else { return (ok, bad) };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|x| x == "md")
                && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
        })
        .collect();
    files.sort_by_key(|p| (std::fs::metadata(p).and_then(|m| m.modified()).ok(), p.clone()));
    for p in files {
        let id = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match std::fs::read_to_string(&p).map_err(anyhow::Error::from).and_then(|t| parse_entry(&id, &t)) {
            Ok(e) => ok.push(e),
            Err(e) => bad.push(format!("{DIR}/{id}.md: {e:#}")),
        }
    }
    (ok, bad)
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let t = out.trim_matches('-');
    t[..t.len().min(60)].trim_end_matches('-').to_string()
}

/// Write an entry for the current branch; returns its path.
pub fn add(root: &Path, e: &Entry) -> Result<PathBuf> {
    if !TYPES.contains(&e.kind.as_str()) {
        bail!("type `{}` is not one of {}", e.kind, TYPES.join(", "));
    }
    if e.text.trim().is_empty() {
        bail!("an entry needs its text");
    }
    let dir = root.join(DIR);
    std::fs::create_dir_all(&dir)?;
    let branch = git::read(root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|b| b.trim().to_string())
        .filter(|b| b != "HEAD")
        .unwrap_or_else(|| "change".into());
    let stem = if e.id.is_empty() { slug(&branch) } else { slug(&e.id) };
    let stem = if stem.is_empty() { "change".to_string() } else { stem };
    let path = std::iter::once(stem.clone())
        .chain((2..).map(|n| format!("{stem}-{n}")))
        .map(|s| dir.join(format!("{s}.md")))
        .find(|p| !p.exists())
        .unwrap();
    std::fs::write(&path, render_entry(e))?;
    Ok(path)
}

/// A first draft of an entry from what the change does; a person or agent rewrites the text.
pub fn draft(d: &SemanticDiff) -> Option<Entry> {
    let api: Vec<&Item> = d.items.iter().filter(|i| matches!(i.kind, "api" | "route" | "contract")).collect();
    if api.is_empty() {
        return None;
    }
    let breaking = api.iter().any(|i| i.bump == Bump::Major);
    let kind = if api.iter().all(|i| i.change == "removed") {
        "removed"
    } else if api.iter().all(|i| i.change == "added") {
        "added"
    } else {
        "changed"
    };
    let names: Vec<String> = api
        .iter()
        .take(6)
        .map(|i| format!("`{}`", i.name.trim_start_matches("http:").trim_start_matches("graphql:")))
        .collect();
    let more = if api.len() > 6 { format!(" and {} more", api.len() - 6) } else { String::new() };
    let verb = match kind {
        "added" => "Added",
        "removed" => "Removed",
        _ => "Changed",
    };
    Some(Entry {
        id: String::new(),
        kind: kind.into(),
        breaking: breaking.then_some(true),
        scope: None,
        text: format!("{verb} {}{more}.", names.join(", ")),
    })
}

/// Does the change have the entries its semantic diff asks for? Changes inside the code need none;
/// a new or changed public surface needs one; a breaking change needs one marked breaking (or of
/// type `removed`).
pub fn check(root: &Path, d: &SemanticDiff) -> Check {
    let (all, bad) = entries(root);
    let mut mine: BTreeSet<String> = BTreeSet::new();
    if let Some(sha) = &d.base_sha {
        if let Some(o) = git::read(root, &["diff", "--name-only", "-z", sha.as_str(), "--", DIR]) {
            mine.extend(o.split('\0').filter(|x| !x.is_empty()).map(str::to_string));
        }
        if let Some(o) = git::read(root, &["ls-files", "-z", "--others", "--exclude-standard", "--", DIR]) {
            mine.extend(o.split('\0').filter(|x| !x.is_empty()).map(str::to_string));
        }
    }
    let entries: Vec<Entry> = all.into_iter().filter(|e| mine.contains(&format!("{DIR}/{}.md", e.id))).collect();
    let mut problems: Vec<String> = bad;
    let surface = d.items.iter().any(|i| matches!(i.kind, "api" | "route" | "contract" | "migration"));
    if surface && entries.is_empty() {
        problems.push("the change adds to or changes the public surface but has no changelog entry".into());
    }
    // A change that can break callers needs someone to say whether it does.
    if d.bump == Bump::Major
        && !entries.is_empty()
        && !entries.iter().any(|e| e.breaking.is_some() || e.kind == "removed")
    {
        let first = d
            .items
            .iter()
            .find(|i| i.bump == Bump::Major)
            .map(|i| format!("{} {} `{}`", i.change, i.kind, i.name))
            .unwrap_or_default();
        problems.push(format!("the change can break callers ({first}): mark its entry `breaking: true`, or `breaking: false` if callers keep working"));
    }
    Check { ok: problems.is_empty(), problems, entries, draft: if surface { draft(d) } else { None } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_name_the_file_that_is_wrong_and_skip_hidden_ones() {
        let t = std::env::temp_dir().join(format!("gm-changelog-entries-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let d = t.join(DIR);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("good.md"), "---\ntype: fixed\n---\nA fix.\n").unwrap();
        std::fs::write(d.join("bad.md"), "---\ntype: nope\n---\nhi\n").unwrap();
        std::fs::write(d.join("binary.md"), [0xff, 0xfe, 0x00]).unwrap();
        // What macOS leaves next to a file copied to another filesystem.
        std::fs::write(d.join("._good.md"), [0x00, 0x05, 0x16, 0x07, 0xff]).unwrap();
        let (ok, mut bad) = entries(&t);
        bad.sort();
        assert_eq!(ok.len(), 1);
        assert_eq!(bad.len(), 2, "{bad:?}");
        assert!(bad[0].starts_with(".gittem/changes/bad.md: type `nope`"), "{bad:?}");
        assert!(bad[1].starts_with(".gittem/changes/binary.md: "), "{bad:?}");
        let _ = std::fs::remove_dir_all(&t);
    }
}
