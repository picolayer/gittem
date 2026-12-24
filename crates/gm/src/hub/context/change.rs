//! After edits: the checkers' new errors in the change, notes on code that changed, the tests
//! that use it, and, at `stop`, what the change still needs.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::inbox::inbox;
use super::notes::{stale_item, stale_notes};
use super::users::users_of;
use super::{Hub, Item, Project, Touched, count, list, within};
use crate::checks::Kind;
use crate::git;
use crate::hub::diag;
use crate::index::CodeIndex;
use crate::notes::State;
use crate::text::hash;

/// New type and lint errors in the change (vs its base), once the project's checkers have run
/// after this session's last edits (X11). The hub checks a worktree when its edits go quiet; the
/// edit itself is too early to wait for that, so the verdict comes with the session's next
/// moment. `wait`: how long to wait for a check that's due or running. Silent for a session that
/// edited nothing here.
pub(super) fn problems(hub: &Hub, root: &Path, edited: &HashMap<PathBuf, u64>, wait: Duration) -> Vec<Item> {
    let mine: Vec<(String, u64)> = edited
        .iter()
        .filter_map(|(f, t)| f.strip_prefix(root).ok().map(|r| (r.to_string_lossy().replace('\\', "/"), *t)))
        .collect();
    if mine.is_empty() || !diag::auto_enabled(root) {
        return Vec::new();
    }
    let last_edit = mine.iter().map(|x| x.1).max().unwrap_or(0);
    let started = |s: &diag::WtState| s.report.as_ref().map(|r| s.at.saturating_sub(r.ms)).unwrap_or(0);
    let deadline = Instant::now() + wait;
    let st = loop {
        let Some(s) = hub.diag.get(root) else { return Vec::new() };
        if (!s.running && s.report.is_some() && started(&s) >= last_edit) || Instant::now() >= deadline {
            break s;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let Some(r) = &st.report else { return Vec::new() };
    // Errors in files edited after the check started may already be gone.
    let since = started(&st);
    let unchecked: HashSet<&str> = mine.iter().filter(|(_, t)| *t > since).map(|(f, _)| f.as_str()).collect();
    let ours: HashSet<&str> = mine.iter().map(|(f, _)| f.as_str()).collect();
    let mut errs: Vec<&crate::diagnostics::Diag> =
        r.new.iter().filter(|d| d.severity == "error" && !unchecked.contains(d.path.as_str())).collect();
    if errs.is_empty() {
        return Vec::new();
    }
    errs.sort_by_key(|d| (!ours.contains(d.path.as_str()), d.path.clone(), d.line));
    // One error checked twice (a crate's lib and test targets) is one error.
    let mut seen = HashSet::new();
    errs.retain(|d| seen.insert((d.path.clone(), d.line, d.code.clone(), d.message.clone())));
    let n = errs.len();
    let list: Vec<String> = errs
        .iter()
        .take(5)
        .map(|d| {
            let msg: String = d.message.lines().next().unwrap_or("").chars().take(140).collect();
            format!(
                "`{}:{}` {msg} ({}{})",
                d.path,
                d.line,
                d.tool,
                if d.code.is_empty() { String::new() } else { format!(" {}", d.code) }
            )
        })
        .collect();
    let elsewhere = errs.iter().filter(|d| !ours.contains(d.path.as_str())).count();
    vec![Item {
        key: format!("problems:{}", root.display()),
        kind: "diagnostics",
        text: format!(
            "{} in the change{}: {}{}",
            count(n, "new type or lint error"),
            match elsewhere {
                0 => String::new(),
                e if e == n => format!(", in {} you didn't edit", if n == 1 { "a file" } else { "files" }),
                e => format!(" ({e} in files you didn't edit)"),
            },
            list.join("; "),
            if n > 5 { format!("; and {} more", n - 5) } else { String::new() }
        ),
        reason: "the project's own checkers ran after your last edit, compared with the base; `check_changes` lists them all".into(),
    }]
}

pub(super) fn edited(hub: &Hub, idx: &CodeIndex, root: &Path, rel: &str, touched: &[Touched], items: &mut Vec<Item>) {
    let quals: Vec<String> = touched
        .iter()
        .map(|t| match &t.container {
            Some(c) if c != &t.name => format!("{c}.{}", t.name),
            _ => t.name.clone(),
        })
        .collect();
    let v = hub.context.notes(idx, root);
    if !v.notes.is_empty() {
        for (n, r) in stale_notes(idx, root, &v, &[rel.to_string()], if quals.is_empty() { None } else { Some(&quals) })
        {
            if r.state != State::Moved {
                items.push(stale_item(&n, &r));
            }
        }
        // The edit may have written the first such place the agent sees.
        super::notes::pattern_notes(&v, (idx, root), rel, &quals, items);
    }
    let mut tests: Vec<String> = Vec::new();
    let mut what: Vec<String> = Vec::new();
    for t in touched.iter().take(3) {
        let Some(u) = users_of(idx, rel, t).filter(|u| !u.unsettled) else { continue };
        what.push(u.name.clone());
        for f in u.linked.into_iter().chain(u.by_name) {
            if crate::impact::is_test_path(&f) && !tests.contains(&f) {
                tests.push(f);
            }
        }
    }
    if what.is_empty() {
        for d in idx.dependents(rel) {
            if crate::impact::is_test_path(d) && !tests.iter().any(|t| t == d) {
                tests.push(d.to_string());
            }
        }
        what.push(rel.to_string());
    }
    if crate::impact::is_test_path(rel) {
        return;
    }
    if tests.is_empty() {
        return;
    }
    items.push(Item {
        key: format!("tests:{rel}#{}", what.join(",")),
        kind: "tests",
        text: format!(
            "{} test file{} use{} {}: {}. `gm test --affected` runs every test the change reaches",
            tests.len(),
            if tests.len() == 1 { "" } else { "s" },
            if tests.len() == 1 { "s" } else { "" },
            list(&what, 3),
            list(&tests, 5)
        ),
        reason: "you changed it".into(),
    });
}

pub(super) fn stop(
    hub: &Hub,
    p: &Project,
    idx: &Arc<CodeIndex>,
    root: &Path,
    edited: &HashMap<PathBuf, u64>,
    items: &mut Vec<Item>,
) {
    let limit = Duration::from_secs(8);
    let r1 = root.to_path_buf();
    let checks = std::thread::spawn(move || {
        within(limit, move || crate::checks::run(&r1, crate::checks::Mode::Change, None).ok())
    });
    let r2 = root.to_path_buf();
    let changelog = std::thread::spawn(move || {
        within(limit, move || {
            if !r2.join(".gittem/changes").is_dir() {
                return None;
            }
            let d = crate::changelog::diff(&r2, None, None).ok()?;
            Some(crate::changelog::check(&r2, &d))
        })
    });
    let r3 = root.to_path_buf();
    let i3 = idx.clone();
    let docs = std::thread::spawn(move || within(limit, move || crate::docs::breaks(&r3, Some(&i3), None).ok()));
    // While those run: what the change holds (for notes and messages), and the checkers' verdict on
    // the last edits, waiting a little for a check due.
    let branch = git::read_trimmed(root, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD");
    let base = crate::checks::resolve_base(root, None, None);
    let changed = crate::checks::changed_files(root, &base).unwrap_or_default();
    // Its own key: being told after an edit doesn't take it off the list before stopping.
    items.extend(problems(hub, root, edited, Duration::from_secs(6)).into_iter().map(|mut i| {
        i.key = format!("stop-{}", i.key);
        i
    }));

    if let Ok(Some(Some(r))) = checks.join() {
        // Only what this session's edits broke: the branch may hold other work, and its rules'
        // failures there are for whoever made it.
        let mine: HashSet<String> = edited
            .keys()
            .filter_map(|f| f.strip_prefix(root).ok())
            .map(|r| r.to_string_lossy().replace('\\', "/"))
            .collect();
        let failing: Vec<String> = r
            .checks
            .iter()
            .filter(|c| c.status == "fail" && c.def.severity == "error")
            .filter(|c| !matches!(c.def.kind, Kind::ChangeTogether | Kind::ContractBreaks))
            .filter_map(|c| {
                let here: Vec<_> = c.violations.iter().filter(|v| mine.contains(&v.path)).collect();
                let v = here.first()?;
                let at = format!(" ({}{}: {})", v.path, v.line.map(|l| format!(":{l}")).unwrap_or_default(), v.message);
                Some(format!(
                    "`{}`: {} violation{} in the files you edited{at}",
                    c.def.id,
                    here.len(),
                    if here.len() == 1 { "" } else { "s" }
                ))
            })
            .collect();
        // What the change must bring along, for the files this session touched.
        let owed: Vec<String> = r
            .checks
            .iter()
            .filter(|c| c.def.kind == crate::checks::Kind::ChangeTogether)
            .flat_map(|c| {
                let missing = c.violations.iter().filter(|v| mine.contains(&v.path));
                let missing = missing.map(|v| format!("`{}`: `{}`: {}", c.def.id, v.path, v.message));
                let open =
                    c.note.iter().filter(|n| c.status == "open" && mine.iter().any(|m| n.contains(&format!("`{m}`"))));
                missing.take(3).chain(open.map(|n| format!("`{}`: {n}", c.def.id))).collect::<Vec<_>>()
            })
            .collect();
        if !owed.is_empty() {
            items.push(Item {
                key: format!("owed:{:x}", hash(&owed.join("|"))),
                kind: "checks",
                text: format!("Still open for this change: {}", owed.join("; ")),
                reason: "rules in gittem.toml about what a change comes with; for an exception, \
                         `gittem-allow: <id> <reason>` in the file named"
                    .into(),
            });
        }
        // Warnings too: that no user was found here doesn't mean there is none.
        let broken: Vec<String> = r
            .contracts
            .iter()
            .filter(|c| c.open() && mine.contains(&c.path))
            .map(crate::breaking::check::message)
            .collect();
        if !broken.is_empty() && r.checks.iter().any(|c| c.def.kind == Kind::ContractBreaks && c.status == "fail") {
            let more = if broken.len() > 5 { format!("; and {} more", broken.len() - 5) } else { String::new() };
            items.push(Item {
                key: format!("stop-contracts:{:x}", hash(&broken.join("|"))),
                kind: "contract",
                text: format!(
                    "The change breaks a contract: {}{more}",
                    broken.iter().take(5).cloned().collect::<Vec<_>>().join("; ")
                ),
                reason: crate::breaking::check::MEANT.into(),
            });
        }
        if !failing.is_empty() {
            items.push(Item {
                key: format!("checks:{:x}", hash(&failing.join("|"))),
                kind: "checks",
                text: format!("Enforced rules fail on the change: {}", failing.join("; ")),
                reason: "`gm check` fails in CI; `check_changes` has every violation".into(),
            });
        }
    }
    // A change of the base's that merging this would lose. Whoever settles the conflict often isn't
    // who deleted the file, so it's asked of any session that worked on the branch.
    if !edited.is_empty()
        && let Some(d) = base.base.as_deref().and_then(|b| crate::dropped::check(root, b, None))
    {
        let asked: Vec<String> = d.files.iter().take(3).map(|f| f.ask(&d.base)).collect();
        if !asked.is_empty() {
            items.push(Item {
                key: format!("dropped:{:x}", hash(&asked.join("|"))),
                kind: "dropped",
                text: asked.join(" "),
                reason: "git doesn't ask again once the base is merged; `gm base` lists every such file".into(),
            });
        }
    }
    if let Ok(Some(Some(c))) = changelog.join()
        && !c.ok
    {
        let hint = c
            .draft
            .as_ref()
            .map(|d| format!(" A draft: \"{}\"", d.text.chars().take(200).collect::<String>()))
            .unwrap_or_default();
        items.push(Item {
            key: format!("changelog:{:x}", hash(&c.problems.join("|"))),
            kind: "changelog",
            text: format!("{}{hint}", c.problems.join(" ")),
            reason: "the change moves the public surface; the `changelog` tool or `gm changelog add` writes the entry"
                .into(),
        });
    }
    if let Ok(Some(Some(found))) = docs.join() {
        let breaks: Vec<String> = found
            .iter()
            .filter(|b| !b.fixed)
            .map(|b| {
                format!(
                    "`{}`:{} names `{}`{}",
                    b.doc,
                    b.line,
                    b.path,
                    b.renamed_to.as_ref().map(|t| format!(" (now `{t}`)")).unwrap_or_else(|| " (deleted)".into())
                )
            })
            .collect();
        if !breaks.is_empty() {
            items.push(Item {
                key: format!("docbreaks:{:x}", hash(&breaks.join("|"))),
                kind: "docs",
                text: format!(
                    "Docs reference files this change removes or renames: {}",
                    breaks.iter().take(5).cloned().collect::<Vec<_>>().join("; ")
                ),
                reason: "`gm docs check --fix` rewrites renamed ones".into(),
            });
        }
    }
    let v = hub.context.notes(idx, root);
    if !v.notes.is_empty() {
        let stale = stale_notes(idx, root, &v, &changed, None);
        for (n, r) in stale.iter().filter(|(_, r)| r.state != State::Moved).take(5) {
            // Its own key: being told after the edit doesn't take it off the list before stopping.
            let mut i = stale_item(n, r);
            i.key = format!("stop-{}", i.key);
            items.push(i);
        }
        let moved: Vec<String> = stale
            .iter()
            .filter(|(_, r)| r.state == State::Moved)
            .map(|(n, r)| format!("`{}` → `{}`", n.front.anchor, r.moved_to.as_deref().unwrap_or("?")))
            .collect();
        if !moved.is_empty() {
            items.push(Item {
                key: format!("notes-moved:{:x}", hash(&moved.join("|"))),
                kind: "note",
                text: format!(
                    "Notes whose code this change moved: {}. `gm notes check --fix` updates their anchors",
                    moved.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
                ),
                reason: "so the notes keep reaching whoever works on that code".into(),
            });
        }
    }
    if let Some(b) = branch {
        inbox(hub, p, root, &b, &changed, items);
    }
}
