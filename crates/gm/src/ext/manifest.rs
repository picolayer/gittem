//! `gittem-extension.yaml`: what an extension is, what it runs, what it asks for, and where its
//! tools show up. Parsing is strict: a field gm doesn't know is an error, not ignored, because a
//! misspelt permission or approval would otherwise look as if it applied.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::text::{unseen, visible};

/// What a hook can wait for, and the event each stands for (hub/ext_hooks.rs).
pub const EVENTS: &[(&str, &str)] = &[
    ("worktree.created", "a worktree was made"),
    ("worktree.removed", "a worktree was removed"),
    ("pr.opened", "a pull request was opened"),
    ("pr.merged", "a pull request was merged"),
    ("pr.closed", "a pull request was closed without merging"),
    ("pr.reopened", "a pull request was opened again"),
    ("pr.approved", "a review approved a pull request"),
    ("pr.changes_requested", "a review asked for changes"),
    ("ci.passed", "a branch's checks passed"),
    ("ci.failed", "a branch's checks failed"),
    ("ci.finished", "a branch's checks finished, either way"),
    ("job.succeeded", "a gittem job succeeded"),
    ("job.failed", "a gittem job failed"),
    ("job.finished", "a gittem job finished, either way"),
];

/// How long one call may take, in seconds, when the manifest doesn't say.
pub const TIMEOUT: u64 = 60;
const MAX_TIMEOUT: u64 = 600;

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub version: String,
    pub description: String,
    pub runtime: Runtime,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub surfaces: Surfaces,
    #[serde(default)]
    pub agent: Agent,
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Runtime {
    /// The program and its arguments, run in the extension's folder. Speaks MCP over stdio.
    pub command: Vec<String>,
    /// Commands that prepare a new version, run once before its first start.
    #[serde(default)]
    pub build: Vec<Vec<String>>,
    /// Seconds one call may take.
    #[serde(default = "timeout")]
    pub timeout: u64,
}

fn timeout() -> u64 {
    TIMEOUT
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Permissions {
    /// Hosts it talks to.
    pub network: Vec<String>,
    /// Names of secrets it gets as environment variables, from .gittem/secrets.yaml.
    pub secrets: Vec<String>,
    /// The stage those secrets are from (default: the policy's).
    pub stage: Option<String>,
    pub repo: Repo,
    /// Events it is told about.
    pub events: Vec<String>,
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Repo {
    #[default]
    None,
    Read,
    Write,
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Surfaces {
    /// Listed among an agent's tools. Off: agents reach them through the `gittem` tool.
    pub mcp_tools: bool,
    pub hooks: Vec<Hook>,
}

impl Default for Surfaces {
    fn default() -> Self {
        Surfaces { mcp_tools: true, hooks: Vec::new() }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    /// An event, from `EVENTS`.
    pub on: String,
    pub tool: String,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Agent {
    /// Tools an agent's call to waits for a person's yes.
    pub approval: BTreeMap<String, Approval>,
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Approval {
    Required,
}

/// Something wrong with a manifest, and the field it is about.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Problem {
    pub field: String,
    pub problem: String,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.field.is_empty() {
            write!(f, "{}", self.problem)
        } else {
            write!(f, "{}: {}", self.field, self.problem)
        }
    }
}

pub fn problem(field: impl Into<String>, problem: impl Into<String>) -> Problem {
    // Both can quote the manifest or a file's name.
    Problem { field: visible(&field.into()), problem: visible(&problem.into()) }
}

/// Parts of the design that aren't built: named, so nobody looks for a typo.
const LATER: &[(&str, &str, &str)] = &[
    ("surfaces", "gui", "extension pages in the GUI aren't supported yet"),
    (
        "surfaces",
        "cli",
        "every tool already runs as `gm ext run <id> <tool>`; commands of its own aren't supported yet",
    ),
    ("runtime", "url", "only programs gm starts (`command`) are supported yet"),
];

/// Read a manifest: all that is wrong with it, or the manifest.
pub fn parse(text: &str) -> Result<Manifest, Vec<Problem>> {
    let raw: serde_yaml_ng::Value = serde_yaml_ng::from_str(text).map_err(|e| vec![problem("", e.to_string())])?;
    let later: Vec<Problem> = LATER
        .iter()
        .filter(|(a, b, _)| raw.get(a).and_then(|v| v.get(b)).is_some())
        .map(|(a, b, why)| problem(format!("{a}.{b}"), *why))
        .collect();
    if !later.is_empty() {
        return Err(later);
    }
    // A person decides by what they read here, so nothing in it may be hidden.
    if let Some(p) = hidden("", &raw) {
        return Err(vec![p]);
    }
    let m: Manifest = serde_yaml_ng::from_str(text).map_err(|e| vec![from_serde(&e.to_string())])?;
    let bad = check(&m);
    if bad.is_empty() { Ok(m) } else { Err(bad) }
}

/// The first text with a character that can't be seen. Joiners stay: emoji and some scripts need
/// them, and what is shown writes them out.
fn hidden(field: &str, v: &serde_yaml_ng::Value) -> Option<Problem> {
    use serde_yaml_ng::Value;
    let inside = |name: String| if field.is_empty() { name } else { format!("{field}.{name}") };
    match v {
        Value::String(s) => {
            let c = s.chars().find(|c| unseen(*c) && !matches!(c, '\n' | '\t' | '\u{200c}' | '\u{200d}'))?;
            Some(problem(field, format!("has a character that can't be seen: {}", c.escape_default())))
        }
        Value::Sequence(l) => l.iter().enumerate().find_map(|(i, v)| hidden(&format!("{field}[{i}]"), v)),
        Value::Mapping(m) => m
            .iter()
            .find_map(|(k, v)| hidden(field, k).or_else(|| hidden(&inside(k.as_str().unwrap_or("?").into()), v))),
        _ => None,
    }
}

/// serde's message starts with the path to the field, when it has one.
fn from_serde(e: &str) -> Problem {
    match e.split_once(": ") {
        Some((path, why)) if !path.contains(' ') => problem(path, why),
        _ => problem("", e),
    }
}

/// `bookshop`, `acme.services`, `acme.on-call`: lower case, parts joined by `.` or `-`.
pub fn valid_id(id: &str) -> bool {
    let word = |w: &str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    id.len() <= 48 && id.starts_with(|c: char| c.is_ascii_lowercase()) && id.split(['.', '-']).all(word)
}

fn valid_tool(t: &str) -> bool {
    !t.is_empty() && t.len() <= 64 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// `x.y.z`, with an optional `-pre` or `+build`.
fn valid_version(v: &str) -> bool {
    let core = v.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn valid_host(h: &str) -> bool {
    let (name, port) = h.rsplit_once(':').map_or((h, None), |(n, p)| (n, Some(p)));
    let name = name.strip_prefix("*.").unwrap_or(name);
    let label = |l: &str| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    port.is_none_or(|p| p.parse::<u16>().is_ok_and(|p| p > 0)) && name.split('.').all(label)
}

fn valid_secret(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn check(m: &Manifest) -> Vec<Problem> {
    let mut out = Vec::new();
    let mut bad = |ok: bool, field: String, why: String| {
        if !ok {
            out.push(problem(field, why));
        }
    };
    bad(
        valid_id(&m.id),
        "id".into(),
        format!("`{}` isn't an id: lower-case words joined by `.` or `-`, like `acme.services` (48 characters)", m.id),
    );
    bad(valid_version(&m.version), "version".into(), format!("`{}` isn't a version like 0.1.0", m.version));
    bad(!m.description.trim().is_empty(), "description".into(), "say what it is for, in a sentence".into());
    let commands = std::iter::once(("runtime.command".to_string(), &m.runtime.command))
        .chain(m.runtime.build.iter().enumerate().map(|(i, c)| (format!("runtime.build[{i}]"), c)));
    for (field, c) in commands {
        bad(c.first().is_some_and(|p| !p.trim().is_empty()), field.clone(), "name a program to run".into());
        for (i, a) in c.iter().enumerate() {
            // The hash a person trusts covers the extension's folder and nothing else.
            bad(
                !a.split(['/', '\\', '=']).any(|p| p == ".."),
                format!("{field}[{i}]"),
                format!("`{a}` leaves the extension's folder: keep what it runs inside, so trust covers it"),
            );
        }
    }
    bad(
        (1..=MAX_TIMEOUT).contains(&m.runtime.timeout),
        "runtime.timeout".into(),
        format!("{} isn't between 1 and {MAX_TIMEOUT} seconds", m.runtime.timeout),
    );
    for (i, h) in m.permissions.network.iter().enumerate() {
        bad(
            valid_host(h),
            format!("permissions.network[{i}]"),
            format!("`{h}` isn't a host: write `api.example.com`, `*.example.com` or `api.example.com:8443`"),
        );
    }
    for (i, s) in m.permissions.secrets.iter().enumerate() {
        bad(
            valid_secret(s),
            format!("permissions.secrets[{i}]"),
            format!("`{s}` isn't a secret's name: list each by its full name, without patterns"),
        );
    }
    let known: BTreeSet<&str> = EVENTS.iter().map(|(e, _)| *e).collect();
    let events = || known.iter().copied().collect::<Vec<_>>().join(", ");
    for (i, e) in m.permissions.events.iter().enumerate() {
        bad(
            known.contains(e.as_str()),
            format!("permissions.events[{i}]"),
            format!("no event `{e}`; there are {}", events()),
        );
    }
    for (i, h) in m.surfaces.hooks.iter().enumerate() {
        let on = format!("surfaces.hooks[{i}].on");
        if known.contains(h.on.as_str()) {
            bad(m.permissions.events.contains(&h.on), on, format!("add `{}` to permissions.events as well", h.on));
        } else {
            bad(false, on, format!("no event `{}`; there are {}", h.on, events()));
        }
        let tool = format!("surfaces.hooks[{i}].tool");
        bad(valid_tool(&h.tool), tool.clone(), format!("`{}` isn't a tool's name", h.tool));
        bad(
            !m.agent.approval.contains_key(&h.tool),
            tool,
            format!("`{}` needs a person's approval, and nobody is there to ask when an event happens", h.tool),
        );
    }
    for t in m.agent.approval.keys() {
        bad(valid_tool(t), format!("agent.approval.{t}"), "not a tool's name".into());
    }
    out
}

/// Things that work and a person should know about.
pub fn warnings(m: &Manifest) -> Vec<Problem> {
    let mut out = Vec::new();
    let commands = std::iter::once(("runtime.command".to_string(), &m.runtime.command))
        .chain(m.runtime.build.iter().enumerate().map(|(i, c)| (format!("runtime.build[{i}]"), c)));
    for (field, c) in commands {
        for (i, a) in c.iter().enumerate().filter(|(_, a)| a.starts_with('/') || a.starts_with('~')) {
            out.push(problem(
                format!("{field}[{i}]"),
                format!("`{a}` is outside the extension's folder: a change to it doesn't ask for trust again"),
            ));
        }
    }
    for e in m.permissions.events.iter().filter(|e| !m.surfaces.hooks.iter().any(|h| h.on == **e)) {
        out.push(problem("permissions.events", format!("no hook uses `{e}`")));
    }
    out
}
