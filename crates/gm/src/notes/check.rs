//! A note on a pattern as a rule `gm check` enforces: a draft for `.gittem/checks.yaml`. It is
//! printed, or written there turned off: it enforces nothing until someone turns it on in a
//! change that's reviewed like any other.

use std::path::Path;

use anyhow::{Result, bail};
use serde::Serialize;

use super::{Anchor, DIR, How, Note, Places};
use crate::checks::{self, CONFIG_PATH};
use crate::index::Lang;

#[derive(Debug, Clone, Serialize)]
pub struct Proposal {
    pub id: String,
    /// One item of the `checks:` list.
    pub yaml: String,
    /// What breaks it today.
    pub violations: usize,
    pub files: usize,
    pub advice: String,
    /// Whether it was written to `.gittem/checks.yaml`, turned off.
    pub written: bool,
}

/// Draft the check of a note, see what breaks it today, and with `write` add it, turned off.
/// `places` is where the note's pattern matches.
pub fn propose(root: &Path, note: &Note, places: &Places, write: bool) -> Result<Proposal> {
    let Anchor::Pattern(p) = note.anchor() else {
        bail!(
            "only a note on a pattern (`code:`, `text:` or `regex:`) can become a check; `{}` is on `{}`",
            note.id,
            note.front.anchor
        );
    };
    let config = root.join(CONFIG_PATH);
    let now = std::fs::read_to_string(&config).unwrap_or_default();
    let cfg = checks::parse(&now);
    let source = format!("{DIR}/{}.md", note.id);
    if let Some(c) = cfg.checks.iter().find(|c| c.source.as_deref() == Some(&source)) {
        let off = if c.enabled { "" } else { ", turned off: `enabled: true` turns it on" };
        bail!("`{}` in {CONFIG_PATH} is this note's check already{off}", c.id);
    }
    if !cfg.errors.is_empty() {
        bail!("{CONFIG_PATH} has errors: `gm check` shows them. Fix those first");
    }
    let taken = |id: &str| cfg.checks.iter().any(|c| c.id == id);
    // Note ids carry the note's first words: whole ones, up to 40 characters.
    let short: String = note.id.chars().take(41).collect();
    let mut id = match short.rsplit_once('-') {
        Some((words, _)) if short.len() > 40 => words.to_string(),
        _ => note.id.chars().take(40).collect(),
    };
    let base = id.clone();
    for n in 2.. {
        if !taken(&id) {
            break;
        }
        id = format!("{base}-{n}");
    }
    let q = checks::suggest::q;
    let (kind, mut body) = match p.how {
        How::Text => ("forbid_pattern", vec![("pattern", q(&regex::escape(&p.pattern)))]),
        How::Regex => ("forbid_pattern", vec![("pattern", q(&p.pattern))]),
        How::Code => {
            let langs = languages(p.within.as_deref(), places)?;
            ("code", vec![("language", langs), ("rule", format!("{{ pattern: {} }}", q(&p.pattern)))])
        }
    };
    body.extend(p.within.as_ref().map(|g| ("paths", q(g))));
    if kind == "forbid_pattern" {
        // The notes name the pattern themselves.
        body.push(("except", q(&format!("{DIR}/**"))));
    }
    let text = note.text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut yaml = checks::suggest::item(&id, &note.title(), kind, &body, Some(&source));
    if text != note.title() {
        yaml.push_str(&format!("  message: {}\n", q(&text)));
    }

    // Run once as it would be when turned on.
    let on = checks::parse(&format!("checks:\n{yaml}"));
    if let Some(e) = on.errors.first() {
        bail!("this pattern doesn't make a check: {}", e.message);
    }
    let run = checks::run_config(root, &on, checks::Mode::Tree, None, None);
    let c = run.checks.first();
    let (violations, files) = c.map_or((0, 0), |c| {
        let files: std::collections::BTreeSet<&str> = c.violations.iter().map(|v| v.path.as_str()).collect();
        (c.violation_count, files.len())
    });
    let advice = checks::suggest::advice(&id, violations);
    if write {
        let off = format!("{yaml}  enabled: false\n");
        let new = insert(&now, &off);
        let then = checks::parse(&new);
        let there = then.checks.iter().any(|c| c.id == id && !c.enabled);
        if !then.errors.is_empty() || !there || then.checks.len() != cfg.checks.len() + 1 {
            bail!("couldn't add it to {CONFIG_PATH} as it's written; paste it under `checks:` yourself:\n{off}");
        }
        std::fs::create_dir_all(config.parent().unwrap_or(root))?;
        std::fs::write(&config, new)?;
    }
    Ok(Proposal { id, yaml, violations, files, advice, written: write })
}

/// The languages a code rule is for: the glob's, else those of the files that have the pattern.
fn languages(within: Option<&str>, places: &Places) -> Result<String> {
    let mut names: Vec<&str> = match within.and_then(|g| Lang::from_path(Path::new(g))) {
        Some(l) => vec![l.name()],
        None => places.paths.iter().filter_map(|p| Lang::from_path(Path::new(p))).map(|l| l.name()).collect(),
    };
    names.sort_unstable();
    names.dedup();
    match names.as_slice() {
        [] => bail!(
            "nothing matches the pattern now, so its language isn't known: end the note's anchor with one, as in ` in **/*.py`"
        ),
        [one] => Ok(one.to_string()),
        all => Ok(format!("[{}]", all.join(", "))),
    }
}

/// Add an item at the end of the `checks:` list, leaving the rest of the file as it is.
fn insert(text: &str, item: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let Some(start) = lines.iter().position(|l| l.starts_with("checks:")) else {
        let head = if text.trim().is_empty() { "version: 1\n".into() } else { format!("{}\n", text.trim_end()) };
        let item: String = item.lines().map(|l| format!("  {l}\n")).collect();
        return format!("{head}\nchecks:\n{item}");
    };
    let indent = |l: &str| l.len() - l.trim_start().len();
    let first = lines[start + 1..].iter().find(|l| l.trim_start().starts_with("- "));
    let pad = " ".repeat(first.map_or(2, |l| indent(l)));
    // The next top-level key ends the list; blank lines and comments before it are its own.
    let next = (start + 1..lines.len()).find(|&i| {
        let l = lines[i];
        !l.trim().is_empty() && indent(l) == 0 && !l.starts_with(['-', '#'])
    });
    let mut end = next.unwrap_or(lines.len());
    while end > start + 1 && (lines[end - 1].trim().is_empty() || lines[end - 1].starts_with('#')) {
        end -= 1;
    }
    let mut out: Vec<String> = lines[..end].iter().map(|l| l.to_string()).collect();
    if let Some(l) = out.get_mut(start).filter(|l| l.trim_end() == "checks: []") {
        *l = "checks:".into();
    }
    if first.is_some() {
        out.push(String::new());
    }
    out.extend(item.lines().map(|l| format!("{pad}{l}")));
    out.extend(lines[end..].iter().map(|l| l.to_string()));
    out.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::{Pattern, parse_note};

    fn propose_in(t: &Path, anchor: &str, write: bool) -> Result<Proposal> {
        let n = parse_note(
            "no-now",
            &format!("---\nanchor: '{anchor}'\nkind: rule\n---\nUse `utc_now()`.\n\nIt's local time.\n"),
        )?;
        // As it is on disk, where the note has its own pattern in it.
        std::fs::create_dir_all(t.join(DIR))?;
        std::fs::write(t.join(DIR).join("no-now.md"), format!("---\nanchor: '{anchor}'\n---\nUse `utc_now()`.\n"))?;
        let places = match n.anchor() {
            Anchor::Pattern(p) => p.matcher()?.everywhere(t),
            _ => Places::default(),
        };
        propose(t, &n, &places, write)
    }

    #[test]
    fn a_note_becomes_a_check_that_waits_for_a_person() {
        let t = std::env::temp_dir().join(format!("gm-note-check-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(t.join("src")).unwrap();
        std::fs::write(t.join("src/a.py"), "x = datetime.now()\ny = 1\nz = datetime.now( )\n").unwrap();
        crate::git::run(&t, &["init", "-q", "-b", "main"]).unwrap();
        let p = propose_in(&t, "code: datetime.now() in src/**", false).unwrap();
        assert_eq!((p.violations, p.files, p.written), (2, 1, false));
        assert!(
            p.yaml.contains("language: python") && p.yaml.contains("source: '.gittem/notes/no-now.md'"),
            "{}",
            p.yaml
        );
        assert!(!t.join(CONFIG_PATH).exists());

        std::fs::create_dir_all(t.join(".gittem")).unwrap();
        let before =
            "# Ours\nchecks:\n    - id: no-now\n      kind: max_lines\n      max: 9 # few\n\n# The base\nbase: main\n";
        std::fs::write(t.join(CONFIG_PATH), before).unwrap();
        let p = propose_in(&t, "code: datetime.now() in src/**", true).unwrap();
        assert_eq!(p.id, "no-now-2");
        let text = std::fs::read_to_string(t.join(CONFIG_PATH)).unwrap();
        assert!(
            text.starts_with("# Ours\nchecks:\n    - id: no-now\n") && text.ends_with("\n# The base\nbase: main\n"),
            "{text}"
        );
        let run = checks::run(&t, checks::Mode::Tree, None).unwrap();
        assert_eq!(run.checks.iter().find(|c| c.def.id == p.id).unwrap().status, "disabled");
        assert!(propose_in(&t, "code: datetime.now() in src/**", true).unwrap_err().to_string().contains("already"));
        // Turned on, it finds them.
        std::fs::write(t.join(CONFIG_PATH), text.replace("enabled: false", "enabled: true")).unwrap();
        let run = checks::run(&t, checks::Mode::Tree, None).unwrap();
        assert_eq!(run.checks.iter().find(|c| c.def.id == p.id).unwrap().violation_count, 2);

        std::fs::remove_file(t.join(CONFIG_PATH)).unwrap();
        assert_eq!(propose_in(&t, "text: now( )", true).unwrap().violations, 1);
        for (bad, why) in [("src/a.py", "only a note on a pattern"), ("code: nowhere()", "language")] {
            std::fs::remove_file(t.join(CONFIG_PATH)).ok();
            assert!(propose_in(&t, bad, false).unwrap_err().to_string().contains(why), "{bad}");
        }
        std::fs::remove_dir_all(&t).unwrap();
        assert_eq!(Pattern::parse("text: a").unwrap().how, How::Text);
    }
}
