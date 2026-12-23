//! What a session said about the context it was given (`gm feedback`): what it called irrelevant
//! or wrong stays away from it, and what is given is counted.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use super::{Answer, Engine, Item, Request, hash, locate};
use crate::hub::{projects::Project, state::Hub};

/// Items not given to a session again, by key. With a hash, not while the text is still that one.
/// A compaction doesn't change it.
#[derive(Default)]
pub(super) struct HeldBack(HashMap<String, Option<u64>>);

impl HeldBack {
    pub(super) fn holds(&self, i: &Item) -> bool {
        self.0.get(&i.key).is_some_and(|h| h.is_none_or(|h| h == hash(&i.text)))
    }

    /// Whether some item was held back while it says this.
    pub(super) fn holds_text(&self, text: &str) -> bool {
        self.0.values().any(|h| *h == Some(hash(text)))
    }

    /// The rest of the keys that start with `kind`.
    pub(super) fn of(&self, kind: &str) -> Vec<String> {
        self.0.keys().filter_map(|k| k.strip_prefix(kind).map(String::from)).collect()
    }
}

impl Engine {
    /// Hold an item back from the session that called it irrelevant or wrong: for good, or while it
    /// says what it said. False when the session wasn't given it.
    pub fn hold_back(&self, session: &str, key: &str, always: bool) -> bool {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(ss) = sessions.get_mut(session) else { return false };
        let Some(text) = ss.given.get(key).copied() else { return false };
        ss.held_back.0.insert(key.to_string(), (!always).then_some(text));
        true
    }
}

/// Count what a session was given.
pub(super) fn given(hub: &Hub, req: &Request, a: &Answer) {
    if let (Some(p), Some(_), false) = (&a.project, &req.session, req.repeat) {
        hub.feedback.given(p, a.items.iter().map(|i| (i.key.as_str(), i.text.len())));
    }
}

/// The project and the checkout holding a folder.
pub(in crate::hub) fn checkout(hub: &Hub, cwd: &str) -> Option<(Arc<Project>, PathBuf)> {
    locate(hub, &Request { cwd: Some(cwd.into()), ..Default::default() })
}
