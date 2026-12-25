//! What needs the person, read from what the hub holds in memory: no request to GitHub and no
//! git command is made for it, except to look every ten minutes whether what agents left behind
//! is still there.
//!
//! "Yours" is a pull request opened by the login the hub reads GitHub with. When a GitHub App
//! reads it, or for a branch without one, it is a branch checked out on this machine.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use super::{DAY, Found, Kind, Need, Priority};
use crate::forge::{ChangeRequest, ForgeView, PipelineRun};
use crate::hub::SharedHub;
use crate::hub::projects::Project;
use crate::hub::worktrees::Worktree;
use crate::text::urlencode;

const MINUTE: u64 = 60_000;
/// How long a node is away before it is news: it reconnects by itself after a sleep or a restart.
const AWAY: u64 = 2 * MINUTE;
/// A node not seen for this long was put away.
const FORGOTTEN: u64 = 7 * DAY;
/// A leftover is one when its session has been silent this long.
const SILENT: u64 = 30 * MINUTE;
/// How often leftovers are looked for on the machine.
const LOOK: std::time::Duration = std::time::Duration::from_secs(600);
/// Work nobody touched for this long isn't waiting for anyone.
const STALE: u64 = 14 * DAY;

pub(super) fn collect(hub: &SharedHub, now: u64) -> Found {
    let mut f = Found::default();
    for p in hub.projects() {
        f.projects.insert(p.id.clone());
        let trees = hub.worktrees(&p.id);
        let mine = hub.forge.with(&p.id, |v| v.read.then(|| github(hub, &p, v, &trees, now, &mut f))).flatten();
        conflicts(hub, &p, &trees, &mine.unwrap_or_default(), now, &mut f);
        services(hub, &p, &trees, now, &mut f);
        credentials(&p, &trees, &mut f);
    }
    approvals(hub, &mut f);
    left_behind(hub, now, &mut f);
    nodes(hub, now, &mut f);
    messages(hub, &mut f);
    reported(hub, &mut f);
    f
}

/// "a, b and 3 more".
fn some<S: AsRef<str>>(names: &[S], show: usize) -> String {
    let shown = names.iter().take(show).map(|s| s.as_ref()).collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(show) {
        0 => shown,
        n => format!("{shown} and {n} more"),
    }
}

/// The checkout holding a folder.
fn checkout_of<'a>(trees: &'a [Worktree], folder: &str) -> Option<&'a Worktree> {
    trees.iter().filter(|w| Path::new(folder).starts_with(&w.path)).max_by_key(|w| w.path.len())
}

// ---- secrets ----

fn approvals(hub: &SharedHub, f: &mut Found) {
    f.judged.extend(f.projects.iter().map(|p| (Kind::SecretApproval, Some(p.clone()))).collect::<Vec<_>>());
    for r in crate::hub::api::secrets::open_requests(hub).iter().filter(|r| r["waiting"] == true) {
        let s = |k: &str| r[k].as_str().unwrap_or_default().to_string();
        let names: Vec<&str> = r["names"].as_array().into_iter().flatten().filter_map(|n| n.as_str()).collect();
        let branch = checkout_of(&hub.worktrees(&s("project")), &s("folder")).and_then(|w| w.branch.clone());
        f.needs.push(Need {
            key: format!("secret:{}", s("id")),
            kind: Kind::SecretApproval,
            priority: Priority::Urgent,
            project: Some(s("project")),
            title: format!(
                "{} asks to {} {}",
                s("who"),
                if r["tool"] == true { "call" } else { "use" },
                some(&names, 2)
            ),
            detail: if r["tool"] == true {
                format!("An extension's tool, once. Its call waits: `gm secrets approve {}`", s("id"))
            } else {
                format!(
                    "{} secrets, {}. Its command waits: `gm secrets approve {}`",
                    s("stage"),
                    if r["every"] == "run" { "for one command" } else { "until its session ends" },
                    s("id")
                )
            },
            link: "/inbox".into(),
            url: None,
            branches: branch.into_iter().collect(),
            causes: [s("id")].into(),
        });
    }
}

/// Credentials that were pushed: one item per branch. Only a person can revoke them.
fn credentials(p: &Project, trees: &[Worktree], f: &mut Found) {
    f.judged.insert((Kind::Credential, Some(p.id.clone())));
    for w in trees.iter().filter(|w| !w.leaked.is_empty()) {
        let all = &w.leaked;
        let name = w.branch.clone().unwrap_or_else(|| w.head.clone());
        let on = all[0].pushed.clone().unwrap_or_default();
        let at: Vec<String> = all
            .iter()
            .map(|l| {
                let starts = l.starts.as_ref().map(|s| format!(" ({s}…)")).unwrap_or_default();
                format!("{}{starts} in {}", l.what, l.path)
            })
            .collect();
        f.needs.push(Need {
            key: format!("credential:{}:{name}", p.id),
            kind: Kind::Credential,
            priority: Priority::Urgent,
            project: Some(p.id.clone()),
            title: match all.len() {
                1 => format!("Revoke a credential that was pushed to {on}"),
                n => format!("Revoke {n} credentials that were pushed to {on}"),
            },
            detail: format!("{}. Taking it out of the code isn't enough: others may have it", some(&at, 2)),
            link: "/worktrees".into(),
            url: None,
            branches: w.branch.clone().into_iter().collect(),
            causes: all
                .iter()
                .map(|l| format!("{}:{}:{}", l.commit.as_deref().unwrap_or(""), l.path, l.what))
                .collect(),
        });
    }
}

// ---- GitHub ----

fn failed(r: &PipelineRun) -> bool {
    matches!(r.conclusion.as_deref(), Some("failure" | "timed_out" | "startup_failure"))
}

fn recent(ts: &str, now: u64) -> bool {
    crate::cireport::epoch(ts).is_none_or(|t| now < t.max(0) as u64 * 1000 + STALE)
}

/// Pull requests and runs. Returns the numbers of the pull requests that are yours.
fn github(hub: &SharedHub, p: &Project, v: &ForgeView, trees: &[Worktree], now: u64, f: &mut Found) -> HashSet<u64> {
    let here: HashSet<&str> = trees.iter().filter_map(|w| w.branch.as_deref()).collect();
    let yours = |pr: &ChangeRequest| match &v.viewer {
        Some(me) => pr.author.eq_ignore_ascii_case(me),
        None => here.contains(pr.branch.as_str()),
    };
    for k in [Kind::CiFailed, Kind::Review, Kind::ReadyToMerge] {
        f.judged.insert((k, Some(p.id.clone())));
    }
    let mut mine = HashSet::new();
    for pr in v.open_pulls.iter().filter(|x| yours(x) && recent(&x.updated_at, now)) {
        mine.insert(pr.number);
        pull(hub, &p.id, v, pr, f);
    }
    // A branch without an open pull request: the newest run of each workflow for its last commit.
    let known: HashSet<&str> = v.open_pulls.iter().chain(&v.recent_pulls).map(|x| x.branch.as_str()).collect();
    let bases: HashSet<&str> = v.open_pulls.iter().chain(&v.recent_pulls).map(|x| x.base.as_str()).collect();
    let mut branches: BTreeMap<&str, Vec<&PipelineRun>> = BTreeMap::new();
    let pushed = |r: &&PipelineRun| r.event == "push" && recent(&r.updated_at, now);
    for r in v.runs.iter().filter(pushed) {
        let b = r.branch.as_str();
        if known.contains(b) && !bases.contains(b) {
            continue;
        }
        let runs = branches.entry(b).or_default();
        if runs.first().is_none_or(|x| x.sha == r.sha) && !runs.iter().any(|x| x.workflow == r.workflow) {
            runs.push(r);
        }
    }
    for (branch, runs) in branches {
        let yours = |r: &&PipelineRun| match &v.viewer {
            Some(me) => r.actor.eq_ignore_ascii_case(me),
            // Without a login nobody can tell who broke a branch others push to.
            None => here.contains(branch) && !bases.contains(branch) && !matches!(branch, "main" | "master"),
        };
        let bad: Vec<&PipelineRun> = runs.into_iter().filter(|r| failed(r)).filter(yours).collect();
        if let Some(first) = bad.first() {
            ci(&p.id, branch, None, &first.sha, &bad, &first.url, f);
        }
    }
    mine
}

/// One item for a branch's failed CI, whatever number of runs failed.
fn ci(
    project: &str,
    branch: &str,
    pr: Option<&ChangeRequest>,
    sha: &str,
    bad: &[&PipelineRun],
    url: &str,
    f: &mut Found,
) {
    let mut names: Vec<&str> = Vec::new();
    for r in bad {
        if !names.contains(&r.workflow.as_str()) {
            names.push(&r.workflow);
        }
    }
    // Nothing in the change failed: it only has to run again.
    let no_runner = !bad.is_empty() && bad.iter().all(|r| r.no_runner);
    let how = if no_runner { "had no runner" } else { "failed" };
    let what = if names.is_empty() { String::new() } else { format!("{} {how} ", some(&names, 3)) };
    let title = if no_runner { "CI found no runner" } else { "CI failed" };
    let sha: String = sha.chars().take(7).collect();
    f.needs.push(Need {
        key: format!("ci:{project}:{branch}"),
        kind: Kind::CiFailed,
        priority: if pr.is_some_and(|p| p.state == "draft") { Priority::Low } else { Priority::Normal },
        project: Some(project.into()),
        title: match pr {
            Some(p) => format!("{title} on #{}: {}", p.number, p.title),
            None => format!("{title} on {branch}"),
        },
        detail: format!("{what}for commit {sha}{}", if no_runner { ": run it again" } else { "" }),
        link: match pr {
            Some(p) => format!("/pulls?q={}", p.number),
            None => format!("/jobs?source=ci&q={}", urlencode(branch)),
        },
        url: Some(url.into()),
        branches: vec![branch.into()],
        causes: [sha].into(),
    });
}

/// What one of your pull requests needs.
fn pull(hub: &SharedHub, project: &str, v: &ForgeView, pr: &ChangeRequest, f: &mut Found) {
    let need = |kind: Kind, priority: Priority, title: String, detail: String, causes: BTreeSet<String>| Need {
        key: format!("{}:{project}#{}", if kind == Kind::Review { "review" } else { "ready" }, pr.number),
        kind,
        priority,
        project: Some(project.into()),
        title,
        detail,
        link: format!("/pulls?q={}", pr.number),
        url: Some(pr.url.clone()),
        branches: vec![pr.branch.clone()],
        causes,
    };
    if pr.checks == "failure" {
        let head = |r: &&PipelineRun| r.branch == pr.branch && failed(r) && pr.head_sha.starts_with(&r.sha);
        let bad: Vec<&PipelineRun> = v.runs.iter().filter(head).collect();
        ci(project, &pr.branch, Some(pr), &pr.head_sha, &bad, &pr.url, f);
    }
    let judged = hub.inbox.verdict(project, pr.number, &pr.head_sha);
    let threads = judged.as_ref().map(|j| j.threads.as_slice()).unwrap_or_default();
    let changes = pr.review == "changes_requested";
    if changes || !threads.is_empty() {
        let waiting = match threads.len() {
            0 => String::new(),
            1 => "1 thread waits for your answer".into(),
            n => format!("{n} threads wait for your answer"),
        };
        let mut causes: BTreeSet<String> = threads.iter().cloned().collect();
        if changes {
            causes.insert(super::CHANGES.into());
        }
        f.needs.push(need(
            Kind::Review,
            Priority::Normal,
            format!(
                "{} #{}: {}",
                if changes { "Changes requested on" } else { "Answer the review of" },
                pr.number,
                pr.title
            ),
            match judged.as_ref().filter(|_| !waiting.is_empty()) {
                Some(j) => format!("{waiting}. {}", j.first),
                None => String::new(),
            },
            causes,
        ));
    }
    let approved = pr.review == "approved";
    // Green is needed; a repository without checks needs the approval.
    let green = pr.checks == "success" || (pr.checks == "none" && approved);
    let conflicted = hub
        .conflicts_for(project)
        .is_some_and(|r| r.work.iter().any(|w| w.pr == Some(pr.number) && !w.base_conflicts.is_empty()));
    let stopped = judged.as_ref().is_some_and(|j| !j.ready);
    if pr.state == "open" && green && (approved || pr.review == "none") && !conflicted && !stopped {
        f.needs.push(need(
            Kind::ReadyToMerge,
            Priority::Normal,
            format!("#{} is ready to merge: {}", pr.number, pr.title),
            match (approved, pr.checks == "success") {
                (true, true) => "Approved, and its checks passed",
                (true, false) => "Approved. It has no checks",
                _ => "Its checks passed, and no review is required",
            }
            .into(),
            [pr.head_sha.clone()].into(),
        ));
    }
}

// ---- conflicts ----

/// `a|b`, the same for `b|a`.
fn pair(between: &str) -> String {
    let mut two: Vec<&str> = between.split('|').collect();
    two.sort_unstable();
    two.join("|")
}

/// One item for each piece of your work that will conflict, whatever number of others it is with.
fn conflicts(hub: &SharedHub, p: &Project, trees: &[Worktree], my_pulls: &HashSet<u64>, now: u64, f: &mut Found) {
    let Some(rep) = hub.conflicts_for(&p.id) else { return };
    // Soon after a start, a conflict can be missing because GitHub hasn't answered yet.
    if now < hub.started_at + AWAY && hub.watches.lacks_pulls(&p.id, &rep) {
        return;
    }
    f.judged.insert((Kind::Conflict, Some(p.id.clone())));
    let touched = |path: &str| {
        let w = trees.iter().find(|w| w.path == path)?;
        Some(now < w.last_activity.unwrap_or(0).max(w.head_time) + STALE)
    };
    let mine = |id: &str| {
        rep.work.iter().find(|w| w.id == id).filter(|w| match w.kind {
            "worktree" => touched(&w.id).unwrap_or(false),
            _ => w.pr.is_some_and(|n| my_pulls.contains(&n)),
        })
    };
    let mut per: BTreeMap<String, Vec<crate::hub::watches::Found>> = BTreeMap::new();
    for c in crate::hub::watches::found(&rep) {
        // Two pieces of work, or one that conflicts with the base. Both yours: once, under the same
        // one each time, though the report's order follows who wrote last.
        if let Some(w) = c.conflict.0.iter().take(2).filter_map(|id| mine(id)).min_by_key(|w| &w.id) {
            per.entry(w.id.clone()).or_default().push(c);
        }
    }
    for (id, found) in per {
        let Some(w) = rep.work.iter().find(|w| w.id == id) else { continue };
        let describe = |c: &crate::hub::watches::Found| {
            let files: Vec<&str> = c.files.iter().map(String::as_str).collect();
            let at = if files.is_empty() { c.conflict.2.clone() } else { some(&files, 3) };
            (c.conflict.1.clone(), at)
        };
        let (title, detail) = match found.as_slice() {
            [one] => describe(one),
            many => {
                let titles: Vec<String> = many.iter().map(|c| describe(c).0).collect();
                (format!("{} has {} predicted conflicts", w.label, many.len()), some(&titles, 2))
            }
        };
        let broken = found.iter().any(|c| c.files.is_empty());
        let rebase = found.iter().any(|c| c.between.starts_with("base|"));
        let tab = if found.iter().any(|c| !c.files.is_empty() && !c.between.starts_with("base|")) {
            "likely"
        } else if broken {
            "breaks"
        } else if rebase {
            "rebase"
        } else {
            "likely"
        };
        let mut branches: Vec<String> = w.branch.clone().into_iter().collect();
        branches.extend(found.iter().flat_map(|c| c.conflict.0.iter().take(2)).filter_map(|x| mine(x)?.branch.clone()));
        branches.sort();
        branches.dedup();
        f.needs.push(Need {
            key: format!("conflict:{}:{}", p.id, w.branch.as_ref().unwrap_or(&w.id)),
            kind: Kind::Conflict,
            priority: Priority::Normal,
            project: Some(p.id.clone()),
            title,
            detail,
            link: format!("/conflicts?tab={tab}&work={}", urlencode(&w.id)),
            url: None,
            branches,
            causes: found.iter().map(|c| pair(&c.between)).collect(),
        });
    }
}

// ---- this machine and its nodes ----

/// The Services page with this service's output open, in the worktree it belongs to.
fn service_link(name: &str, worktree: Option<&str>) -> String {
    let at = worktree.map(|w| format!("&checkout={}", urlencode(w))).unwrap_or_default();
    format!("/services?service={}{at}", urlencode(name))
}

/// Services that ended by themselves and that the hub isn't starting again.
fn services(hub: &SharedHub, p: &Project, trees: &[Worktree], now: u64, f: &mut Found) {
    f.judged.insert((Kind::ServiceDied, Some(p.id.clone())));
    for s in hub.procs.all() {
        if s.state != "failed" || s.name == crate::hub::agents::NAME {
            continue;
        }
        // One that is started again is failed for a moment first.
        if now < s.ended_at.unwrap_or(0) + 200 {
            continue;
        }
        let Some(w) = checkout_of(trees, &s.checkout) else { continue };
        let code = s.exit_code.map(|c| format!("It exited with code {c}")).unwrap_or("It was killed".into());
        let whose = s.agent.as_ref().map(|a| format!(", started by {a}")).unwrap_or_default();
        let place = if w.main { String::new() } else { format!(" in {}", w.branch.as_ref().unwrap_or(&w.path)) };
        f.needs.push(Need {
            key: format!("service:{}:{}", s.checkout, s.name),
            kind: Kind::ServiceDied,
            // An agent watches over what it started.
            priority: if s.agent.is_some() { Priority::Low } else { Priority::Urgent },
            project: Some(p.id.clone()),
            title: format!("{} stopped working{place}", s.name),
            detail: if w.main {
                format!("{code}{whose}. `gm services logs {}` shows its last output", s.name)
            } else {
                format!("{code}{whose}. `gm services logs {}` in {} shows its last output", s.name, w.path)
            },
            link: service_link(&s.name, (!w.main).then_some(w.path.as_str())),
            url: None,
            branches: w.branch.clone().into_iter().collect(),
            causes: [s.ended_at.unwrap_or(0).to_string()].into(),
        });
    }
}

/// What agents left running once their sessions fell silent: one item per project.
fn left_behind(hub: &SharedHub, now: u64, f: &mut Found) {
    f.judged.insert((Kind::LeftBehind, None));
    f.judged.extend(f.projects.iter().map(|p| (Kind::LeftBehind, Some(p.clone()))).collect::<Vec<_>>());
    let left = |hub: &SharedHub| {
        hub.effects.list(|e| {
            e.open()
                && crate::effects::leftover(&e.effect.kind)
                && now > e.at + SILENT
                && !e.session.as_deref().is_some_and(|s| hub.context.heard_since(s, now.saturating_sub(SILENT)))
        })
    };
    let mut open = left(hub);
    if open.iter().any(|e| e.effect.kind == "background") {
        // Asked of the system only when there is one to ask about.
        hub.effects.close_exited();
        open = left(hub);
    }
    if !open.is_empty() {
        hub.effects.close_gone(None, LOOK);
        open = left(hub);
    }
    let mut per: BTreeMap<Option<String>, Vec<crate::effects::Entry>> = BTreeMap::new();
    for e in open {
        let project = e.project.clone().filter(|p| f.projects.contains(p));
        per.entry(project).or_default().push(e);
    }
    for (project, all) in per {
        let trees = project.as_deref().map(|p| hub.worktrees(p)).unwrap_or_default();
        let branch = |e: &crate::effects::Entry| checkout_of(&trees, e.cwd.as_deref()?)?.branch.clone();
        let branches: BTreeSet<String> = all.iter().filter_map(branch).collect();
        let kinds: BTreeSet<String> = all.iter().map(|e| e.effect.kind.replace('_', " ")).collect();
        let kinds: Vec<String> = kinds.into_iter().collect();
        f.needs.push(Need {
            key: format!("left:{}", project.as_deref().unwrap_or("")),
            kind: Kind::LeftBehind,
            priority: Priority::Low,
            title: match all.len() {
                1 => "An agent left something running".into(),
                n => format!("Agents left {n} things running"),
            },
            // Not the commands: they are long, and the page has them.
            detail: some(&kinds, 4),
            link: "/effects".into(),
            url: None,
            branches: branches.into_iter().collect(),
            causes: all.iter().map(|e| e.id.clone()).collect(),
            project,
        });
    }
}

/// Bugs agents and people reported: one item for all of them, read again when there is a new one.
fn reported(hub: &SharedHub, f: &mut Found) {
    f.judged.insert((Kind::Feedback, None));
    let open = hub.feedback.list(None, |r| r.kind == crate::hub::feedback::Kind::Bug && r.done_at.is_none());
    if open.is_empty() {
        return;
    }
    f.needs.push(Need {
        key: "feedback".into(),
        kind: Kind::Feedback,
        priority: Priority::Low,
        project: None,
        title: match open.len() {
            1 => "A bug in gittem was reported".into(),
            n => format!("{n} bugs in gittem were reported"),
        },
        // Not the words: they are an agent's.
        detail: "Under Agent context → Feedback".into(),
        link: "/context?tab=feedback".into(),
        url: None,
        branches: vec![],
        causes: open.into_iter().map(|r| r.id).collect(),
    });
}

/// How full a disk is: `nearly`, `low`, or fine. One that was low stays so until there is
/// clearly more room, so that a build's files don't open and close the item.
fn fullness(free_mb: u64, total_mb: u64, was_low: bool) -> Option<&'static str> {
    if total_mb == 0 {
        return None;
    }
    let pct = free_mb as f64 * 100.0 / total_mb as f64;
    let (low_pct, low_mb) = if was_low { (12.0, 30_000) } else { (10.0, 25_000) };
    if pct < 5.0 && free_mb < 10_000 {
        Some("nearly")
    } else if pct < low_pct && free_mb < low_mb {
        Some("low")
    } else {
        None
    }
}

fn nodes(hub: &SharedHub, now: u64, f: &mut Found) {
    // After a restart every node is offline until it reconnects.
    if now < hub.started_at + AWAY {
        return;
    }
    f.judged.insert((Kind::NodeOffline, None));
    f.judged.insert((Kind::Disk, None));
    let all = hub.nodes();
    let online: HashSet<&str> = all.iter().filter(|n| n.status == "online").map(|n| n.hostname.as_str()).collect();
    let mut disks = HashSet::new();
    for n in &all {
        let need = |kind, priority, key: String, title, detail, cause: String| Need {
            key,
            kind,
            priority,
            project: None,
            title,
            detail,
            link: "/nodes".into(),
            url: None,
            branches: vec![],
            causes: [cause].into(),
        };
        if n.status == "online" {
            let free = n.disk_total_mb.saturating_sub(n.disk_used_mb);
            let key = format!("disk:{}", n.hostname);
            // Two nodes on one machine share its disk.
            if let Some(level) = fullness(free, n.disk_total_mb, hub.inbox.is_open(&key))
                && disks.insert(n.hostname.clone())
            {
                let nearly = level == "nearly";
                f.needs.push(need(
                    Kind::Disk,
                    if nearly { Priority::Urgent } else { Priority::Normal },
                    key,
                    format!(
                        "{} {}",
                        n.name,
                        if nearly { "is almost out of disk space" } else { "is low on disk space" }
                    ),
                    // Rounded, so that it doesn't change with every heartbeat.
                    format!("About {} GB free of {} GB", free / 1000, n.disk_total_mb / 1000),
                    level.into(),
                ));
            }
        } else if now > n.last_seen + AWAY && now < n.last_seen + FORGOTTEN && !online.contains(n.hostname.as_str()) {
            let laptop = n.kind == "laptop";
            f.needs.push(need(
                Kind::NodeOffline,
                // A closed laptop is no news; a machine that is always on is.
                if laptop { Priority::Low } else { Priority::Normal },
                format!("node:{}", n.id),
                format!("{} is offline", n.name),
                "Jobs go to other nodes until it reconnects".into(),
                n.last_seen.to_string(),
            ));
        }
    }
}

// ---- teammates ----

fn messages(hub: &SharedHub, f: &mut Found) {
    f.judged.insert((Kind::Message, None));
    if hub.team.peers.lock().unwrap().is_empty() {
        return;
    }
    let v = crate::hub::team::messages(hub, None, Some("me"), None, 50);
    let unread: Vec<_> = v["messages"].as_array().into_iter().flatten().filter(|m| m["unread"] == true).collect();
    let Some(last) = unread.last() else { return };
    let who: BTreeSet<&str> = unread.iter().filter_map(|m| m["user"].as_str()).collect();
    let who: Vec<&str> = who.into_iter().collect();
    f.needs.push(Need {
        key: "messages".into(),
        kind: Kind::Message,
        priority: Priority::Normal,
        project: None,
        title: match unread.len() {
            1 => format!("A message from {}", some(&who, 3)),
            n => format!("{n} messages from {}", some(&who, 3)),
        },
        detail: last["text"].as_str().unwrap_or_default().into(),
        link: "/team".into(),
        url: None,
        branches: vec![],
        causes: unread.iter().filter_map(|m| m["id"].as_str().map(String::from)).collect(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_that_was_low_needs_clearly_more_room() {
        assert_eq!(fullness(4_000, 500_000, false), Some("nearly"));
        assert_eq!(fullness(20_000, 500_000, false), Some("low"));
        assert_eq!(fullness(26_000, 500_000, false), None);
        assert_eq!(fullness(26_000, 500_000, true), Some("low"));
        // 60 GB free of 4 TB is little of it, and plenty.
        assert_eq!(fullness(60_000, 4_000_000, false), None);
        assert_eq!(fullness(0, 0, false), None);
    }

    #[test]
    fn names_past_a_few_are_counted() {
        assert_eq!(some(&["a"], 2), "a");
        assert_eq!(some(&["a", "b", "c", "d"], 2), "a, b and 2 more");
    }
}
