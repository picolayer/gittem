//! A semantic changelog.
//!
//! - **What a change does**, worked out from the code rather than from commit messages. The
//!   declarations of each changed file are parsed at the base and at the head and compared, which
//!   gives public API added, removed or changed, HTTP routes and GraphQL fields added or removed,
//!   database migrations added, and dependency manifests changed. Each item says what it means for
//!   the version: a removed or changed public declaration breaks callers (major), an addition is
//!   a minor bump, anything else a patch.
//! - **Entries**, one file per change under `.gittem/changes/`, written by a person or an agent:
//!   one file per change means two branches never conflict over `CHANGELOG.md`.
//! - **A check**: a change whose public surface moved needs an entry, and a breaking one needs an
//!   entry that says so.
//! - **A release** folds the entries into `CHANGELOG.md` (Keep a Changelog) under the next
//!   version, worked out from the entries (semantic versioning).

use serde::{Deserialize, Serialize};

mod cli;
mod diff;
mod entries;
mod members;
mod release;
#[cfg(test)]
mod tests;

pub use cli::{Cmd, run};
pub use diff::diff;
pub(crate) use diff::is_public;
pub use entries::{add, check, entries};
pub(crate) use release::today;

/// Where entries live, relative to the repository root.
pub const DIR: &str = ".gittem/changes";
pub const FILE: &str = "CHANGELOG.md";
/// Entry types, in the order a release lists them (Keep a Changelog).
pub const TYPES: &[&str] = &["added", "changed", "deprecated", "removed", "fixed", "security"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Bump {
    #[default]
    None,
    Patch,
    Minor,
    Major,
}

impl Bump {
    pub fn name(self) -> &'static str {
        match self {
            Bump::None => "none",
            Bump::Patch => "patch",
            Bump::Minor => "minor",
            Bump::Major => "major",
        }
    }
}

/// One thing the change does to the code's surface.
#[derive(Debug, Clone, Serialize)]
pub struct Item {
    /// `api`, `route`, `migration` or `dependency`.
    pub kind: &'static str,
    /// `added`, `removed`, `changed` or `moved`.
    pub change: &'static str,
    pub path: String,
    /// The declaration's qualified name, the route (`http:GET /api/x`), or the file.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    pub bump: Bump,
}

#[derive(Debug, Default, Serialize)]
pub struct SemanticDiff {
    /// What the change is compared to (a ref), and the commit.
    pub base: Option<String>,
    pub base_sha: Option<String>,
    /// Why that base (when gm picked it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_reason: Option<String>,
    /// The commit compared, or `working tree`.
    pub head: String,
    pub files_changed: usize,
    pub items: Vec<Item>,
    /// Items not listed (past the limit).
    pub more: usize,
    /// The largest bump any item asks for.
    pub bump: Bump,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// An entry: one line for the changelog, with its type.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
// A typo in `breaking` would hide that callers break.
#[serde(deny_unknown_fields)]
pub struct Entry {
    #[serde(skip_deserializing, default)]
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    /// Whether callers break. Unset means nobody said; `false` means someone looked and callers
    /// keep working (a new optional parameter changes a signature without breaking anything).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breaking: Option<bool>,
    /// The package, app or area it belongs to, in a monorepo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip)]
    pub text: String,
}

impl Entry {
    pub fn bump(&self) -> Bump {
        match self.kind.as_str() {
            _ if self.breaking == Some(true) => Bump::Major,
            "removed" => Bump::Major,
            "added" | "changed" | "deprecated" => Bump::Minor,
            _ => Bump::Patch,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Check {
    pub ok: bool,
    pub problems: Vec<String>,
    /// Entries this change adds or edits.
    pub entries: Vec<Entry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<Entry>,
}

#[derive(Debug, Serialize)]
pub struct Release {
    pub version: String,
    /// The tag the release gets (`v{version}` unless `release: tag:` says otherwise).
    pub tag: String,
    pub bump: Bump,
    pub section: String,
    pub entries: usize,
    pub written: bool,
    /// Files whose version it set (or would set), from `release: files:`.
    pub files: Vec<crate::release::Set>,
    /// The commits since the last release, when there is a tag to count from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commits: Option<crate::release::Commits>,
    /// Where the commits ask for a bigger version than the entries.
    pub notes: Vec<String>,
}
