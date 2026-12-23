//! The context engine (spec §20.2): what to put in front of an agent at each moment of its
//! session, chosen by rules and the code index, never by a model.
//!
//! An agent's hooks (`gm context hook`) or its MCP `context` tool ask with a moment:
//! - `session_start`: where it works, the change so far, other work on the same files, the
//!   branch's pull request and CI, unread messages;
//! - `prompt`: the files and symbols the prompt names, and the files its words match;
//! - `read`: the docs that name the file, and whether it is generated;
//! - `edit`: who uses what the edit touches, the enforced rules for the path; a generated file
//!   marked "do not edit" is refused;
//! - `edited`: the tests that use what changed, and the contracts it breaks for others;
//! - `compacted`: the task's state, once the agent's context was summarized;
//! - `failed`: the one thing that helps with a shell command that failed, when there is one;
//! - `stop`: what is left: failing rules, a missing changelog entry, doc references the change
//!   breaks, unread messages.
//!
//! Every item has a reason. A session gets an item once unless it changes; whatever doesn't fit
//! the moment's budget is named, so the agent can ask for it. Each answer is written to a ledger.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::projects::Project;
use super::state::Hub;
use crate::index::CodeIndex;
use crate::notes::Note;
use crate::text::hash;

mod lesson;
mod notes;
mod why;

// ---- moments ----
mod change;
mod compacted;
mod contracts;
mod failed;
mod feedback;
mod files;
mod inbox;
mod left;
mod overlap;
mod prompt;
mod removed;
mod search;
mod session;
mod testing;
mod words;

pub(super) use feedback::checkout;

use change::{edited, problems, stop};
use files::{agent_rules, edit, read};
pub use inbox::Messages;
use inbox::{messages_on, reply_path};
pub(super) use notes::notes_place;
pub use notes::{CheckRequest, NotesRequest, notes_add, notes_check, notes_list};
use prompt::prompt;
use search::search;
use session::{behind, session_start};

pub use left::line as effect_line;

/// The hub's watches and jobs that agents started since `since` and that still run.
pub fn live_effects(hub: &Hub, project: Option<&str>, since: u64) -> Vec<crate::effects::Entry> {
    left::live(hub, project, since, &|_| true)
}
use testing::{base_red, ci_flaky_here, flaky_before, flaky_here, tested, untested};
pub use why::why;
pub use words::{Hints, human_text};

/// `context:` in .gittem/project.yaml: how the context engine talks to agents in this repository.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// How eagerly prompts and searches get hints about the code they name: off, exact or
    /// default.
    pub hints: Hints,
    /// Whose messages reach agents: team (teammates' hubs elsewhere), all, or off.
    pub messages: Messages,
    /// Before a file is read or edited, the repository's own agent rules for it: rule files
    /// scoped to its path, and the instruction files of the folders holding it.
    pub agent_rules: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { hints: Hints::default(), messages: Messages::default(), agent_rules: true }
    }
}

#[derive(Deserialize, Default)]
struct ProjectFile {
    #[serde(default)]
    context: Option<Settings>,
}

/// The `context:` settings of a checkout (defaults when it has none).
pub fn settings(root: &Path) -> Settings {
    let y = std::fs::read_to_string(root.join(".gittem/project.yaml")).unwrap_or_default();
    serde_yaml_ng::from_str::<ProjectFile>(&y).ok().and_then(|f| f.context).unwrap_or_default()
}

#[derive(Deserialize, Default, Clone)]
pub struct Request {
    /// session_start | prompt | read | edit | edited | search | tests (a test command is about
    /// to run) | tested (it ran: `command` and `output`) | did (another command ran) | failed (it
    /// failed) | stop
    pub moment: String,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub agent: Option<String>,
    /// The file read or edited: absolute, or relative to the repository.
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    /// The pattern of a search the agent runs (grep, rg, the Grep tool), for `search`.
    #[serde(default)]
    pub pattern: Option<String>,
    /// What the edit touches, found by the caller in its own copy of the file.
    #[serde(default)]
    pub symbols: Vec<Touched>,
    /// The test command, for `tests` and `tested`.
    #[serde(default)]
    pub command: Option<String>,
    /// What it printed, stdout and stderr, for `tested` and `failed`.
    #[serde(default)]
    pub output: Option<String>,
    /// Whether the command failed, for `tested`, `did` and `failed`. None: the agent's hook
    /// doesn't say.
    #[serde(default)]
    pub failed: Option<bool>,
    #[serde(default)]
    pub project: Option<String>,
    /// Whether gittem's MCP tools are connected to the agent, when the caller knows: replies to
    /// teammates then name them, besides `gm send`.
    #[serde(default)]
    pub mcp: Option<bool>,
    /// Characters, instead of the moment's default.
    #[serde(default)]
    pub budget: Option<usize>,
    /// Pull mode (MCP, CLI): include what this session was already given.
    #[serde(default)]
    pub repeat: bool,
    /// The agent's context was compacted or cleared: forget what this session was given, not what
    /// it did.
    #[serde(default)]
    pub reset: bool,
    /// What the command did outside the repository, read by the hook, for `did` and `tested`.
    #[serde(default)]
    pub effects: Vec<crate::effects::Effect>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Touched {
    pub name: String,
    #[serde(default)]
    pub container: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Item {
    /// What it is about, stable within a session (`docs:src/a.py`, `users:src/a.py#Batcher.flush`).
    pub key: String,
    pub kind: &'static str,
    pub text: String,
    pub reason: String,
}

#[derive(Serialize, Default, Debug)]
pub struct Answer {
    pub moment: String,
    pub project: Option<String>,
    pub items: Vec<Item>,
    /// Left out for the budget, by key.
    pub cut: Vec<String>,
    /// Left out because this session already has them.
    pub repeated: usize,
    /// For `edit`: refuse it, with this reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deny: Option<String>,
    /// For `stop`: keep the agent going, with this reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block: Option<String>,
    /// The items as the agent reads them.
    pub text: String,
    pub ms: u64,
}

pub type DocsCache = Arc<Mutex<HashMap<String, (u64, Arc<crate::docs::DocIndex>)>>>;

/// A checkout's notes as read for one index and one state of its notes files.
struct NotesSlot {
    indexed_at: u64,
    stamp: u64,
    view: Arc<NotesView>,
}

#[derive(Default)]
pub struct Engine {
    sessions: Mutex<HashMap<String, Session>>,
    docs: DocsCache,
    /// Per checkout: its notes and who uses what they're on.
    notes: Mutex<HashMap<PathBuf, NotesSlot>>,
    /// Per checkout: where the tables, routes and the like its notes are on are in the code.
    entities: Arc<Mutex<HashMap<PathBuf, notes::EntitySlot>>>,
    /// Per project: git history read at a commit (None until the first read finishes), and
    /// whether a read is running.
    history: Arc<Mutex<HashMap<String, HistorySlot>>>,
    ledger: Mutex<Vec<Value>>,
}

#[derive(Default)]
struct HistorySlot {
    read: Option<Arc<crate::history::History>>,
    reading: bool,
}

/// A checkout's notes, and for each note on a symbol, where that symbol is used:
/// (file, the function or class the use is in).
#[derive(Default)]
pub struct NotesView {
    notes: Vec<Note>,
    users: Vec<Vec<(String, Option<String>)>>,
    /// For each note on a pattern, what looks for it.
    matchers: Vec<Option<crate::notes::Matcher>>,
}

#[derive(Default)]
struct Session {
    /// key → hash of the text given.
    given: HashMap<String, u64>,
    seen_at: u64,
    /// Files the session edited (absolute) → when it last did, ms.
    edited: HashMap<PathBuf, u64>,
    /// When it last started a test command, ms.
    tests_at: u64,
    /// Hints about named code given since the session's last prompt.
    turn_hints: usize,
    /// When the hub first heard of it, ms.
    started_at: u64,
    /// The checkout as last looked at: to tell what a shell command changed.
    look: Option<overlap::Look>,
    /// Its commands that failed and haven't passed since.
    failing: Vec<crate::cmdfail::seen::Open>,
    /// Hints given about failed commands, by key: once in a session, whatever happens to its
    /// context.
    failed_hints: Vec<(String, String)>,
    /// Its last test run that said something about a test.
    last_run: Option<crate::testruns::Run>,
    held_back: feedback::HeldBack,
}

/// The session `s`, noted when it is new. The ones seen longest ago make room for it.
fn heard_of<'a>(sessions: &'a mut HashMap<String, Session>, s: &str) -> &'a mut Session {
    if !sessions.contains_key(s) {
        while sessions.len() >= SESSIONS_KEEP {
            let oldest = sessions.iter().min_by_key(|(_, v)| v.seen_at.max(v.started_at)).map(|(k, _)| k.clone());
            let Some(k) = oldest else { break };
            sessions.remove(&k);
        }
    }
    let ss = sessions.entry(s.to_string()).or_default();
    if ss.started_at == 0 {
        ss.started_at = crate::sysdetect::now_ms();
    }
    ss
}

const LEDGER_KEEP: usize = 2000;
const SESSIONS_KEEP: usize = 500;
/// Hints about the code a prompt or a search names, at most, from one prompt to the next.
const TURN_HINTS: usize = 3;

/// A hint about named code (a file, a symbol, files that match): given once in a session, even if
/// its text changes, and counted against the turn's hints.
fn is_hint(i: &Item) -> bool {
    matches!(i.kind, "file" | "symbol" | "explore")
}

fn budget_for(moment: &str) -> usize {
    match moment {
        "session_start" => 2500,
        "prompt" => 3000,
        "compacted" => 1500,
        "read" => 2000,
        "edit" => 2500,
        "search" => 1500,
        "edited" => 1500,
        "stop" => 3000,
        _ => 2000,
    }
}

impl Engine {
    /// The project's git history, read in the background: what was last read (maybe at an older
    /// commit) or None the first time. A read begins when the index's commit moves.
    fn history(&self, p: &Project, idx: &CodeIndex) -> Option<Arc<crate::history::History>> {
        let mut m = self.history.lock().unwrap();
        let slot = m.entry(p.id.clone()).or_default();
        let stale = slot.read.as_ref().is_none_or(|h| h.commit != idx.commit);
        if stale && !slot.reading {
            slot.reading = true;
            let (cache, id, root) = (self.history.clone(), p.id.clone(), p.path.clone());
            std::thread::spawn(move || {
                let h = crate::history::History::read(&root).map(Arc::new);
                let mut m = cache.lock().unwrap();
                let slot = m.entry(id).or_default();
                slot.reading = false;
                if h.is_some() {
                    slot.read = h;
                }
            });
        }
        slot.read.clone()
    }

    /// The docs index for a project's current code index (built once per index).
    fn docs(&self, p: &Project, idx: &CodeIndex) -> Arc<crate::docs::DocIndex> {
        docs_for(&self.docs, &p.id, &p.path, idx.indexed_at)
    }

    /// The notes of a checkout, built again when the index or a note file changes.
    fn notes(&self, idx: &CodeIndex, root: &Path) -> Arc<NotesView> {
        let stamp = crate::notes::stamp(root);
        if stamp == 0 {
            return Arc::default();
        }
        if let Some(slot) = self.notes.lock().unwrap().get(root)
            && slot.indexed_at == idx.indexed_at
            && slot.stamp == stamp
        {
            return slot.view.clone();
        }
        let (notes, _) = crate::notes::load(root);
        let users = notes
            .iter()
            .map(|n| {
                let a = n.anchor();
                let (Some(f), Some((name, container))) = (a.file(), a.symbol_name()) else { return vec![] };
                let Some(i) = idx.symbol_at(f, name, container).or_else(|| idx.symbol_at(f, name, None)) else {
                    return vec![];
                };
                let s = idx.sym(i);
                let method = s.container.is_some() && matches!(s.kind.as_str(), "method" | "function" | "property");
                let (refs, _, _) = idx.references(i, 300, method);
                refs.into_iter().filter(|r| r.path != f).map(|r| (r.path, r.in_symbol)).collect()
            })
            .collect();
        let matchers = notes
            .iter()
            .map(|n| match n.anchor() {
                crate::notes::Anchor::Pattern(p) => p.matcher().ok(),
                _ => None,
            })
            .collect();
        let v = Arc::new(NotesView { notes, users, matchers });
        let mut m = self.notes.lock().unwrap();
        if m.len() > 64 {
            m.clear();
        }
        m.insert(root.to_path_buf(), NotesSlot { indexed_at: idx.indexed_at, stamp, view: v.clone() });
        v
    }

    pub fn docs_cache(&self) -> DocsCache {
        self.docs.clone()
    }

    /// When the hub first heard of a session, ms.
    pub fn started(&self, session: &str) -> Option<u64> {
        self.sessions.lock().unwrap().get(session).map(|s| s.started_at).filter(|t| *t > 0)
    }

    /// Whether a session's hooks were heard from at `since` (ms) or later.
    pub fn heard_since(&self, session: &str, since: u64) -> bool {
        self.sessions.lock().unwrap().get(session).is_some_and(|s| s.seen_at.max(s.started_at) >= since)
    }

    /// The newest agent session the hooks saw working in the checkout `dir` (there or in a folder
    /// of it, but not in another checkout nested in it): (session, agent).
    pub fn session_in(&self, dir: &Path) -> Option<(String, String)> {
        let l = self.ledger.lock().unwrap();
        l.iter().rev().find_map(|e| {
            let cwd = Path::new(e["cwd"].as_str()?);
            let s = e["session"]
                .as_str()
                .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))?;
            let nested = || cwd.ancestors().take_while(|a| *a != dir).any(|a| a.join(".git").exists());
            (cwd.starts_with(dir) && !nested()).then(|| (s.to_string(), e["agent"].as_str().unwrap_or("").to_string()))
        })
    }

    pub fn ledger(&self, session: Option<&str>, limit: usize) -> Vec<Value> {
        let l = self.ledger.lock().unwrap();
        let mut v: Vec<Value> = l
            .iter()
            .rev()
            .filter(|e| session.is_none_or(|s| e["session"].as_str() == Some(s)))
            .take(limit)
            .cloned()
            .collect();
        v.reverse();
        v
    }
}

pub fn docs_for(cache: &DocsCache, id: &str, root: &Path, at: u64) -> Arc<crate::docs::DocIndex> {
    if let Some((t, d)) = cache.lock().unwrap().get(id)
        && *t == at
    {
        return d.clone();
    }
    let d = Arc::new(crate::docs::DocIndex::build(root));
    cache.lock().unwrap().insert(id.to_string(), (at, d.clone()));
    d
}

/// Answer one moment. Blocking: git and file reads; call from `spawn_blocking`.
pub fn answer(hub: &Hub, req: &Request) -> Answer {
    crate::git::memoized(|| answer_now(hub, req))
}

fn answer_now(hub: &Hub, req: &Request) -> Answer {
    let t = Instant::now();
    let mut a = Answer { moment: req.moment.clone(), ..Default::default() };
    // A turn no person typed (a background task's notification) gets nothing.
    let prompt_text = req.prompt.as_deref().and_then(human_text);
    if req.moment == "prompt" && req.prompt.is_some() && prompt_text.is_none() {
        a.ms = t.elapsed().as_millis() as u64;
        return a;
    }
    let located = locate(hub, req);
    left::record(hub, req, located.as_ref().map(|(p, _)| p.id.as_str()));
    // The files a shell command changed count as the session's edits, as an edit tool's do.
    let ran = match (&located, req.moment.as_str()) {
        (Some((_, root)), "session_start" | "compacted" | "did" | "tested" | "failed" | "stop" | "edited") => {
            overlap::shell_edits(hub, req, root)
        }
        _ => vec![],
    };
    let fail_hint = located.as_ref().and_then(|(_, root)| failed::command(hub, req, root));
    // A command that made or undid something outside the repository and changed no file here:
    // recorded, nothing to say.
    if matches!(req.moment.as_str(), "did" | "failed") && ran.is_empty() && fail_hint.is_none() {
        a.ms = t.elapsed().as_millis() as u64;
        return a;
    }
    let Some((p, root)) = located else {
        a.ms = t.elapsed().as_millis() as u64;
        return a;
    };
    a.project = Some(p.id.clone());
    // The first question after a while. Hooks wait 3 s at most.
    hub.usage.wait_for_conflicts(&p.id, std::time::Duration::from_millis(1500));
    let Some(idx) = p.index() else {
        a.ms = t.elapsed().as_millis() as u64;
        return a;
    };
    let rel = req.path.as_deref().and_then(|f| relative(&root, f));
    let history = hub.context.history(&p, &idx);
    hub.context.find_entities(&idx, &root);
    // What this session edited, with this edit.
    let (session_edits, tests_at): (HashMap<PathBuf, u64>, u64) = match req.session.as_deref().filter(|s| !s.is_empty())
    {
        Some(s) => {
            let mut sessions = hub.context.sessions.lock().unwrap();
            let ss = sessions.entry(s.to_string()).or_default();
            if let (true, Some(r)) = (req.moment == "edited", &rel) {
                ss.edited.insert(root.join(r), crate::sysdetect::now_ms());
                crate::cmdfail::seen::edited(&mut ss.failing, r);
            }
            if req.moment == "tests" {
                ss.tests_at = crate::sysdetect::now_ms();
            }
            (ss.edited.clone(), ss.tests_at)
        }
        None => (HashMap::new(), 0),
    };
    let mut items: Vec<Item> = Vec::new();
    if req.moment != "stop" {
        items.extend(problems(hub, &root, &session_edits, Duration::ZERO));
    }
    match req.moment.as_str() {
        "session_start" => {
            session_start(hub, &p, &root, &mut items);
            overlap::twins(hub, &p, &root, None, &mut items);
            overlap::migrations(hub, &p, &root, None, &mut items);
            base_red(&p.path, &root, &mut items);
            if settings(&root).agent_rules {
                // Read the rule files now, so the first file read only matches paths.
                crate::rules::warm_scoped(&root, &|| idx.file_paths().into_iter().map(|(p, _)| p).collect());
            }
        }
        "compacted" => compacted::compacted(Here { hub, p: &p, idx: &idx, root: &root }, req, &mut items),
        "prompt" => {
            let notes = hub.context.notes(&idx, &root);
            let on = prompt(&idx, &notes, prompt_text.as_deref().unwrap_or(""), settings(&root).hints, &mut items);
            overlap::teammates(hub, &p, &on, &mut items);
            // The base moved during the session, far enough to rebase.
            behind(&root, &mut items);
            // The base's CI turned out red after the session started.
            base_red(&p.path, &root, &mut items);
        }
        "read" => {
            if let Some(rel) = &rel {
                read(Here { hub, p: &p, idx: &idx, root: &root }, rel, &mut items);
                agent_rules(&idx, &root, rel, req.agent.as_deref(), &mut items);
                messages_on(hub, &p, &root, rel, &mut items);
            }
        }
        "edit" => {
            if let Some(rel) = &rel {
                agent_rules(&idx, &root, rel, req.agent.as_deref(), &mut items);
                messages_on(hub, &p, &root, rel, &mut items);
                let here = Here { hub, p: &p, idx: &idx, root: &root };
                a.deny = edit(here, rel, &req.symbols, history.as_deref(), &mut items);
                if a.deny.is_none() {
                    flaky_here(&idx, &root, rel, &mut items);
                    ci_flaky_here(&idx, &p.path, rel, &mut items);
                }
            }
        }
        "tests" => flaky_before(&root, req, &mut items),
        "tested" | "did" | "failed" => {
            if req.moment == "tested" {
                let run = tested(&p.path, &root, req, &mut items);
                if let (Some(run), Some(s)) = (run, req.session.as_deref().filter(|s| !s.is_empty())) {
                    hub.context.sessions.lock().unwrap().entry(s.to_string()).or_default().last_run = Some(run);
                }
            }
            failed::add(fail_hint, &mut items);
            // What the command changed, as after an edit (no symbols: the whole file).
            for rel in ran.iter().take(5) {
                edited(hub, &idx, &root, rel, &[], &mut items);
                removed::removed(hub, &p, &idx, &root, rel, &mut items);
            }
            contracts::broken(&root, &ran, &mut items);
            overlap::in_flight(hub, &p, &root, &ran, &mut items);
            overlap::teammates(hub, &p, &ran, &mut items);
            overlap::twins(hub, &p, &root, Some(&ran), &mut items);
            overlap::migrations(hub, &p, &root, Some(&ran), &mut items);
        }
        "edited" => {
            if let Some(rel) = &rel {
                edited(hub, &idx, &root, rel, &req.symbols, &mut items);
                removed::removed(hub, &p, &idx, &root, rel, &mut items);
                contracts::broken(&root, std::slice::from_ref(rel), &mut items);
                overlap::in_flight(hub, &p, &root, std::slice::from_ref(rel), &mut items);
                overlap::teammates(hub, &p, std::slice::from_ref(rel), &mut items);
                overlap::twins(hub, &p, &root, Some(std::slice::from_ref(rel)), &mut items);
                overlap::migrations(hub, &p, &root, Some(std::slice::from_ref(rel)), &mut items);
            }
        }
        "search" => search(hub, &idx, &root, req.pattern.as_deref().unwrap_or(""), settings(&root).hints, &mut items),
        // A session that edited nothing here has nothing to finish: the change's other problems
        // are someone else's (or an earlier session's), and holding it at stop helps no one.
        "stop" if !session_edits.is_empty() => {
            stop(hub, &p, &idx, &root, &session_edits, &mut items);
            untested(&idx, &root, &session_edits, tests_at, &mut items);
            overlap::base_moved(&root, &mut items);
            overlap::migrations(hub, &p, &root, None, &mut items);
            let since = req.session.as_deref().and_then(|s| hub.context.started(s)).unwrap_or(u64::MAX);
            lesson::offer(&root, history.as_deref(), &session_edits, since, &mut items);
        }
        _ => {}
    }
    if req.moment == "stop" {
        left::stop(hub, req, &p.id, &root, &mut items);
    }

    // Teammates' messages end with how to answer them, with the tools this agent has.
    for i in items.iter_mut().filter(|i| i.kind == "inbox") {
        if !i.text.ends_with(['.', '!', '?']) {
            i.text.push('.');
        }
        i.text.push_str(reply_path(req.mcp == Some(true)));
    }

    // Once per session, then the budget, in the order the moment put them.
    let session = req.session.clone().filter(|s| !s.is_empty());
    {
        let mut sessions = hub.context.sessions.lock().unwrap();
        if let Some(s) = &session {
            if let (true, Some(ss)) = (req.reset, sessions.get_mut(s)) {
                // What it was told is gone from its context; what it did still happened.
                ss.given.clear();
                ss.turn_hints = 0;
            }
            let ss = sessions.entry(s.clone()).or_default();
            ss.seen_at = crate::sysdetect::now_ms();
            if req.moment == "prompt" {
                ss.turn_hints = 0;
            }
            items.retain(|i| i.kind != "failed" || !ss.failed_hints.iter().any(|(k, _)| *k == i.key));
            if !req.repeat {
                items.retain(|i| !ss.held_back.holds(i));
                let before = items.len();
                items.retain(|i| match ss.given.get(&i.key) {
                    Some(_) if is_hint(i) => false,
                    Some(h) => *h != hash(&i.text),
                    None => true,
                });
                a.repeated = before - items.len();
                // A few hints a turn: past that, they cost more attention than they save.
                let mut room = TURN_HINTS.saturating_sub(ss.turn_hints);
                items.retain(|i| {
                    if !is_hint(i) {
                        return true;
                    }
                    let keep = room > 0;
                    room = room.saturating_sub(1);
                    keep
                });
            }
        }
    }
    let budget = req.budget.unwrap_or_else(|| budget_for(&req.moment));
    let mut used = 0;
    for i in items {
        let n = i.text.len() + i.reason.len() + 6;
        if used + n > budget && !a.items.is_empty() {
            a.cut.push(i.key);
            continue;
        }
        used += n;
        a.items.push(i);
    }
    if let Some(s) = &session {
        let mut sessions = hub.context.sessions.lock().unwrap();
        let ss = sessions.entry(s.clone()).or_default();
        for i in &a.items {
            ss.given.insert(i.key.clone(), hash(&i.text));
            if i.kind == "failed" {
                ss.failed_hints.push((i.key.clone(), i.text.clone()));
            }
        }
        if !req.repeat {
            ss.turn_hints += a.items.iter().filter(|i| is_hint(i)).count();
        }
    }
    a.text = render(&a, req.session.as_deref());
    if req.moment == "stop" && !a.items.is_empty() {
        a.block = Some(a.text.clone());
    }
    a.ms = t.elapsed().as_millis() as u64;
    record(hub, req, &a);
    a
}

fn render(a: &Answer, session: Option<&str>) -> String {
    if a.items.is_empty() {
        return String::new();
    }
    let (left, rest): (Vec<&Item>, Vec<&Item>) = a.items.iter().partition(|i| i.kind == "left");
    let mut out = String::from(match a.moment.as_str() {
        "stop" if rest.is_empty() => "",
        "stop" => "gittem: before you stop, this change still has:\n",
        "compacted" => "gittem: your context was summarized. Where the work stands now:\n",
        _ => "gittem context (each item says why it's here):\n",
    });
    for i in &rest {
        out.push_str(&format!("- {} [{}]\n", i.text.trim_end(), i.reason));
    }
    if !left.is_empty() {
        out.push_str(if rest.is_empty() { "gittem: before you stop, " } else { "And " });
        let only = session.map(|s| format!(" --session {s}")).unwrap_or_default();
        out.push_str(&format!("this session leaves these outside the repository. Undo what was only for the session; tell the user what stays and how to remove it (`gm effects{only}` lists them all):\n"));
        for i in &left {
            out.push_str(&format!("- {} [{}]\n", i.text.trim_end(), i.reason));
        }
    }
    if !a.cut.is_empty() {
        out.push_str(&format!("(Left out for space: {}. The `context` tool returns them.)\n", a.cut.join(", ")));
    }
    out.trim_end().to_string()
}

fn record(hub: &Hub, req: &Request, a: &Answer) {
    let e = json!({
        "ts": crate::sysdetect::now_ms(),
        "session": req.session,
        "agent": req.agent,
        "cwd": req.cwd,
        "moment": a.moment,
        "project": a.project,
        "path": req.path,
        "items": a.items.iter().map(|i| json!({ "key": i.key, "kind": i.kind, "chars": i.text.len(), "reason": i.reason })).collect::<Vec<_>>(),
        "chars": a.text.len(),
        "cut": a.cut,
        "repeated": a.repeated,
        "deny": a.deny.is_some(),
        "block": a.block.is_some(),
        "ms": a.ms,
    });
    if a.items.is_empty() && a.deny.is_none() && req.session.is_none() {
        return;
    }
    feedback::given(hub, req, a);
    let line = e.to_string();
    {
        let mut l = hub.context.ledger.lock().unwrap();
        l.push(e);
        if l.len() > LEDGER_KEEP {
            let n = l.len() - LEDGER_KEEP;
            l.drain(..n);
        }
    }
    // Next to the hub's own state; a hub without one (tests) keeps the ledger in memory only.
    let Some(dir) = hub.projects_file.as_ref().and_then(|f| f.parent()) else { return };
    let file = dir.join("context-ledger.jsonl");
    if std::fs::metadata(&file).is_ok_and(|m| m.len() > 20 << 20)
        && let Err(e) = std::fs::rename(&file, dir.join("context-ledger.1.jsonl"))
    {
        tracing::warn!("couldn't rotate the context ledger: {e}");
    }
    let wrote =
        std::fs::OpenOptions::new().create(true).append(true).open(&file).and_then(|mut f| writeln!(f, "{line}"));
    if let Err(e) = wrote {
        tracing::warn!("couldn't add to the context ledger {}: {e}", file.display());
    }
}

pub(crate) fn canon(p: &Path) -> PathBuf {
    if let Ok(c) = p.canonicalize() {
        return c;
    }
    // A file not written yet: its folder, then its name.
    match (p.parent().and_then(|d| d.canonicalize().ok()), p.file_name()) {
        (Some(d), Some(n)) => d.join(n),
        _ => p.to_path_buf(),
    }
}

/// The project and the checkout (its main folder or one of its worktrees) a path is in.
fn locate(hub: &Hub, req: &Request) -> Option<(Arc<Project>, PathBuf)> {
    let probe = req.path.as_deref().filter(|f| f.starts_with('/')).or(req.cwd.as_deref()).map(|f| canon(Path::new(f)));
    if let Some(id) = req.project.as_deref().filter(|s| !s.is_empty()) {
        let p = hub.project(Some(id)).ok()?;
        let root = probe.as_ref().and_then(|f| checkout_of(hub, &p, f)).unwrap_or_else(|| p.path.clone());
        return Some((p, root));
    }
    let Some(probe) = probe else {
        let p = hub.project(None).ok()?;
        let root = p.path.clone();
        return Some((p, root));
    };
    let projects = hub.projects.read().unwrap().clone();
    let mut best: Option<(Arc<Project>, PathBuf)> = None;
    for p in projects {
        if let Some(r) = checkout_of(hub, &p, &probe)
            && best.as_ref().is_none_or(|(_, b)| r.as_os_str().len() > b.as_os_str().len())
        {
            best = Some((p, r));
        }
    }
    best
}

fn checkout_of(hub: &Hub, p: &Project, probe: &Path) -> Option<PathBuf> {
    let mut roots = vec![canon(&p.path)];
    if let Some(ws) = hub.worktrees.lock().unwrap().get(&p.id) {
        roots.extend(ws.iter().map(|w| canon(Path::new(&w.path))));
    }
    roots.into_iter().filter(|r| probe.starts_with(r)).max_by_key(|r| r.as_os_str().len())
}

fn relative(root: &Path, f: &str) -> Option<String> {
    let p = Path::new(f);
    if p.is_absolute() {
        canon(p).strip_prefix(root).ok().map(|r| r.to_string_lossy().into_owned()).filter(|r| !r.is_empty())
    } else {
        Some(f.trim_start_matches("./").to_string())
    }
}

/// "1 file", "3 files".
fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// "1 file calls", "3 files call".
fn count_verb(n: usize, noun: &str, one: &str, many: &str) -> String {
    format!("{} {}", count(n, noun), if n == 1 { one } else { many })
}

fn list(names: &[String], max: usize) -> String {
    let mut s = names.iter().take(max).map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
    if names.len() > max {
        s.push_str(&format!(" and {} more", names.len() - max));
    }
    s
}

/// The line says `w` as a marker, not in quotes: a doc that mentions `"do not edit"` isn't one.
fn marks(line: &str, w: &str) -> bool {
    line.match_indices(w).any(|(i, _)| {
        let quoted =
            |c: Option<char>| matches!(c, Some('"' | '\'' | '`' | '\u{201c}' | '\u{201d}' | '\u{2018}' | '\u{2019}'));
        !(quoted(line[..i].chars().next_back()) && quoted(line[i + w.len()..].chars().next()))
    })
}

/// The header line that says a file is generated, if it says so.
pub(super) fn generated(root: &Path, rel: &str) -> Option<(String, bool)> {
    use std::io::{BufRead, BufReader};
    let f = std::fs::File::open(root.join(rel)).ok()?;
    for line in BufReader::new(f).lines().take(12) {
        let line = line.ok()?;
        let l = line.to_ascii_lowercase();
        let says = |w: &str| marks(&l, w);
        let do_not_edit = says("do not edit") || says("don't edit") || says("do not modify");
        if do_not_edit
            || says("@generated")
            || says("code generated")
            || says("autogenerated")
            || says("auto-generated")
        {
            return Some((line.trim().chars().take(160).collect(), do_not_edit));
        }
    }
    None
}

/// The checkout a hook is answering for: its project, the project's index, and its root.
#[derive(Clone, Copy)]
struct Here<'a> {
    hub: &'a Hub,
    p: &'a Project,
    idx: &'a CodeIndex,
    root: &'a Path,
}

/// Run `f` on its own thread; None when it takes longer than `limit`.
fn within<T: Send + 'static>(limit: Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(limit).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_markers_not_mentions() {
        let t = std::env::temp_dir().join(format!("gm-gen-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&t).unwrap();
        let cases = [
            ("// Code generated by protoc-gen-go. DO NOT EDIT.\npackage x\n", Some(true)),
            ("# This file is autogenerated; do not edit by hand\n", Some(true)),
            ("/* @generated by build.rs */\n", Some(false)),
            ("<!-- DO NOT EDIT: made by scripts/gen.py -->\n", Some(true)),
            ("//! - `edit`: a generated file marked \"do not edit\" is refused;\n", None),
            ("# Files that say 'auto-generated' are skipped.\n", None),
            ("def edit():\n    pass\n", None),
        ];
        for (i, (text, want)) in cases.iter().enumerate() {
            std::fs::write(t.join(format!("f{i}")), text).unwrap();
            assert_eq!(generated(&t, &format!("f{i}")).map(|(_, d)| d), *want, "{text}");
        }
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn answers_each_moment_once_per_session() {
        let t = std::env::temp_dir().join(format!("gm-ctxeng-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(t.join("src")).unwrap();
        std::fs::create_dir_all(t.join("docs/architecture")).unwrap();
        std::fs::write(
            t.join("src/app.py"),
            "def handler(event):\n    return helper(event)\n\n\ndef helper(event):\n    return event\n",
        )
        .unwrap();
        std::fs::write(t.join("src/gen_pb2.py"), "# Code generated by protoc. DO NOT EDIT.\nX = 1\n").unwrap();
        std::fs::write(
            t.join("test_app.py"),
            "from src.app import handler\n\ndef test_handler():\n    assert handler(1) == 1\n",
        )
        .unwrap();
        std::fs::write(t.join("docs/architecture/overview.md"), "Events enter through `src/app.py`.\n").unwrap();
        let git = |a: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .arg("-C")
                    .arg(&t)
                    .args(["-c", "user.name=t", "-c", "user.email=t@localhost"])
                    .args(a)
                    .output()
                    .unwrap()
                    .status
                    .success()
            )
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "-A"]);
        git(&["commit", "-qm", "init"]);
        let hub = Hub::new("t".into(), "tok".into(), None);
        let p = hub.add_project(t.to_str().unwrap(), None, true).unwrap();
        hub.reindex_project(&p).unwrap();
        let root = t.canonicalize().unwrap();
        let ask = |moment: &str, path: Option<&str>, symbols: Vec<Touched>, session: Option<&str>| {
            answer(
                &hub,
                &Request {
                    moment: moment.into(),
                    session: session.map(String::from),
                    cwd: Some(root.to_string_lossy().into()),
                    path: path.map(|f| root.join(f).to_string_lossy().into_owned()),
                    symbols,
                    ..Default::default()
                },
            )
        };

        let a = ask("read", Some("src/app.py"), vec![], Some("s1"));
        assert!(a.text.contains("docs/architecture/overview.md"), "{}", a.text);
        let again = ask("read", Some("src/app.py"), vec![], Some("s1"));
        assert!(again.items.is_empty() && again.repeated == 1, "given once per session: {again:?}");
        assert!(!ask("read", Some("src/app.py"), vec![], Some("s2")).items.is_empty(), "another session gets it");

        // A lesson is shown on every file it is about, once a session.
        std::fs::create_dir_all(root.join(crate::notes::DIR)).unwrap();
        let lesson = "---\nanchor: src/gen_pb2.py\nalso: [src/app.py]\nkind: lesson\n---\nEvents lost\n\nAck last.\n";
        std::fs::write(root.join(crate::notes::DIR).join("lost.md"), lesson).unwrap();
        assert!(ask("read", Some("src/app.py"), vec![], Some("s3")).text.contains("Ack last."));
        assert!(!ask("read", Some("src/gen_pb2.py"), vec![], Some("s3")).text.contains("Ack last."), "told already");

        let e = ask("edit", Some("src/app.py"), vec![Touched { name: "handler".into(), container: None }], None);
        assert!(e.deny.is_none());
        assert!(e.text.contains("`handler` is used in 1 other file that imports it: `test_app.py`"), "{}", e.text);
        let g = ask("edit", Some("src/gen_pb2.py"), vec![], None);
        assert!(g.deny.as_deref().is_some_and(|d| d.contains("DO NOT EDIT")), "{g:?}");
        let ed = ask("edited", Some("src/app.py"), vec![Touched { name: "handler".into(), container: None }], None);
        assert!(ed.text.contains("test_app.py"), "{}", ed.text);
        assert_eq!(hub.context.ledger(Some("s1"), 10).len(), 2);

        // A compaction forgets what the session was told, not what it edited.
        ask("edited", Some("src/app.py"), vec![], Some("s1"));
        let compacted = Request {
            moment: "session_start".into(),
            session: Some("s1".into()),
            cwd: Some(root.to_string_lossy().into()),
            reset: true,
            ..Default::default()
        };
        answer(&hub, &compacted);
        assert!(!ask("read", Some("src/app.py"), vec![], Some("s1")).items.is_empty(), "told again");
        let stop = ask("stop", None, vec![], Some("s1"));
        assert!(stop.block.as_deref().is_some_and(|b| b.contains("without running tests")), "{stop:?}");
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn sessions_seen_longest_ago_are_forgotten() {
        let mut all = HashMap::new();
        for n in 0..SESSIONS_KEEP as u64 + 20 {
            let ss = heard_of(&mut all, &format!("s{n}"));
            (ss.started_at, ss.seen_at) = (n + 1, n + 1);
            // One session goes on working all along.
            heard_of(&mut all, "s0").seen_at = n + 1;
        }
        assert_eq!(all.len(), SESSIONS_KEEP);
        assert!(all.contains_key("s0") && !all.contains_key("s1") && all.contains_key("s25"));
    }

    #[test]
    fn a_checkouts_session_is_the_one_that_works_in_it() {
        let main = std::env::temp_dir().join(format!("gm-sessin-{}", uuid::Uuid::new_v4()));
        let wt = main.join(".claude/worktrees/fix");
        std::fs::create_dir_all(wt.join("src")).unwrap();
        std::fs::create_dir_all(main.join(".git")).unwrap();
        std::fs::write(wt.join(".git"), "gitdir: elsewhere\n").unwrap();
        let e = Engine::default();
        let seen = |session: &str, cwd: &Path| {
            e.ledger.lock().unwrap().push(json!({ "session": session, "agent": "Claude Code", "cwd": cwd }));
        };
        let of = |dir: &Path| e.session_in(dir).map(|(s, _)| s);
        seen("in-main", &main);
        assert_eq!(of(&wt), None, "a session in a parent folder isn't the worktree's");
        seen("in-worktree", &wt.join("src"));
        assert_eq!(of(&wt).as_deref(), Some("in-worktree"));
        assert_eq!(of(&main).as_deref(), Some("in-main"), "nor is a nested worktree's session the main checkout's");
        let _ = std::fs::remove_dir_all(&main);
    }
}
