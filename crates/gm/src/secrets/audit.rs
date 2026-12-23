//! The audit log: who used which secrets, when, and whether they were allowed to.

use std::io::Write;
use std::path::Path;

use super::dir;
use crate::sysdetect::now_ms;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Event {
    pub at: u64,
    pub who: String,
    pub action: String,
    pub stage: String,
    pub detail: String,
    pub names: usize,
    pub allowed: bool,
}

/// How much of a command the log keeps.
const KEEP: usize = 300;

pub(super) fn audit(
    root: &Path,
    who: &Option<String>,
    action: &str,
    stage: &str,
    detail: &str,
    names: usize,
    allowed: bool,
) {
    let e = Event {
        at: now_ms(),
        who: who.clone().map_or("you".into(), |a| format!("agent:{a}")),
        action: action.into(),
        stage: stage.into(),
        detail: match detail.chars().count() {
            n if n > KEEP => format!("{}… ({n} characters)", detail.chars().take(KEEP).collect::<String>()),
            _ => detail.into(),
        },
        names,
        allowed,
    };
    let wrote = crate::files::append_private(&dir(root).join("audit.jsonl"))
        .and_then(|mut f| writeln!(f, "{}", serde_json::to_string(&e).unwrap_or_default()));
    if let Err(err) = wrote {
        tracing::warn!("couldn't record this in the secrets audit log: {err}");
    }
}

pub fn read_audit(root: &Path, last: usize) -> Vec<Event> {
    let text = std::fs::read_to_string(dir(root).join("audit.jsonl")).unwrap_or_default();
    let mut v: Vec<Event> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let n = v.len();
    v.drain(..n.saturating_sub(last));
    v
}
