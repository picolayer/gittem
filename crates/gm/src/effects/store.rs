//! The hub's ledger of side effects: each with who made it (session, agent, checkout), when, and
//! whether it was undone since. Kept in `hub-effects.json` beside the hub's projects file.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::Effect;

/// The newest entries kept.
const KEEP: usize = 2000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    /// When it was done, ms.
    pub at: u64,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub agent: Option<String>,
    /// The subagent of the session that did it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    /// The folder the command ran in.
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(flatten)]
    pub effect: Effect,
    /// When it was undone or marked handled, ms.
    #[serde(default)]
    pub closed_at: Option<u64>,
    /// What closed it: the command that undid it, or `marked done`.
    #[serde(default)]
    pub closed_by: Option<String>,
    /// Its session was told of it at a stop. Kept here, so a hub that restarts doesn't ask again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub told: bool,
}

impl Entry {
    pub fn open(&self) -> bool {
        self.closed_at.is_none()
    }

    /// The folder its undo runs in.
    pub fn folder(&self) -> Option<&str> {
        self.effect.dir.as_deref().or(self.cwd.as_deref())
    }
}

/// Who did something: the session, its agent and checkout.
#[derive(Debug, Default, Clone)]
pub struct Who {
    pub session: Option<String>,
    pub agent: Option<String>,
    pub subagent: Option<String>,
    pub project: Option<String>,
    pub cwd: Option<String>,
}

#[derive(Default)]
pub struct Store {
    file: Option<PathBuf>,
    entries: Mutex<Vec<Entry>>,
    /// When everything open was last looked for on this machine.
    looked: Mutex<Option<Instant>>,
    /// The ids of entries that couldn't be looked for the last time: a server that didn't answer.
    unsure: Mutex<HashSet<String>>,
}

impl Store {
    pub fn open(file: Option<PathBuf>) -> Store {
        let mut entries: Vec<Entry> = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        // Earlier versions offered `pkill -f`, which stops every process with that command line.
        for e in entries.iter_mut().filter(|e| e.effect.kind == "background" && e.effect.pid.is_none()) {
            e.effect.undo = None;
            // And didn't keep the command's words, which tell when it ended.
            if e.effect.argv.is_empty() {
                e.effect.argv = super::background::argv_of(&e.effect.what);
            }
        }
        // Earlier versions kept a variable's name as if it were what was made.
        for e in entries.iter_mut().filter(|e| e.closed_at.is_none() && !e.effect.what.contains("value not known")) {
            e.effect = super::vars::unknown(std::mem::take(&mut e.effect));
        }
        Store { file, entries: Mutex::new(entries), looked: Mutex::new(None), unsure: Mutex::default() }
    }

    fn save(&self, entries: &[Entry]) {
        if let (Some(f), Ok(json)) = (&self.file, serde_json::to_vec(entries)) {
            let _ = crate::files::write_atomic(f, &json);
        }
    }

    /// Record what `who` did. The same effect, still open, from the same session is kept once.
    pub fn record(&self, who: &Who, effects: Vec<Effect>) -> Vec<Entry> {
        if effects.is_empty() {
            return vec![];
        }
        let mut g = self.entries.lock().unwrap();
        let mut added = Vec::new();
        for effect in effects {
            if g.iter().any(|e| e.open() && e.session == who.session && e.effect == effect) {
                continue;
            }
            let e = Entry {
                id: format!("fx-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
                at: crate::sysdetect::now_ms(),
                session: who.session.clone(),
                agent: who.agent.clone(),
                subagent: who.subagent.clone(),
                project: who.project.clone(),
                cwd: who.cwd.clone(),
                effect,
                closed_at: None,
                closed_by: None,
                told: false,
            };
            g.push(e.clone());
            added.push(e);
        }
        let over = g.len().saturating_sub(KEEP);
        g.drain(..over);
        if !added.is_empty() {
            self.save(&g);
        }
        added
    }

    /// Close what `command` undoes, among what the same session (or, without one, the same
    /// folder) left open. Returns how many.
    pub fn undone_by(&self, who: &Who, command: &str) -> usize {
        let mut g = self.entries.lock().unwrap();
        let now = crate::sysdetect::now_ms();
        let mut n = 0;
        for e in g.iter_mut().filter(|e| e.open()) {
            let mine = match &who.session {
                Some(s) => e.session.as_ref() == Some(s),
                None => e.cwd.is_some() && e.cwd == who.cwd,
            };
            if mine && e.effect.undone_by(command) {
                e.closed_at = Some(now);
                e.closed_by = Some(command.chars().take(200).collect());
                n += 1;
            }
        }
        if n > 0 {
            self.save(&g);
        }
        n
    }

    /// Mark one as handled.
    pub fn close(&self, id: &str, by: &str) -> Option<Entry> {
        let mut g = self.entries.lock().unwrap();
        let e = g.iter_mut().find(|e| e.id == id)?;
        if e.open() {
            e.closed_at = Some(crate::sysdetect::now_ms());
            e.closed_by = Some(by.into());
        }
        let out = e.clone();
        self.save(&g);
        Some(out)
    }

    /// Note that the session was told of these.
    pub fn told(&self, ids: &[&str]) {
        let mut g = self.entries.lock().unwrap();
        let mut any = false;
        for e in g.iter_mut().filter(|e| !e.told && ids.contains(&e.id.as_str())) {
            e.told = true;
            any = true;
        }
        if any {
            self.save(&g);
        }
    }

    /// Close the background processes that have ended.
    pub fn close_exited(&self) {
        let open = self.list(|e| e.open() && e.effect.kind == "background");
        let effects: Vec<Effect> = open.iter().map(|e| e.effect.clone()).collect();
        for (e, _) in open.iter().zip(super::exited(&effects)).filter(|(_, ended)| *ended) {
            self.close(&e.id, "exited");
        }
    }

    /// Close what is no longer on this machine: containers, volumes, images, worktrees, pushed
    /// branches, databases. For one session now; for all of them, not again within `every`. Runs commands,
    /// so never on an async thread.
    pub fn close_gone(&self, session: Option<&str>, every: Duration) {
        if session.is_none() {
            let mut looked = self.looked.lock().unwrap();
            if looked.is_some_and(|t| t.elapsed() < every) {
                return;
            }
            *looked = Some(Instant::now());
        }
        let open = self.list(|e| {
            e.open()
                && super::exists::can_tell(&e.effect.kind)
                && (session.is_none() || e.session.as_deref() == session)
        });
        let said = super::exists::ask(&open);
        for id in said.gone {
            self.close(&id, "gone");
        }
        let mut unsure = self.unsure.lock().unwrap();
        for e in &open {
            unsure.remove(&e.id);
        }
        unsure.extend(said.unsure);
    }

    /// Whether the machine couldn't say if it's still there.
    pub fn unsure(&self, e: &Entry) -> bool {
        self.unsure.lock().unwrap().contains(&e.id)
    }

    /// Close the pull requests that were merged or closed since: `state` gives one's state by its
    /// address.
    pub fn close_pulls(&self, state: impl Fn(&str) -> Option<String>) {
        for e in self.list(|e| e.open() && e.effect.kind == "pull_request") {
            if let Some(s) = e.effect.url.as_deref().and_then(&state).filter(|s| s == "merged" || s == "closed") {
                self.close(&e.id, &s);
            }
        }
    }

    /// The entries `keep` accepts, newest first.
    pub fn list(&self, keep: impl Fn(&Entry) -> bool) -> Vec<Entry> {
        let mut out: Vec<Entry> = self.entries.lock().unwrap().iter().filter(|e| keep(e)).cloned().collect();
        out.reverse();
        out
    }
}
