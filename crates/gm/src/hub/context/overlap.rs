//! Other work on the lines a session changes, while it changes them: after an edit (by an edit
//! tool or a shell command), who else is changing the same file and whether it's the same lines;
//! before it stops, whether its base moved under those lines. And which files a shell command
//! changed, since agents often edit through the shell (`sed -i`, `perl -pi`, a script).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use super::{Hub, Item, Project, Request, canon, list, relative};
use crate::git;
use crate::gitstate;
use crate::hub::conflicts::now::{self, Now};
use crate::text::hash;

/// A look at a checkout: its HEAD, and its changed and new files with their modification times
/// and sizes. Two looks tell which files a shell command changed.
#[derive(Clone, Default, Debug)]
pub(super) struct Look {
    pub(super) head: String,
    pub(super) files: BTreeMap<String, (u64, u64)>,
}

fn stamp(path: &Path) -> (u64, u64) {
    std::fs::metadata(path)
        .map(|m| {
            let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            (t.map_or(0, |d| d.as_millis() as u64), m.len())
        })
        // Deleted: it changed once, and stays the same while it stays deleted.
        .unwrap_or((0, 0))
}

pub(super) fn look(root: &Path) -> Look {
    let status = gitstate::status(root).unwrap_or_default();
    let paths = gitstate::entries(&status).into_iter().flat_map(|e| [Some(e.path), e.old]).flatten();
    let files = paths.map(|p| (p.to_string(), stamp(&root.join(p)))).collect();
    Look { head: gitstate::head(root).unwrap_or_default(), files }
}

/// The look after an edit tool wrote `rel`: so the next shell command isn't said to have changed it.
pub(super) fn saw(root: &Path, l: &mut Look, rel: &str) {
    l.files.insert(rel.to_string(), stamp(&root.join(rel)));
}

/// Files changed between two looks: new to the list or written since, and what commits made
/// since then hold (a command that edits and commits leaves nothing in `git status`). Without an
/// earlier look: what changed since `since_ms`.
pub(super) fn changed_since(root: &Path, before: Option<&Look>, now: &Look, since_ms: u64) -> Vec<String> {
    let Some(before) = before else {
        if since_ms == 0 {
            return vec![];
        }
        return now.files.iter().filter(|(_, (t, _))| *t >= since_ms).map(|(f, _)| f.clone()).collect();
    };
    let mut out: Vec<String> =
        now.files.iter().filter(|(f, v)| before.files.get(*f) != Some(*v)).map(|(f, _)| f.clone()).collect();
    if !before.head.is_empty() && before.head != now.head {
        for f in committed(root, &before.head, &now.head) {
            // Seen as it is now at the last look, and committed since: not a new change.
            let seen = before.files.get(&f) == Some(&stamp(&root.join(&f)));
            if !seen && !out.contains(&f) && !now.files.contains_key(&f) {
                out.push(f);
            }
        }
    }
    out
}

/// What the checkout's own commits from `old` to `new` hold: only when HEAD got there by
/// committing (not a pull, a rebase or a checkout, which bring in others' changes).
fn committed(root: &Path, old: &str, new: &str) -> Vec<String> {
    let log = git::read(root, &["reflog", "-n", "20", "--format=%H %gs", "HEAD"]).unwrap_or_default();
    let mut reached = false;
    for line in log.lines() {
        let (h, what) = line.split_once(' ').unwrap_or((line, ""));
        if h == old {
            reached = true;
            break;
        }
        let own =
            what.starts_with("commit:") || what.starts_with("commit (amend)") || what.starts_with("commit (initial)");
        if !own {
            return vec![];
        }
    }
    if !reached {
        return vec![];
    }
    git::read(root, &["diff", "--name-only", "--no-renames", "-z", old, new])
        .unwrap_or_default()
        .split('\0')
        .filter(|f| !f.is_empty())
        .map(String::from)
        .collect()
}

/// The files the checkout changed since the session's last look, recorded as its edits; the
/// look is taken again. At `session_start`, only the look (what was there is an earlier
/// session's); after an edit tool's write, the file is marked seen, not changed.
pub(super) fn shell_edits(hub: &Hub, req: &Request, root: &Path) -> Vec<String> {
    let Some(s) = req.session.as_deref().filter(|s| !s.is_empty()) else { return vec![] };
    if req.moment == "edited" {
        let rel = req.path.as_deref().and_then(|f| relative(root, f));
        if let (Some(rel), Some(l)) =
            (rel, hub.context.sessions.lock().unwrap().get_mut(s).and_then(|ss| ss.looks.get_mut(root)))
        {
            saw(root, l, &rel);
        }
        return vec![];
    }
    // A `cat` or a `grep` that failed changed nothing: no need to ask git.
    if req.moment == "failed" && req.command.as_deref().is_some_and(crate::context_cli::only_reads) {
        return vec![];
    }
    // git runs outside the lock.
    let now = look(root);
    let (before, since) = {
        let sessions = hub.context.sessions.lock().unwrap();
        sessions.get(s).map_or((None, 0), |ss| (ss.looks.get(root).cloned(), ss.started_at))
    };
    let changed =
        if req.moment == "session_start" { vec![] } else { changed_since(root, before.as_ref(), &now, since) };
    let mut sessions = hub.context.sessions.lock().unwrap();
    let ss = sessions.entry(s.to_string()).or_default();
    let clean = |f: &&String| before.as_ref().is_some_and(|b| !b.files.contains_key(*f)) && now.files.contains_key(*f);
    ss.clean_before.retain(|f| !f.starts_with(root));
    ss.clean_before.extend(changed.iter().filter(clean).map(|f| root.join(f)));
    ss.looks.insert(root.to_path_buf(), now);
    let at = crate::sysdetect::now_ms();
    for f in &changed {
        ss.edited.insert(root.join(f), at);
    }
    changed
}

/// Before a command works in a checkout the session wasn't in yet: how it is now, so what others
/// changed there isn't taken for the command's.
pub(super) fn before(hub: &Hub, req: &Request, root: &Path) {
    let Some(s) = req.session.as_deref().filter(|s| !s.is_empty()) else { return };
    if hub.context.sessions.lock().unwrap().get(s).is_some_and(|ss| ss.looks.contains_key(root)) {
        return;
    }
    let now = look(root);
    let mut sessions = hub.context.sessions.lock().unwrap();
    sessions.entry(s.to_string()).or_default().looks.entry(root.to_path_buf()).or_insert(now);
}

/// After an edit to `rels`: other work in flight on the same files, from the conflict report.
/// Said once per file and set of others, and again when their overlap turns into the same lines.
pub(super) fn in_flight(hub: &Hub, p: &Project, root: &Path, rels: &[String], items: &mut Vec<Item>) {
    let Some(r) = hub.conflicts.lock().unwrap().get(&p.id).cloned() else { return };
    let me = canon(root);
    let is_me = |id: &str| canon(Path::new(id)) == me;
    let work: HashMap<&str, &crate::hub::conflicts::Work> = r.work.iter().map(|w| (w.id.as_str(), w)).collect();
    for rel in rels.iter().take(5) {
        let Some(ids) = r.in_flight.get(rel) else { continue };
        let mut others: Vec<String> = Vec::new();
        let mut same_lines: Vec<String> = Vec::new();
        // The report is from before this edit: where it has no shared lines, compare now.
        let ask: Vec<&str> = ids.iter().filter(|i| !is_me(i)).map(String::as_str).collect();
        let now = now::compare(&p.id, root, rel, &ask);
        let mut unsure = false;
        for id in ids.iter().filter(|i| !is_me(i)) {
            let Some(w) = work.get(id.as_str()) else { continue };
            let who = match w.pr {
                Some(n) => format!("`{}` (PR #{n})", w.label),
                None if w.kind == "worktree" => format!("`{}` (in `{}`)", w.label, w.id),
                None => format!("`{}`", w.label),
            };
            // Where the report already compares the two: the lines, or that it's elsewhere in the file.
            let fo = r
                .overlaps
                .iter()
                .filter(|o| (is_me(&o.a) && o.b == *id) || (is_me(&o.b) && o.a == *id))
                .find_map(|o| o.files.iter().find(|f| f.path == *rel).map(|f| (o, f)));
            match fo {
                Some((o, f)) if matches!(f.kind, "lines" | "rebase" | "added" | "whole") => {
                    let at = f
                        .ranges
                        .first()
                        .map(|g| {
                            let (mine, theirs) =
                                if is_me(&o.a) { ((g[0], g[1]), (g[2], g[3])) } else { ((g[2], g[3]), (g[0], g[1])) };
                            format!(" (lines {} yours, {} theirs)", span(mine), span(theirs))
                        })
                        .unwrap_or_default();
                    let what = match f.kind {
                        "added" => "adds it too, differently".to_string(),
                        "whole" => "changes it too, and git can't merge this file".to_string(),
                        _ => format!("changes the same lines{at}"),
                    };
                    same_lines.push(format!("{who} {what}"));
                }
                _ => match now.get(id.as_str()) {
                    Some(Now::Lines([a, b, c, d])) => same_lines.push(format!(
                        "{who} changes the same lines (lines {} yours, {} theirs)",
                        span((*a, *b)),
                        span((*c, *d))
                    )),
                    known => {
                        unsure |= known.is_none();
                        others.push(who);
                    }
                },
            }
        }
        if same_lines.is_empty() && others.is_empty() {
            continue;
        }
        let mut parts = same_lines.clone();
        if !others.is_empty() {
            parts.push(format!("{} {} it too", some(&others, 3), if others.len() == 1 { "changes" } else { "change" }));
        }
        let lines = !same_lines.is_empty();
        let mut who: Vec<&String> = ids.iter().filter(|i| !is_me(i)).collect();
        who.sort();
        items.push(Item {
            key: format!("inflight:{rel}:{}:{:x}", if lines { "lines" } else { "file" }, hash(&format!("{who:?}"))),
            kind: "overlap",
            text: format!("Other work in flight on `{rel}`: {}.", parts.join("; ")),
            reason: if lines {
                "whichever merges second has the conflict: agree who goes first, keep your change to those lines small, or build on theirs; the `conflicts` tool has the lines".into()
            } else if unsure {
                "whether it reaches your lines isn't compared yet: the `conflicts` tool says".into()
            } else {
                "it merges cleanly so far; the `conflicts` tool says when it reaches your lines".into()
            },
        });
    }
}

/// Teammates' work on `rels`, the files a prompt names or an edit just changed, from what their hubs share. Their
/// diffs stay on their machines, so this says which file, not which lines.
pub(super) fn teammates(hub: &Hub, p: &Project, rels: &[String], items: &mut Vec<Item>) {
    let Some(repo) = hub.team.repo_of(p) else { return };
    let report = hub.conflicts.lock().unwrap().get(&p.id).cloned();
    for rel in rels.iter().take(5) {
        // Branches this hub compares itself are in its own report, with the lines.
        let known: Vec<&str> = report.as_ref().map_or(vec![], |r| {
            let ids = r.in_flight.get(rel).map_or(&[][..], |v| &v[..]);
            r.work.iter().filter(|w| ids.contains(&w.id)).map(|w| w.label.as_str()).collect()
        });
        let work: Vec<_> = crate::hub::team::changing(hub, &repo, rel)
            .into_iter()
            .filter(|(_, w)| w.branch.as_ref().is_none_or(|b| !known.contains(&b.as_str())))
            .collect();
        items.extend(teammates_item(rel, &work));
    }
}

fn teammates_item(rel: &str, work: &[(String, crate::hub::team::WorkItem)]) -> Option<Item> {
    if work.is_empty() {
        return None;
    }
    let who: Vec<String> = work
        .iter()
        .map(|(user, w)| {
            let branch = w.branch.as_deref().unwrap_or("a detached checkout");
            match w.pr {
                Some(n) => format!("{user} on `{branch}` (PR #{n})"),
                None => format!("{user} on `{branch}`"),
            }
        })
        .collect();
    Some(Item {
        key: format!("teammates:{rel}:{:x}", hash(&who.join("|"))),
        kind: "overlap",
        text: format!("Teammates are changing `{rel}` on their own machines: {}.", some(&who, 3)),
        reason: "their hubs share which files, not the lines: look at their branch or pull request if it's pushed, and settle who goes first with `send_message`".into(),
    })
}

/// Other work in flight that adds a definition of a name this checkout's change adds too, in the
/// same folder: after an edit to one of `rels` (where this checkout's definition is), or, with
/// None, any.
pub(super) fn twins(hub: &Hub, p: &Project, root: &Path, rels: Option<&[String]>, items: &mut Vec<Item>) {
    let Some(r) = hub.conflicts.lock().unwrap().get(&p.id).cloned() else { return };
    let me = canon(root);
    let is_me = |id: &str| canon(Path::new(id)) == me;
    for t in r.twins.iter().take(20) {
        let (mine, other, theirs) = if is_me(&t.a) {
            (&t.a_at, &t.b, &t.b_at)
        } else if is_me(&t.b) {
            (&t.b_at, &t.a, &t.a_at)
        } else {
            continue;
        };
        let file = mine.rsplit_once(':').map_or(mine.as_str(), |(f, _)| f);
        if rels.is_some_and(|rels| !rels.iter().any(|r| r == file)) {
            continue;
        }
        items.push(Item {
            key: format!("twin:{}:{other}", t.name),
            kind: "overlap",
            text: format!(
                "{} also adds `{}`, at `{theirs}`; yours is at `{mine}`. Whichever merges second defines it twice: use one, and agree which.",
                who(&r, other),
                t.name
            ),
            reason: "two definitions of one name don't build in one package, or leave two copies to drift apart; the `conflicts` tool lists them".into(),
        });
    }
}

/// Another migration in the place of one this checkout adds: in other work in flight (from the
/// conflict report), after an edit to one of `rels` or, with None, any; in the base, read now.
pub(super) fn migrations(hub: &Hub, p: &Project, root: &Path, rels: Option<&[String]>, items: &mut Vec<Item>) {
    let about = |path: &str| rels.is_none_or(|rels| rels.iter().any(|r| r == path));
    let mut say = |f: &crate::migrations::Fork, other: &str, merged: bool| {
        if about(&f.mine) {
            items.push(Item {
                key: format!("migration:{}:{}", f.mine, f.theirs),
                kind: "overlap",
                text: f.say(other, merged),
                reason: "each branch passes CI on its own; the `conflicts` tool lists these".into(),
            });
        }
    };
    if rels.is_none_or(|rels| rels.iter().any(|r| crate::migrations::candidate(r)))
        && let Some(base) = crate::branches::base(root)
    {
        for f in crate::migrations::against_base(root, &base.name).iter().take(3) {
            say(f, &format!("`{}`", base.name), true);
        }
    }
    let Some(r) = hub.conflicts.lock().unwrap().get(&p.id).cloned() else { return };
    let me = canon(root);
    for c in r.migrations.iter().filter(|c| c.b.is_some()).take(20) {
        if let Some((f, Some(other))) = c.seen_by(&|id| canon(Path::new(id)) == me) {
            say(f, &who(&r, other), false);
        }
    }
}

/// A piece of work as a sentence names it.
fn who(r: &crate::hub::conflicts::ConflictReport, id: &str) -> String {
    r.work.iter().find(|w| w.id == id).map_or_else(
        || format!("`{id}`"),
        |w| match w.pr {
            Some(n) => format!("`{}` (PR #{n})", w.label),
            None if w.kind == "worktree" => format!("`{}` (in `{}`)", w.label, w.id),
            None => format!("`{}`", w.label),
        },
    )
}

/// The first `n`, which name their branches in backticks already.
fn some(v: &[String], n: usize) -> String {
    let more = if v.len() > n { format!(" and {} more", v.len() - n) } else { String::new() };
    format!("{}{more}", v.iter().take(n).cloned().collect::<Vec<_>>().join(", "))
}

fn span((a, b): (u32, u32)) -> String {
    if a == b { a.to_string() } else { format!("{a}–{b}") }
}

/// Before a stop: the base moved under the change. Merging it conflicts, so the session brings
/// the branch up to date now, while the change is fresh, rather than whoever merges it later.
pub(super) fn base_moved(root: &Path, items: &mut Vec<Item>) {
    let Some(b) = crate::hub::conflicts::base_moved(root) else { return };
    let dirty =
        git::read_trimmed(root, &["status", "--porcelain", "--untracked-files=no"]).is_some_and(|o| !o.is_empty());
    let files: Vec<String> = b.files.iter().map(|f| format!("`{f}`")).collect();
    items.push(Item {
        key: format!("base-moved:{}:{:x}", &b.base_sha[..b.base_sha.len().min(12)], hash(&b.files.join("|"))),
        kind: "base",
        text: format!(
            "`{}` moved {} since this branch started and changed the same lines as your change in {}: merging it conflicts. Bring the branch up to date now: `git rebase{} {}` (fetch first if it's a remote branch), resolve, rerun the tests and commit.",
            b.base,
            if b.behind == 1 { "1 commit".to_string() } else { format!("{} commits", b.behind) },
            list(&files, 5),
            if dirty { " --autostash" } else { "" },
            b.base,
        ),
        reason: "the conflict is this change's to resolve either way; now it doesn't wait for review or CI".into(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_teammates_on_a_file() {
        let w = |branch: &str, pr| crate::hub::team::WorkItem { branch: Some(branch.into()), pr, ..Default::default() };
        assert!(teammates_item("a.rs", &[]).is_none());
        let one = teammates_item("a.rs", &[("ann".into(), w("fix/x", Some(7)))]).unwrap();
        assert!(one.text.ends_with("machines: ann on `fix/x` (PR #7)."), "{}", one.text);
        // Said again only when who is on it changes.
        let two = teammates_item("a.rs", &[("ann".into(), w("fix/x", Some(7))), ("bob".into(), w("y", None))]).unwrap();
        assert_ne!(one.key, two.key);
    }

    fn repo() -> (std::path::PathBuf, impl Fn(&[&str])) {
        let t = std::env::temp_dir().join(format!("gm-overlap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&t).unwrap();
        let dir = t.clone();
        let git = move |a: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "commit.gpgsign=false"])
                .args(a)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {a:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-q", "-b", "main"]);
        (t, git)
    }

    fn lines(n: usize, changed: Option<(usize, &str)>) -> String {
        (1..=n)
            .map(|i| match changed {
                Some((at, s)) if at == i => format!("{s}\n"),
                _ => format!("line {i}\n"),
            })
            .collect()
    }

    /// A command that edits files (`perl -pi`, a script) and one that edits and commits are both
    /// seen; one that moves HEAD to others' commits isn't the session's change.
    #[test]
    fn tells_what_a_shell_command_changed() {
        let (t, git) = repo();
        std::fs::write(t.join("a.go"), lines(10, None)).unwrap();
        std::fs::write(t.join("b.go"), lines(10, None)).unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-qm", "init"]);
        let l0 = look(&t);
        assert!(changed_since(&t, Some(&l0), &look(&t), 0).is_empty());

        std::fs::write(t.join("a.go"), lines(10, Some((5, "edited")))).unwrap();
        let l1 = look(&t);
        assert_eq!(changed_since(&t, Some(&l0), &l1, 0), vec!["a.go"]);

        // Edit b, commit both: a was seen already, b is new.
        std::fs::write(t.join("b.go"), lines(10, Some((2, "edited")))).unwrap();
        git(&["commit", "-qam", "both"]);
        let l2 = look(&t);
        assert!(l2.files.is_empty());
        assert_eq!(changed_since(&t, Some(&l1), &l2, 0), vec!["b.go"]);

        // Back to the first commit: not something this session wrote.
        git(&["reset", "-q", "--hard", "HEAD~1"]);
        assert!(changed_since(&t, Some(&l2), &look(&t), 0).is_empty());

        // Without an earlier look: what changed since the session started.
        std::fs::write(t.join("c.go"), "new\n").unwrap();
        let l3 = look(&t);
        assert_eq!(changed_since(&t, None, &l3, 1), vec!["c.go"]);
        assert!(changed_since(&t, None, &l3, 0).is_empty());
        std::fs::remove_dir_all(&t).ok();
    }

    /// The base changed the lines the change changes: say so before stopping, with the command.
    /// Other lines of the same file merge cleanly and say nothing.
    #[test]
    fn says_when_the_base_moved_under_the_change() {
        let (t, git) = repo();
        std::fs::write(t.join("a.go"), lines(30, None)).unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-qm", "init"]);
        git(&["checkout", "-qb", "feature"]);
        git(&["checkout", "-q", "main"]);
        std::fs::write(t.join("a.go"), lines(30, Some((5, "main's line")))).unwrap();
        git(&["commit", "-qam", "main moves"]);
        git(&["checkout", "-q", "feature"]);

        let mut items = Vec::new();
        std::fs::write(t.join("a.go"), lines(30, Some((25, "far away")))).unwrap();
        base_moved(&t, &mut items);
        assert!(items.is_empty(), "{items:?}");

        std::fs::write(t.join("a.go"), lines(30, Some((5, "mine")))).unwrap();
        base_moved(&t, &mut items);
        let [i] = items.as_slice() else { panic!("{items:?}") };
        assert_eq!(i.kind, "base");
        assert!(i.text.starts_with("`main` moved 1 commit since this branch started"), "{}", i.text);
        assert!(i.text.contains("`a.go`") && i.text.contains("`git rebase --autostash main`"), "{}", i.text);

        // Committed, the same.
        git(&["commit", "-qam", "mine"]);
        let mut items = Vec::new();
        base_moved(&t, &mut items);
        assert!(items[0].text.contains("`git rebase main`"), "{items:?}");
        std::fs::remove_dir_all(&t).ok();
    }

    /// An agent that edits through the shell is heard as one that edits with an edit tool: what
    /// it changed counts at stop, which says the base moved under its lines. Other work on the
    /// lines it edits is said after the edit.
    #[test]
    fn hears_edits_made_through_the_shell() {
        let t = std::env::temp_dir().join(format!("gm-ctxshell-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&t).unwrap();
        let lines = |at: usize, s: &str| -> String {
            (1..=30).map(|i| if i == at { format!("{s}\n") } else { format!("x{i} = {i}\n") }).collect()
        };
        std::fs::write(t.join("app.py"), lines(0, "")).unwrap();
        let git = |a: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&t)
                .args(["-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "commit.gpgsign=false"])
                .args(a)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {a:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "-A"]);
        git(&["commit", "-qm", "init"]);
        git(&["checkout", "-qb", "feature"]);
        git(&["checkout", "-q", "main"]);
        std::fs::write(t.join("app.py"), lines(5, "x5 = 'main'")).unwrap();
        git(&["commit", "-qam", "main moves"]);
        git(&["checkout", "-q", "feature"]);
        let hub = Hub::new("t".into(), "tok".into(), None);
        let p = hub.add_project(t.to_str().unwrap(), None, true).unwrap();
        hub.reindex_project(&p).unwrap();
        let root = t.canonicalize().unwrap();
        let ask = |moment: &str, session: &str, path: Option<&str>| {
            crate::hub::context::answer(
                &hub,
                &Request {
                    moment: moment.into(),
                    session: Some(session.into()),
                    cwd: Some(root.to_string_lossy().into()),
                    path: path.map(|f| root.join(f).to_string_lossy().into_owned()),
                    command: Some("perl -pi -e 's/x5 = 5/x5 = 50/' app.py".into()),
                    ..Default::default()
                },
            )
        };

        // A session that only reads has nothing to finish.
        ask("session_start", "reader", None);
        assert!(ask("stop", "reader", None).block.is_none());

        ask("session_start", "s1", None);
        std::fs::write(t.join("app.py"), lines(5, "x5 = 50")).unwrap();
        ask("did", "s1", None);
        let stop = ask("stop", "s1", None);
        let block = stop.block.unwrap_or_default();
        assert!(block.contains("`main` moved 1 commit since this branch started"), "{block}");
        assert!(block.contains("`git rebase --autostash main`"), "{block}");

        // Another agent's worktree changes the same lines: said after the edit, once.
        let me = root.to_string_lossy().into_owned();
        let work = |id: &str, label: &str| crate::hub::conflicts::Work {
            id: id.into(),
            kind: "worktree",
            label: label.into(),
            ..Default::default()
        };
        hub.set_conflicts(
            &p.id,
            crate::hub::conflicts::ConflictReport {
                work: vec![work(&me, "feature"), work("/elsewhere/other", "other-agent")],
                in_flight: [("app.py".to_string(), vec![me.clone(), "/elsewhere/other".into()])].into(),
                overlaps: vec![crate::hub::conflicts::Overlap {
                    a: me.clone(),
                    b: "/elsewhere/other".into(),
                    risk: "high",
                    files: vec![crate::hub::conflicts::FileOverlap {
                        path: "app.py".into(),
                        kind: "lines",
                        ranges: vec![[5, 5, 4, 6]],
                    }],
                }],
                twins: vec![crate::hub::conflicts::breaks::Twin {
                    a: "/elsewhere/other".into(),
                    b: me.clone(),
                    name: "parse_rows".into(),
                    a_at: "app.py:9".into(),
                    b_at: "app.py:5".into(),
                }],
                ..Default::default()
            },
        );
        let ed = ask("edited", "s2", Some("app.py"));
        assert!(
            ed.text.contains(
                "Other work in flight on `app.py`: `other-agent` (in `/elsewhere/other`) changes the same lines (lines 5 yours, 4–6 theirs)."
            ),
            "{}",
            ed.text
        );
        assert!(
            ed.text.contains(
                "`other-agent` (in `/elsewhere/other`) also adds `parse_rows`, at `app.py:9`; yours is at `app.py:5`."
            ),
            "{}",
            ed.text
        );
        let again = ask("edited", "s2", Some("app.py")).text;
        assert!(!again.contains("Other work in flight") && !again.contains("also adds"), "once: {again}");
        std::fs::remove_dir_all(&t).ok();
    }
}
