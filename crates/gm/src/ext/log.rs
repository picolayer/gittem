//! The audit log: every call of an extension's tool, by whom, how, and how it ended. Arguments are
//! logged by name only: a value may be a secret, and so may an error's text.

use std::io::Write;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::Place;
use crate::sysdetect::now_ms;

const MAX_BYTES: u64 = 4 << 20;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Entry {
    pub at: u64,
    /// `you`, `agent:<name>` or `event:<name>`.
    pub who: String,
    pub extension: String,
    /// The version's hash, shortened.
    pub version: String,
    /// The tool, or `trust` and `untrust` for what a person did.
    pub action: String,
    /// Names of the arguments given.
    pub args: Vec<String>,
    /// ok, error, timeout, crashed, refused, not trusted or not run.
    pub outcome: String,
    pub ms: u64,
}

impl Entry {
    pub fn new(who: String, extension: &str, hash: &str, action: &str, outcome: &str) -> Entry {
        Entry {
            at: now_ms(),
            who,
            extension: extension.into(),
            version: hash.chars().take(12).collect(),
            action: action.into(),
            args: Vec::new(),
            outcome: outcome.into(),
            ms: 0,
        }
    }
}

fn file(place: &Place) -> PathBuf {
    place.dir.join("audit.jsonl")
}

pub fn write(place: &Place, e: &Entry) {
    let f = file(place);
    // Hooks can call often: keep the log and the one before it.
    if std::fs::metadata(&f).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = std::fs::rename(&f, f.with_extension("1.jsonl"));
    }
    let line = serde_json::to_string(e).unwrap_or_default();
    if let Err(err) = crate::files::append_private(&f).and_then(|mut f| writeln!(f, "{line}")) {
        tracing::warn!("couldn't record this in the extensions audit log: {err}");
    }
}

/// The newest `last` entries, newest first.
pub fn read(place: &Place, extension: Option<&str>, last: usize) -> Vec<Entry> {
    let f = file(place);
    let text = [f.with_extension("1.jsonl"), f].map(|f| std::fs::read_to_string(f).unwrap_or_default()).concat();
    let all = text.lines().rev().filter_map(|l| serde_json::from_str::<Entry>(l).ok());
    all.filter(|e| extension.is_none_or(|x| e.extension == x)).take(last).collect()
}
