//! Asking a person before an agent uses a secret (`agents.approve`): `gm run --ask NAME` writes
//! a request beside the store, and the GUI or `gm secrets approve` answers it.
//!
//! Requests are files, so this works without a hub. Like everything in that folder, another
//! program running as the same user can write them: they stop an agent from using a secret
//! unasked, not one that forges answers (docs/guide/secrets.md).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use super::agent::agent_session;
use super::audit::audit;
use super::{Every, dir};
use crate::sysdetect::now_ms;

const MINUTE: u64 = 60_000;
/// How long a request waits for an answer, and an answer for the run it is for.
const OPEN: u64 = 15 * MINUTE;
/// How long after a refusal the same question isn't put again.
const REFUSED: u64 = 10 * MINUTE;
/// The longest an approval for a session lasts.
const SESSION: u64 = 12 * 60 * MINUTE;
/// How long a command waits for the answer: agents give a command about two minutes.
const WAIT: Duration = Duration::from_secs(100);

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Waiting,
    Approved,
    Refused,
    /// An approval for one run, after that run.
    Used,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Request {
    pub id: String,
    pub at: u64,
    /// The agent.
    pub who: String,
    /// The agent's process, which an approval for a session is for.
    pub session: Option<String>,
    pub stage: String,
    pub names: BTreeSet<String>,
    pub every: Every,
    pub command: String,
    pub folder: String,
    /// The one name is an extension's tool, and `command` the call to it: a yes is for that call.
    #[serde(default)]
    pub tool: bool,
    pub state: State,
    pub decided_at: Option<u64>,
}

impl Request {
    /// Whether a person still has to answer.
    pub fn waiting(&self) -> bool {
        self.state == State::Waiting && now_ms() < self.at + OPEN
    }
    /// Whether it lets the agent's session use its names now.
    pub fn active(&self) -> bool {
        self.state == State::Approved
            && self.every == Every::Session
            && now_ms() < self.decided_at.unwrap_or(0) + SESSION
            && self.session.as_deref().is_some_and(super::agent::session_is_live)
    }
    /// For the person who answers: an agent wrote all of it, so what can't be seen is written out.
    pub fn shown(mut self) -> Request {
        use crate::text::{visible, visible_lines};
        self.who = visible(&self.who);
        self.stage = visible(&self.stage);
        self.names = self.names.iter().map(|n| visible(n)).collect();
        self.command = visible_lines(&self.command);
        self.folder = visible(&self.folder);
        self
    }
    /// The same question from the same session.
    fn same(&self, o: &Request) -> bool {
        self.tool == o.tool
            && self.session == o.session
            && self.stage == o.stage
            && self.names == o.names
            && self.every == o.every
            && (self.every == Every::Session || (&self.command, &self.folder) == (&o.command, &o.folder))
    }
}

fn folder(root: &Path) -> PathBuf {
    dir(root).join("approvals")
}

fn write(root: &Path, r: &Request) -> Result<()> {
    Ok(crate::files::write_private(&folder(root).join(format!("{}.json", r.id)), &serde_json::to_vec(r)?)?)
}

/// Every request, oldest first.
pub fn requests(root: &Path) -> Vec<Request> {
    let files = std::fs::read_dir(folder(root)).into_iter().flatten().flatten();
    let mut v: Vec<Request> =
        files.filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()).collect();
    v.sort_by_key(|r| r.at);
    v
}

/// The names this agent's session may use in `stage`.
pub(super) fn approved(root: &Path, stage: &str) -> BTreeSet<String> {
    let Some(me) = agent_session() else { return BTreeSet::new() };
    let mine = requests(root).into_iter().filter(|r| r.session.as_ref() == Some(&me) && r.stage == stage && r.active());
    mine.flat_map(|r| r.names).collect()
}

/// Record what was asked or answered: a secret in the secrets audit log. The extensions' own log
/// has every call of a tool and how it ended (ext/log.rs).
fn record(root: &Path, r: &Request, who: &Option<String>, action: &str, detail: &str, allowed: bool) {
    if !r.tool {
        audit(root, who, action, &r.stage, detail, r.names.len(), allowed);
    }
}

/// Answer a request, or end an approval that is in force (`yes` false).
pub fn decide(root: &Path, id: &str, yes: bool) -> Result<Request> {
    let mut r = requests(root).into_iter().find(|r| r.id == id).ok_or_else(|| anyhow!("no request {id}"))?;
    if !(r.waiting() || (r.active() && !yes)) {
        bail!("request {id} was answered or is too old: the agent has to ask again");
    }
    r.state = if yes { State::Approved } else { State::Refused };
    r.decided_at = Some(now_ms());
    write(root, &r)?;
    let names = r.names.iter().cloned().collect::<Vec<_>>().join(", ");
    record(root, &r, &None, if yes { "approve" } else { "refuse" }, &format!("{names} for {}", r.who), true);
    Ok(r)
}

pub(super) struct Ask<'a> {
    pub who: &'a str,
    pub stage: &'a str,
    pub names: BTreeSet<String>,
    pub every: Every,
    pub command: &'a str,
    pub folder: &'a Path,
}

/// Ask a person and wait for the answer. An approval that came after an earlier wait ended
/// counts for the same command run again.
pub(super) fn ask(root: &Path, a: Ask) -> Result<()> {
    let session = agent_session();
    let mine = Request {
        id: uuid::Uuid::new_v4().simple().to_string()[..8].to_string(),
        at: now_ms(),
        who: a.who.into(),
        stage: a.stage.into(),
        names: a.names,
        // A command detached from its agent has no session an approval could last for.
        every: if session.is_some() { a.every } else { Every::Run },
        session,
        command: a.command.into(),
        folder: a.folder.to_string_lossy().into(),
        tool: false,
        state: State::Waiting,
        decided_at: None,
    };
    put(root, mine)
}

/// Ask whether an agent may make one call of an extension's tool (`agent.approval` in its
/// manifest), and wait for the answer. The hub asks for agents, so there is no session to tell
/// apart: a yes is for the same call by an agent of that name.
pub fn ask_call(root: &Path, who: &str, tool: &str, call: &str, folder: &Path) -> Result<()> {
    let mine = Request {
        id: uuid::Uuid::new_v4().simple().to_string()[..8].to_string(),
        at: now_ms(),
        who: who.into(),
        session: Some(format!("agent {who}")),
        stage: String::new(),
        names: [tool.to_string()].into(),
        every: Every::Run,
        command: call.into(),
        folder: folder.to_string_lossy().into(),
        tool: true,
        state: State::Waiting,
        decided_at: None,
    };
    put(root, mine)
}

/// Put a request to a person, unless the same one is open or was refused, and wait.
fn put(root: &Path, mut mine: Request) -> Result<()> {
    let names = mine.names.iter().cloned().collect::<Vec<_>>().join(", ");
    let agent = Some(mine.who.clone());
    let decided = |r: &Request, within: u64| r.decided_at.is_some_and(|t| now_ms() < t + within);
    let before = requests(root);
    for old in before.iter().filter(|r| r.at + 24 * 60 * MINUTE < now_ms()) {
        let _ = std::fs::remove_file(folder(root).join(format!("{}.json", old.id)));
        let _ = std::fs::remove_file(folder(root).join(format!("{}.used", old.id)));
    }
    let earlier: Vec<&Request> = before.iter().filter(|r| r.same(&mine)).collect();
    if earlier.iter().any(|r| r.state == State::Refused && decided(r, REFUSED)) {
        record(root, &mine, &agent, "ask", &names, false);
        bail!("a person refused {names} a few minutes ago. Don't ask again: do without, or talk to them");
    }
    let open = |r: &&&Request| r.waiting() || (r.state == State::Approved && decided(r, OPEN));
    if let Some(r) = earlier.iter().rev().find(open) {
        mine = (*r).clone();
    } else {
        write(root, &mine)?;
        record(root, &mine, &agent, "ask", &format!("{names}: {}", mine.command), true);
    }
    if mine.state == State::Waiting {
        eprintln!(
            "gm: asked for {names}. A person allows it on any page of the gittem GUI, or with `gm secrets approve {}`. Waiting up to {} s…",
            mine.id,
            WAIT.as_secs()
        );
    }
    let end = std::time::Instant::now() + WAIT;
    let file = folder(root).join(format!("{}.json", mine.id));
    loop {
        let now: Request = serde_json::from_slice(&std::fs::read(&file)?)?;
        match now.state {
            State::Approved => {
                if now.every == Every::Run {
                    // Two commands can wait for one answer: the first to make this file has it.
                    let used = std::fs::File::create_new(folder(root).join(format!("{}.used", now.id)));
                    if used.is_err() {
                        bail!("the approval for {names} was used by another run: ask again");
                    }
                    write(root, &Request { state: State::Used, ..now })?;
                }
                return Ok(());
            }
            State::Refused => bail!("a person refused {names}. Do without, or talk to them"),
            State::Used => bail!("the approval for {names} was used by another run: ask again"),
            State::Waiting if std::time::Instant::now() > end => bail!(
                "nobody has answered yet. The request stays open for {} minutes: tell the person, then run the same command again",
                OPEN / MINUTE
            ),
            State::Waiting => std::thread::sleep(Duration::from_millis(300)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(every: Every, state: State) -> Request {
        Request {
            id: "a1".into(),
            at: now_ms(),
            who: "test".into(),
            session: Some(super::super::agent::session_of_this_process()),
            stage: "development".into(),
            names: ["KEY".to_string()].into(),
            every,
            command: "make".into(),
            folder: "/r".into(),
            tool: false,
            state,
            decided_at: Some(now_ms()),
        }
    }

    #[test]
    fn an_approval_is_for_one_live_session_and_not_for_ever() {
        let ok = request(Every::Session, State::Approved);
        assert!(ok.active() && !ok.waiting());
        assert!(!request(Every::Run, State::Approved).active());
        assert!(!request(Every::Session, State::Waiting).active());
        assert!(!Request { decided_at: Some(now_ms() - SESSION - 1), ..ok.clone() }.active());
        assert!(!Request { session: Some("1:1".into()), ..ok.clone() }.active());
        assert!(!Request { session: None, ..ok }.active());
        let old = Request { at: now_ms() - OPEN - 1, ..request(Every::Run, State::Waiting) };
        assert!(!old.waiting());
    }

    #[test]
    fn a_person_sees_all_that_an_agent_wrote() {
        let r = Request {
            who: "claude\u{202e}".into(),
            command: "sh -c 'true\nrm\u{200b} x\x1b[2K'".into(),
            folder: "/r\r/x".into(),
            ..request(Every::Run, State::Waiting)
        }
        .shown();
        assert_eq!(
            (r.who.as_str(), r.command.as_str(), r.folder.as_str()),
            ("claude\\u{202e}", "sh -c 'true\nrm\\u{200b} x\\u{1b}[2K'", "/r\\r/x")
        );
    }

    #[test]
    fn one_run_means_one_command() {
        let a = request(Every::Run, State::Approved);
        assert!(!a.same(&Request { command: "make other".into(), ..a.clone() }));
        let s = request(Every::Session, State::Approved);
        assert!(s.same(&Request { command: "make other".into(), ..s.clone() }));
        assert!(!s.same(&Request { names: ["OTHER".to_string()].into(), ..s.clone() }));
    }
}
