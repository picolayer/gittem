//! At the end of a turn: a snapshot of each checkout with uncommitted edits of the session's, so
//! what a later turn breaks can be put back (`crate::snapshots`).

use std::collections::HashMap;
use std::path::PathBuf;

use super::{Request, place::Place};
use crate::snapshots::{When, Why, take};

/// Taken in the background: the agent doesn't wait for it, and nothing here is said to it.
pub(super) fn turn(req: &Request, edits: &[(Place, HashMap<PathBuf, u64>)]) {
    let work: Vec<(PathBuf, Vec<PathBuf>)> = edits
        .iter()
        .map(|((_, root), files)| {
            // As git names them: from the checkout's real folder.
            let real = root.canonicalize().unwrap_or_else(|_| root.clone());
            let file = |f: &PathBuf| f.strip_prefix(root).map_or_else(|_| f.clone(), |r| real.join(r));
            (real.clone(), files.keys().map(file).collect())
        })
        .collect();
    if work.is_empty() {
        return;
    }
    let why = Why { kind: "turn".into(), before: None, session: req.session.clone(), agent: req.agent.clone() };
    std::thread::spawn(move || {
        for (root, files) in work {
            if let Err(e) = take(&root, why.clone(), When::Under(&files), false) {
                tracing::warn!("no snapshot of {} at the end of a turn: {e:#}", root.display());
            }
        }
    });
}
