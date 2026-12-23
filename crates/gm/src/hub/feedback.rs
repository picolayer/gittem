//! What agents and people say about gittem: a bug, something missing, context that didn't help or
//! wasn't true. Reports that say the same are one, and each context item given is counted by its
//! kind, with how often one was called irrelevant, wrong or helpful, so that a person sees which
//! kinds are worth their tokens.
//!
//! A report never turns anything off. What an agent calls irrelevant stays away from its own
//! session (hub/context.rs), and nobody else's.
//!
//! The words are an agent's, so untrusted: `text` makes them one plain line. Nothing here is sent
//! anywhere; a person can open one as an issue (`issue`). Kept in `hub-feedback.json` beside the
//! hub's projects file, bounded in number and size.

mod about;
mod issue;
pub mod items;
mod text;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use about::Call;
pub use issue::Draft;

use super::Hub;
use crate::sysdetect::now_ms;

/// Reports kept, and for each, the last times it was made.
const KEEP: usize = 300;
const KEEP_SAID: usize = 4;
/// Reports one session can make.
const PER_SESSION: usize = 20;
/// Characters of a report, and of what it is about.
const TEXT: usize = 500;
const ABOUT: usize = 160;
/// Projects counted, and kinds per project.
const PROJECTS: usize = 200;
const SORTS: usize = 150;
/// How often the counts are saved while nothing else changes, ms.
const SAVE_EVERY: u64 = 60_000;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Bug,
    Request,
    Irrelevant,
    Wrong,
    Helpful,
}

impl Kind {
    /// It judges something gittem said, so it is about something even when it doesn't say what.
    fn judges(self) -> bool {
        matches!(self, Kind::Irrelevant | Kind::Wrong | Kind::Helpful)
    }
}

/// What a report is about.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct About {
    /// A context item's key, a tool's name, or the reporter's own words.
    pub what: String,
    /// The kind of item, or the tool's name. Empty for the reporter's own words.
    pub sort: String,
    #[serde(default)]
    pub tool: bool,
}

/// What gittem gave the session shortly before a report: an item, with why, or a tool's answer.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Before {
    pub at: u64,
    pub what: String,
    pub why: String,
    #[serde(default)]
    pub tool: bool,
}

impl Before {
    /// Its kind only, without the file or the arguments.
    pub fn name(&self) -> &str {
        if self.tool { self.what.split(' ').next().unwrap_or("") } else { items::sort_of(&self.what) }
    }
}

/// One time a report was made.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Said {
    pub at: u64,
    pub text: String,
    /// None: a person.
    pub agent: Option<String>,
    pub session: Option<String>,
    pub project: Option<String>,
    pub branch: Option<String>,
    pub version: String,
    pub about: Option<About>,
    pub before: Vec<Before>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Report {
    pub id: String,
    pub kind: Kind,
    pub first_at: u64,
    pub last_at: u64,
    pub count: usize,
    pub done_at: Option<u64>,
    /// The agent that marked it done; None: a person.
    pub done_by: Option<String>,
    pub projects: BTreeSet<String>,
    /// The last times it was made, the newest last.
    pub said: Vec<Said>,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Count {
    pub given: u64,
    /// Characters of all of them.
    pub chars: u64,
    pub irrelevant: u64,
    pub wrong: u64,
    pub helpful: u64,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Saved {
    reports: Vec<Report>,
    /// Project → kind of item (or `tool NAME`) → its counts.
    counts: BTreeMap<String, BTreeMap<String, Count>>,
    /// When counting began, ms.
    since: u64,
}

#[derive(Default)]
struct Inner {
    saved: Saved,
    saved_at: u64,
    /// Reports made per session since the hub started.
    made: HashMap<String, usize>,
    /// (session, what, kind) already counted: saying it again adds nothing.
    counted: HashSet<(String, String, Kind)>,
}

#[derive(Default)]
pub struct Feedback {
    file: Option<PathBuf>,
    inner: Mutex<Inner>,
}

/// A report as it comes in.
#[derive(Deserialize)]
pub struct Say {
    pub kind: Kind,
    pub text: String,
    #[serde(default)]
    pub about: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
    /// The reporter's gm, when it isn't the hub's.
    #[serde(default)]
    pub version: Option<String>,
    /// The MCP server's last tool calls, oldest first.
    #[serde(default)]
    pub calls: Vec<Call>,
}

/// What came of a report.
#[derive(Debug, Serialize)]
pub struct Noted {
    pub id: String,
    pub count: usize,
    pub about: Option<About>,
    /// The item stays away from the session: `always`, or `same` while it says the same.
    pub muted: Option<&'static str>,
    /// The answer, in a line.
    pub answer: String,
}

impl Feedback {
    pub fn open(file: Option<PathBuf>) -> Feedback {
        let read = file.as_ref().and_then(|f| std::fs::read(f).ok());
        let saved = read.and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
        Feedback { file, inner: Mutex::new(Inner { saved, saved_at: now_ms(), ..Default::default() }) }
    }

    fn save(&self, g: &mut Inner) {
        g.saved_at = now_ms();
        if let (Some(f), Ok(t)) = (&self.file, serde_json::to_vec(&g.saved)) {
            crate::files::save_private(f, t);
        }
    }

    /// Write the counts that weren't saved yet: the hub stops.
    pub fn close(&self) {
        self.save(&mut self.inner.lock().unwrap());
    }

    /// Count what a session was given: each item's key and characters.
    pub fn given<'a>(&self, project: &str, items: impl Iterator<Item = (&'a str, usize)>) {
        let mut g = self.inner.lock().unwrap();
        let mut any = false;
        for (key, chars) in items {
            if let Some(c) = count(&mut g.saved, project, items::sort_of(key)) {
                c.given += 1;
                c.chars += chars as u64;
                any = true;
            }
        }
        if any && now_ms() > g.saved_at + SAVE_EVERY {
            self.save(&mut g);
        }
    }

    /// Keep a report, with one that says the same if there is one. `who` limits how many one
    /// session makes.
    fn add(&self, kind: Kind, said: Said, who: &str) -> Result<Report, String> {
        let mut g = self.inner.lock().unwrap();
        let g = &mut *g;
        let made = g.made.get(who).copied().unwrap_or(0);
        if made >= PER_SESSION {
            return Err(format!("this session made {PER_SESSION} reports already; tell the user the rest"));
        }
        let same = g.saved.reports.iter().position(|r| says_the_same(r, kind, &said));
        if same.is_none() && g.saved.reports.len() >= KEEP && !make_room(&mut g.saved.reports, kind) {
            return Err(format!(
                "{KEEP} reports wait for a person already (`gm feedback list`); tell the user instead"
            ));
        }
        if g.made.len() > 2000 {
            g.made.clear();
        }
        *g.made.entry(who.to_string()).or_default() += 1;
        if let (Some(a), Some(p)) = (&said.about, &said.project)
            && kind.judges()
            && !a.sort.is_empty()
        {
            if g.counted.len() > 10_000 {
                g.counted.clear();
            }
            let sort = if a.tool { format!("tool {}", a.sort) } else { a.sort.clone() };
            if g.counted.insert((who.to_string(), a.what.clone(), kind))
                && let Some(c) = count(&mut g.saved, p, &sort)
            {
                match kind {
                    Kind::Irrelevant => c.irrelevant += 1,
                    Kind::Wrong => c.wrong += 1,
                    _ => c.helpful += 1,
                }
            }
        }
        let at = said.at;
        let r = match same {
            Some(i) => &mut g.saved.reports[i],
            None => {
                let id = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
                g.saved.reports.push(Report {
                    id,
                    kind,
                    first_at: at,
                    last_at: at,
                    count: 0,
                    done_at: None,
                    done_by: None,
                    projects: BTreeSet::new(),
                    said: vec![],
                });
                g.saved.reports.last_mut().expect("just pushed")
            }
        };
        // A session that repeats itself is one report.
        let again = r.said.iter().any(|s| s.session.is_some() && s.session == said.session && s.text == said.text);
        if !again {
            r.count += 1;
            r.last_at = at;
            r.done_at = None;
            r.done_by = None;
            if r.projects.len() < 50 {
                r.projects.extend(said.project.clone());
            }
            r.said.push(said);
            if r.said.len() > KEEP_SAID {
                r.said.remove(0);
            }
        }
        let out = r.clone();
        self.save(g);
        Ok(out)
    }

    /// Mark reports done, or open again: all or none.
    pub fn set_done(&self, ids: &[String], done: bool, by: Option<String>) -> Result<Vec<Report>, String> {
        let mut g = self.inner.lock().unwrap();
        if let Some(id) = ids.iter().find(|id| !g.saved.reports.iter().any(|r| r.id == **id)) {
            return Err(format!("no report `{}`", text::clean(id, 40)));
        }
        let mut out = Vec::new();
        for r in g.saved.reports.iter_mut().filter(|r| ids.contains(&r.id)) {
            r.done_at = done.then(now_ms);
            r.done_by = by.clone().filter(|_| done);
            out.push(r.clone());
        }
        self.save(&mut g);
        Ok(out)
    }

    /// The reports `keep` accepts, the newest first. With a project, only what was said in it.
    pub fn list(&self, project: Option<&str>, keep: impl Fn(&Report) -> bool) -> Vec<Report> {
        let g = self.inner.lock().unwrap();
        let mut v: Vec<Report> = g.saved.reports.iter().filter(|r| keep(r)).cloned().collect();
        drop(g);
        if let Some(p) = project {
            for r in &mut v {
                r.said.retain(|s| s.project.as_deref() == Some(p));
                r.projects.retain(|x| x == p);
            }
            v.retain(|r| !r.said.is_empty());
        }
        v.sort_by_key(|r| std::cmp::Reverse(r.last_at));
        v
    }

    /// Per project, each kind of item: how often it was given, about how many tokens it took, what
    /// was said of it and the setting that turns it off. What was complained about most is first.
    pub fn counts(&self, project: Option<&str>) -> Value {
        let g = self.inner.lock().unwrap();
        let rows = |m: &BTreeMap<String, Count>| {
            let mut v: Vec<(&String, &Count)> = m.iter().collect();
            v.sort_by_key(|(_, c)| std::cmp::Reverse((c.irrelevant + c.wrong, c.chars)));
            v.iter()
                .map(|(sort, c)| {
                    let tool = sort.strip_prefix("tool ");
                    let (label, setting) = match tool {
                        Some(t) => (format!("The {t} tool's answers"), None),
                        None => {
                            let (l, s) = items::about(sort);
                            (l.to_string(), s)
                        }
                    };
                    json!({
                        "kind": tool.unwrap_or(sort), "tool": tool.is_some(), "label": label, "setting": setting,
                        // What tools answer isn't counted.
                        "given": tool.is_none().then_some(c.given), "tokens": tool.is_none().then_some(c.chars / 4),
                        "irrelevant": c.irrelevant, "wrong": c.wrong, "helpful": c.helpful,
                    })
                })
                .collect::<Vec<_>>()
        };
        let all = g.saved.counts.iter().filter(|(p, _)| project.is_none_or(|x| x == *p));
        json!({ "since": g.saved.since, "projects": all.map(|(p, m)| (p.clone(), json!(rows(m)))).collect::<serde_json::Map<_, _>>() })
    }
}

/// The counts of a kind of item in a project; None past the limits.
fn count<'a>(s: &'a mut Saved, project: &str, sort: &str) -> Option<&'a mut Count> {
    if s.since == 0 {
        s.since = now_ms();
    }
    if !s.counts.contains_key(project) && s.counts.len() >= PROJECTS {
        return None;
    }
    let m = s.counts.entry(project.to_string()).or_default();
    if !m.contains_key(sort) && m.len() >= SORTS {
        return None;
    }
    Some(m.entry(sort.to_string()).or_default())
}

/// Whether a new report says what `r` does. Words on what helped or didn't are the same report
/// when they are about the same kind of item; anything else, when it is said in about the same
/// words.
fn says_the_same(r: &Report, kind: Kind, new: &Said) -> bool {
    let Some(last) = r.said.last().filter(|_| r.kind == kind) else { return false };
    let sort = |a: &Option<About>| a.as_ref().map(|a| (a.tool, a.sort.clone())).filter(|(_, s)| !s.is_empty());
    let (was, is) = (sort(&last.about), sort(&new.about));
    match kind {
        Kind::Irrelevant | Kind::Helpful if is.is_some() => was == is,
        Kind::Wrong if was != is => false,
        Kind::Wrong if is.is_some() && last.about == new.about => true,
        _ => r.said.iter().any(|s| text::same(&s.text, &new.text)),
    }
}

/// Drop one report for a new one: the oldest that is done, else the oldest opinion when the new
/// one is more than that. A bug nobody looked at is never dropped.
fn make_room(reports: &mut Vec<Report>, kind: Kind) -> bool {
    let opinion = |k: Kind| matches!(k, Kind::Irrelevant | Kind::Helpful);
    let oldest = |keep: &dyn Fn(&Report) -> bool| {
        reports.iter().enumerate().filter(|(_, r)| keep(r)).min_by_key(|(_, r)| r.last_at).map(|(i, _)| i)
    };
    let at = oldest(&|r| r.done_at.is_some()).or_else(|| oldest(&|r| !opinion(kind) && opinion(r.kind)));
    at.map(|i| reports.remove(i)).is_some()
}

/// Take a report in: find what it is about, keep it, and hold what it calls irrelevant or wrong
/// back from its session. Blocking: it reads the project's secrets, to take them out of the text.
pub fn say(hub: &Hub, q: Say, agent: Option<String>) -> Result<Noted, String> {
    let at = q.cwd.as_deref().and_then(|c| super::context::checkout(hub, c));
    // What is cut away needn't be read.
    let hide = |s: &str| {
        let s: String = s.chars().take(20_000).collect();
        match &at {
            Some((_, root)) => crate::secrets::without_values(root, &s),
            None => s,
        }
    };
    let words = text::clean(&hide(&q.text), TEXT);
    if words.is_empty() {
        return Err("say in a sentence what was wrong, missing or not relevant".into());
    }
    let named = q.about.as_deref().map(|a| text::clean(&hide(a), ABOUT)).filter(|a| !a.is_empty());
    let calls: Vec<Before> = q.calls.iter().rev().take(5).rev().map(|c| c.before(&hide)).collect();
    let from = about::session(hub, q.session.as_deref(), at.as_ref().map(|(_, r)| r.as_path()), agent.is_some());
    let given = from.as_ref().map(|(s, _)| hub.context.ledger(Some(s), 2000)).unwrap_or_default();
    let about = about::find(q.kind, &words, named, &given, &calls);

    let project = at.as_ref().map(|(p, _)| p.id.clone());
    let branch = at.as_ref().and_then(|(p, root)| {
        let trees = hub.worktrees(&p.id);
        let here = trees.iter().find(|w| std::path::Path::new(&w.path) == root.as_path());
        here.map(|w| w.branch.clone())
            .unwrap_or_else(|| crate::git::read_trimmed(root, &["symbolic-ref", "--short", "-q", "HEAD"]))
    });
    let session = from.as_ref().map(|(s, _)| s.clone());
    let who = session.clone().unwrap_or_else(|| {
        format!("{} in {}", agent.as_deref().unwrap_or("a person"), q.cwd.as_deref().unwrap_or("no folder"))
    });
    let said = Said {
        at: now_ms(),
        text: words,
        agent: agent.map(|a| text::clean(&a, 64)),
        session: session.clone(),
        project,
        branch,
        version: text::clean(q.version.as_deref().unwrap_or(crate::VERSION), 40),
        about: about.clone(),
        before: about::before(&given, calls),
    };
    let r = hub.feedback.add(q.kind, said, &who)?;

    // Only when it is certain which session said it: another agent's keeps what it was given.
    let muted = match (&about, &from) {
        (Some(a), Some((s, true))) if matches!(q.kind, Kind::Irrelevant | Kind::Wrong) && !a.tool => {
            let always = q.kind == Kind::Irrelevant && items::only_helps(&a.what);
            hub.context.hold_back(s, &a.what, always).then_some(if always { "always" } else { "same" })
        }
        _ => None,
    };
    hub.emit("feedback", &json!({}));
    let on = about.as_ref().map(|a| format!(" about `{}`", a.what)).unwrap_or_default();
    let then = match muted {
        Some("always") => " This session won't get it again.",
        Some(_) => " This session gets it again only if what it says changes.",
        None => "",
    };
    Ok(Noted { answer: format!("Noted{on}.{then}"), id: r.id, count: r.count, about, muted })
}

/// A report as an issue, for a person to read and submit.
pub fn draft(hub: &Hub, id: &str) -> Result<Draft, String> {
    let r =
        hub.feedback.list(None, |r| r.id == id).pop().ok_or_else(|| format!("no report `{}`", text::clean(id, 40)))?;
    let last = r.said.last().ok_or("an empty report")?;
    let p = last.project.as_deref().and_then(|p| hub.project(Some(p)).ok());
    let folder = p.as_ref().and_then(|p| p.path.file_name()).map(|n| n.to_string_lossy().into_owned());
    let mut names: Vec<(&str, &'static str)> = Vec::new();
    if let Some(p) = &p {
        names.extend([(p.id.as_str(), "[project]"), (p.name.as_str(), "[project]")]);
    }
    names.extend(folder.as_deref().map(|f| (f, "[project]")));
    names.extend(last.branch.as_deref().filter(|b| !matches!(*b, "main" | "master")).map(|b| (b, "[branch]")));
    // `gittem` is what the report is about, also in gittem's own repository.
    names.retain(|(n, _)| !matches!(n.to_ascii_lowercase().as_str(), "gittem" | "gm"));
    names.sort_by_key(|(n, _)| std::cmp::Reverse(n.len()));
    let repo = issue::tracker(p.as_ref().map(|p| p.path.as_path()))?;
    Ok(issue::draft(&r, repo, &issue::Private { names }))
}

#[cfg(test)]
mod tests;
