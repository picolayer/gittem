//! Services that ended on their own and stay down, kept over a restart of the hub: one that
//! failed is still down then, and nobody may have seen it yet.

use std::collections::VecDeque;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{Entry, Key, Line, Procs, load, stopped};

/// Lines of output kept of each: how it ended, not its whole log.
const LAST: usize = 50;

#[derive(Serialize, Deserialize)]
pub(super) struct Failed {
    exit_code: Option<i32>,
    started_at: Option<u64>,
    ended_at: Option<u64>,
    agent: Option<String>,
    log_lines: u64,
    restarts: u32,
    /// When each was printed, on which stream, and its text.
    last: Vec<(u64, String, String)>,
}

impl Failed {
    pub(super) fn of(k: &Key, e: &Entry) -> Option<Failed> {
        let s = &e.status;
        (s.state == "failed" && k.1 != crate::hub::agents::NAME).then(|| Failed {
            exit_code: s.exit_code,
            started_at: s.started_at,
            ended_at: s.ended_at,
            agent: s.agent.clone(),
            log_lines: s.log_lines,
            restarts: s.restarts,
            last: e
                .logs
                .iter()
                .skip(e.logs.len().saturating_sub(LAST))
                .map(|l| (l.at, l.stream.to_string(), l.text.clone()))
                .collect(),
        })
    }

    /// Its entry again, as it was: nothing is started. None when the checkout or the service is
    /// gone.
    pub(super) fn entry(self, checkout: &Path, name: &str) -> Option<Entry> {
        let defs = load(checkout).ok()?;
        let mut status = stopped(checkout, name, defs.get(name)?);
        status.state = "failed".into();
        (status.exit_code, status.started_at, status.ended_at) = (self.exit_code, self.started_at, self.ended_at);
        (status.agent, status.log_lines, status.restarts) = (self.agent, self.log_lines, self.restarts);
        let first = (self.log_lines + 1).saturating_sub(self.last.len() as u64);
        let logs: VecDeque<Line> = (first..)
            .zip(self.last)
            .map(|(seq, (at, stream, text))| {
                let stream = match stream.as_str() {
                    "stdout" => "stdout",
                    "stderr" => "stderr",
                    _ => "system",
                };
                Line { seq, at, stream, text }
            })
            .collect();
        Some(Entry { status, logs, stop: None, crashes: Vec::new() })
    }
}

impl Procs {
    /// Bring back the saved ones that had failed, and return the others: those to start again.
    pub(super) fn restore_failed(&self, list: Vec<serde_json::Value>) -> Vec<(std::path::PathBuf, String)> {
        let mut start = Vec::new();
        for mut v in list {
            let (Some(c), Some(n)) = (v["checkout"].as_str(), v["name"].as_str()) else { continue };
            let (checkout, name) = (std::path::PathBuf::from(c), n.to_string());
            if v["failed"].is_null() {
                start.push((checkout, name));
                continue;
            }
            if let Ok(f) = serde_json::from_value::<Failed>(v["failed"].take())
                && let Some(e) = f.entry(&checkout, &name)
            {
                self.inner.lock().unwrap().entry(super::key(&checkout, &name)).or_insert(e);
            }
        }
        start
    }
}
