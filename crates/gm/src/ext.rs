//! Extensions: a team's own tools, plugged into gittem. An extension is a folder under
//! `.gittem/extensions/` with a manifest and a program in any language that speaks MCP over
//! stdio. Its tools reach agents (`gm mcp`), the command line (`gm ext run`) and the hub's events.
//!
//! What it guarantees, and what it doesn't:
//! - Nothing from a repository runs until a person trusted it. Trust is for one exact content of
//!   the extension's folder (trust.rs); what runs is a copy gm keeps, so editing the folder
//!   changes nothing until a person trusts the edit.
//! - A hung or crashing extension costs its caller an error, never the hub or `gm mcp`: every
//!   call has a deadline (session.rs, pool.rs).
//! - There is no sandbox yet. An extension runs as you, and can do what you can. `permissions.rs`
//!   is the one place that says what is enforced, for every surface that shows permissions.

mod call;
mod cli;
mod guard;
mod log;
mod manifest;
mod permissions;
mod pool;
mod session;
mod tools;
mod trust;
mod version;
mod view;

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};

pub use cli::{Cmd, cli};

pub const FOLDER: &str = ".gittem/extensions";
pub const MANIFEST: &str = "gittem-extension.yaml";

/// Where extensions are looked up from: a checkout, and what gm keeps about the extensions of its
/// repository (all its clones and worktrees on this machine share that).
#[derive(Clone, Debug)]
pub struct Place {
    pub checkout: PathBuf,
    pub main: PathBuf,
    /// Trust, the audit log, and the copies that run.
    pub dir: PathBuf,
}

impl Place {
    pub fn of(folder: &Path) -> Result<Place> {
        let checkout =
            crate::up::git_root(folder).ok_or_else(|| anyhow!("{} is not in a git repository", folder.display()))?;
        let main = crate::worktree::Repo::cached(&checkout).map(|r| r.main).unwrap_or_else(|_| checkout.clone());
        let repo = blake3::hash(crate::parse_cache::repo_id(&main).as_bytes()).to_hex()[..20].to_string();
        let dir = crate::sysdetect::gittem_dir().join("extensions").join(repo);
        Ok(Place { checkout, main, dir })
    }
}

#[cfg(test)]
mod tests;
