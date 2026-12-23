//! What a report is about: an agent says "that last item was irrelevant", and gittem knows which
//! session said it, what the session was given last, and by which hook or tool.

use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use super::{About, Before, Kind, items, text};
use crate::hub::Hub;
use crate::sysdetect::now_ms;

/// A tool call the MCP server answered before the report.
#[derive(Deserialize, Clone, Debug)]
pub struct Call {
    pub at: u64,
    pub tool: String,
    /// What it was asked about: a symbol, a path. Never what it answered.
    #[serde(default)]
    pub on: Option<String>,
    #[serde(default)]
    pub failed: bool,
}

impl Call {
    pub(super) fn before(&self, hide: &dyn Fn(&str) -> String) -> Before {
        let tool = text::clean(&self.tool, 40).replace(' ', "_");
        let on = self.on.as_deref().map(|o| text::clean(&hide(o), 100)).filter(|o| !o.is_empty());
        Before {
            at: self.at,
            what: on.map_or(tool.clone(), |o| format!("{tool} {o}")),
            why: if self.failed { "failed".into() } else { String::new() },
            tool: true,
        }
    }
}

/// The session a report comes from, and whether that is certain. The caller names it when its
/// agent's environment does; else it is the one the hooks last saw in the checkout, certain when
/// they saw no other there for an hour. A person's report has none.
pub(super) fn session(hub: &Hub, named: Option<&str>, root: Option<&Path>, agent: bool) -> Option<(String, bool)> {
    if let Some(s) = named.filter(|s| hub.context.started(s).is_some()) {
        return Some((s.to_string(), true));
    }
    let root = root.filter(|_| agent)?;
    let (s, _) = hub.context.session_in(root)?;
    let since = now_ms().saturating_sub(3600 * 1000);
    let only = hub.context.ledger(None, 2000).iter().all(|e| {
        e["session"].as_str().is_none_or(|x| x == s)
            || e["ts"].as_u64().unwrap_or(0) < since
            || !e["cwd"].as_str().is_some_and(|c| Path::new(c).starts_with(root))
    });
    Some((s, only))
}

fn item(key: &str) -> About {
    About { what: key.into(), sort: items::sort_of(key).into(), tool: false }
}

fn tool(name: &str) -> About {
    About { what: name.into(), sort: name.into(), tool: true }
}

fn items_of(e: &Value) -> impl DoubleEndedIterator<Item = &Value> {
    e["items"].as_array().into_iter().flatten()
}

/// What `words` are about: what the report names, or for an opinion that names nothing, the last
/// thing the session was given. `given` is its part of the ledger, oldest first.
pub(super) fn find(kind: Kind, words: &str, named: Option<String>, given: &[Value], calls: &[Before]) -> Option<About> {
    if let Some(n) = named {
        let keys: Vec<&str> =
            given.iter().rev().flat_map(|e| items_of(e).rev()).filter_map(|i| i["key"].as_str()).collect();
        let called = calls.iter().any(|c| c.name() == n);
        let known = |n: &str| crate::mcp::tool_names().iter().any(|t| t == n);
        let part = |k: &&&str| n.len() > 2 && k.contains(n.as_str());
        return Some(if let Some(k) = keys.iter().find(|k| **k == n) {
            item(k)
        } else if called {
            tool(&n)
        } else if let Some(k) = keys.iter().find(|k| items::sort_of(k) == n) {
            item(k)
        } else if known(&n) {
            tool(&n)
        } else if let Some(k) = keys.iter().find(part) {
            item(k)
        } else {
            About { what: n, sort: String::new(), tool: false }
        });
    }
    if !kind.judges() {
        return None;
    }
    let last = given.iter().rev().find(|e| items_of(e).next().is_some());
    if let Some(c) = calls.last().filter(|c| last.is_none_or(|e| e["ts"].as_u64().unwrap_or(0) < c.at)) {
        return Some(tool(c.name()));
    }
    // Of several items given at once, the one the words point at, else the last.
    let words = words.to_lowercase();
    let points = |i: &Value| {
        let of = format!("{} {}", i["key"].as_str().unwrap_or(""), i["reason"].as_str().unwrap_or("")).to_lowercase();
        words.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 3 && of.contains(w)).count()
    };
    items_of(last?).max_by_key(|i| points(i)).and_then(|i| i["key"].as_str()).map(item)
}

/// The last things the session was given, oldest first: its last items and tool calls.
pub(super) fn before(given: &[Value], calls: Vec<Before>) -> Vec<Before> {
    let mut v: Vec<Before> = given
        .iter()
        .rev()
        .flat_map(|e| items_of(e).rev().map(move |i| (e, i)))
        .take(5)
        .map(|(e, i)| Before {
            at: e["ts"].as_u64().unwrap_or(0),
            what: text::clean(i["key"].as_str().unwrap_or(""), 160),
            why: text::clean(i["reason"].as_str().unwrap_or(""), 160),
            tool: false,
        })
        .collect();
    v.reverse();
    v.extend(calls);
    v.sort_by_key(|b| b.at);
    v
}
