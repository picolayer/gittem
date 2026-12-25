//! Worktree lifecycle: make a worktree ready to work in, in about a second, and take it away again.
//!
//! - **Template.** Per repository, gittem keeps one hidden worktree at the default branch with the
//!   setup steps already run (packages installed). It lives under `~/.gittem/worktrees/<repo>/` and
//!   is not registered with `git worktree`, so tools that list worktrees don't show it.
//! - **New.** A new worktree is a copy-on-write copy of the template, registered with git, with the
//!   template's index carried over so git doesn't rehash. On macOS the template is a disk image and
//!   a worktree is a copy of that one file, mounted at the worktree's path (`image`): the same half
//!   second whatever the number of files. Elsewhere, and with `store: dir`, it's a copy of the
//!   template's folder (`clonefile(2)` in pieces on APFS, reflinks on btrfs/XFS). Then it switches to its branch (writing only the files that differ), fixes
//!   virtualenv paths, and reruns only the setup steps whose inputs differ from the template's.
//!   Where copies can't share blocks, it is a plain `git worktree add` plus all steps.
//! - **Setup.** A worktree another tool made (Orca, Conductor, Codex, Cursor, …) gets the template's
//!   installed folders copied in the same way, then the steps that are still needed.
//! - **Remove.** Teardown commands run, then the folder and git's record of it move to a trash, so
//!   `restore` brings both back, uncommitted changes included, for `trash_days`.
//! - **Ports.** Each worktree gets a slot; local services there run on their port + slot × stride.
//!
//! Commands from `gittem.toml` come from the default branch on the remote when an agent
//! asks (an agent can edit its own copy), as with the secrets policy.

pub mod cli;
pub mod cow;
mod create;
pub mod gitindex;
pub mod image;
pub mod integrate;
mod local;
mod register;
mod remove;
mod setup;
mod spare;
pub mod steps;
mod template;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};

pub use create::new;
pub use remove::{delete_in_background, landed, purge_trash, remove, resolve, restore, teardown, trash};
pub use setup::{setup, setup_new};
pub use spare::{fill_spare, refill_in_background};
pub use steps::{Config, Ran, Step, snapshot_limits};
pub use template::{build_template, build_template_with};

use crate::git;

// Names the tests (tests.rs) use through `super::*`.
#[cfg(test)]
use setup::setup_in;
#[cfg(test)]
use std::process::Command;

#[cfg(test)]
thread_local! {
    /// Tests of the plain-checkout fallback turn copies off on their own thread.
    pub static NO_COPIES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `core.bare`, read from the repository's config file instead of asking git.
fn is_bare(common: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(common.join("config")) else { return false };
    let mut core = false;
    for line in text.lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[') {
            core = section.trim_end_matches(']').trim().eq_ignore_ascii_case("core");
        } else if core
            && let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case("bare")
        {
            return v.trim().eq_ignore_ascii_case("true");
        }
    }
    false
}

/// Whether git accepts `b` as a branch name (the rules of `git check-ref-format --branch`).
pub fn valid_branch_name(b: &str) -> bool {
    !(b.is_empty()
        || b == "@"
        || b == "HEAD"
        || b.starts_with('-')
        || b.starts_with('/')
        || b.ends_with('/')
        || b.ends_with('.')
        || b.contains("..")
        || b.contains("//")
        || b.contains("@{")
        || b.chars().any(|c| c.is_ascii_control() || matches!(c, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\'))
        || b.split('/').any(|c| c.starts_with('.') || c.ends_with(".lock")))
}

/// An advisory lock on a file; dropped when the process lets go or dies.
struct Lock {
    /// Held only to keep the lock: closing the file lets go of it.
    _file: std::fs::File,
}

fn lock(path: &Path, exclusive: bool, wait: bool) -> Option<Lock> {
    use std::os::unix::io::AsRawFd;
    let _ = std::fs::create_dir_all(path.parent()?);
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path).ok()?;
    let mut op = if exclusive { libc::LOCK_EX } else { libc::LOCK_SH };
    if !wait {
        op |= libc::LOCK_NB;
    }
    (unsafe { libc::flock(f.as_raw_fd(), op) } == 0).then_some(Lock { _file: f })
}

/// [`write_json`] for records whose loss doesn't stop the operation: a failure is logged.
fn save_json<T: Serialize>(path: &Path, v: &T) {
    if let Err(e) = write_json(path, v) {
        tracing::warn!("couldn't save {}: {e:#}", path.display());
    }
}

fn write_json<T: Serialize>(path: &Path, v: &T) -> Result<()> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(v)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// A repository: its main checkout, git's common folder and gittem's state for it.
#[derive(Debug, Clone)]
pub struct Repo {
    pub main: PathBuf,
    pub common: PathBuf,
    pub name: String,
    pub state: PathBuf,
    pub sha256: bool,
}

impl Repo {
    /// The repository any of its checkouts (or a folder inside one) belongs to.
    pub fn discover(any: &Path) -> Result<Repo> {
        // One git call: each costs ~6 ms, and every command starts here.
        let out = git::run(any, &["rev-parse", "--path-format=absolute", "--git-common-dir", "--show-object-format"])
            .map_err(|_| anyhow!("{} is not in a git repository", any.display()))?;
        let mut lines = out.lines().map(str::trim);
        let common = PathBuf::from(lines.next().unwrap_or_default());
        let sha256 = lines.next() == Some("sha256");
        let common = common.canonicalize().unwrap_or(common);
        if is_bare(&common) {
            bail!(
                "{} is a bare repository: gittem manages worktrees of repositories with a main checkout",
                common.display()
            );
        }
        let main = common.parent().ok_or_else(|| anyhow!("no main checkout"))?.to_path_buf();
        let name = main.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "repo".into());
        let key = blake3::hash(common.to_string_lossy().as_bytes()).to_hex()[..8].to_string();
        let state = crate::sysdetect::gittem_dir().join("worktrees").join(format!("{name}-{key}"));
        Ok(Repo { main, common, name, state, sha256 })
    }

    /// `discover`, remembered per folder: the hub asks on every request, and each git call
    /// costs ~15 ms in a big repository.
    pub fn cached(any: &Path) -> Result<Repo> {
        use std::sync::{LazyLock, Mutex};
        static CACHE: LazyLock<Mutex<BTreeMap<PathBuf, Repo>>> = LazyLock::new(Default::default);
        if let Some(r) = CACHE.lock().unwrap().get(any)
            && r.common.is_dir()
        {
            return Ok(r.clone());
        }
        let r = Repo::discover(any)?;
        CACHE.lock().unwrap().insert(any.to_path_buf(), r.clone());
        Ok(r)
    }

    /// The configuration, and where it came from. For agents: the remote's default branch.
    pub fn config(&self, agent: bool) -> Result<(Config, String)> {
        let rev = agent.then(|| {
            let b = crate::hub::worktrees::default_branch(&self.main).unwrap_or_else(|| "main".into());
            format!("origin/{}", b.trim_start_matches("origin/"))
        });
        let read = |s| crate::config::section(&self.main, rev.as_deref(), s).map_err(|e| anyhow!("{e}"));
        let generators = read(crate::config::Section::Generate)?;
        let from = rev.clone().unwrap_or_else(|| "working copy".into());
        let text = read(crate::config::Section::Worktrees)?.map(|t| (t, from));
        let (mut cfg, from) = match text {
            Some((t, from)) => (steps::parse(&t).map_err(|e| anyhow!(e))?, from),
            None => (Config::default(), "defaults".into()),
        };
        // After the installs, and unless the file has a step of that name.
        for s in generators.map(|t| crate::generate::worktree_steps(&self.main, &t)).unwrap_or_default() {
            if !cfg.skip.contains(&s.name) && !cfg.steps.iter().any(|x| x.name == s.name) {
                cfg.steps.push(s);
            }
        }
        Ok((cfg, from))
    }

    /// Where new worktrees go by default.
    pub fn root(&self, cfg: &Config) -> PathBuf {
        let pattern = cfg.root.clone().unwrap_or_else(|| "{repo}.worktrees".into());
        let rel = pattern.replace("{repo}", &self.name);
        let p = PathBuf::from(&rel);
        if p.is_absolute() { p } else { self.main.parent().unwrap_or(&self.main).join(rel) }
    }

    /// The branch new worktrees start from: the remote's default branch when known.
    pub fn base(&self) -> String {
        let b = crate::hub::worktrees::default_branch(&self.main).unwrap_or_else(|| "HEAD".into());
        let remote = format!("origin/{}", b.trim_start_matches("origin/"));
        if git::read_trimmed(&self.main, &["rev-parse", "--verify", "--quiet", &remote]).is_some() { remote } else { b }
    }

    fn template_dir(&self) -> PathBuf {
        self.state.join("template")
    }

    /// The template generation in use, if one was built.
    pub fn template(&self) -> Option<Template> {
        let n: u32 = std::fs::read_to_string(self.template_dir().join("current")).ok()?.trim().parse().ok()?;
        let t: Template = read_json(&self.template_dir().join(format!("gen-{n}.json")))?;
        match &t.image {
            Some(i) => Path::new(i).is_file().then_some(t),
            None => Path::new(&t.root).is_dir().then_some(t),
        }
    }

    /// Where worktrees' disk images are kept.
    fn images_dir(&self) -> PathBuf {
        self.state.join("images")
    }

    fn meta_path(&self, name: &str) -> PathBuf {
        self.state.join("meta").join(format!("{name}.json"))
    }

    /// What gittem recorded about the worktree at `path`.
    pub fn meta_for(&self, path: &Path) -> Option<Meta> {
        let rd = std::fs::read_dir(self.state.join("meta")).ok()?;
        rd.flatten().filter_map(|e| read_json::<Meta>(&e.path())).find(|m| Path::new(&m.path) == path)
    }

    pub fn metas(&self) -> Vec<Meta> {
        let Ok(rd) = std::fs::read_dir(self.state.join("meta")) else { return Vec::new() };
        rd.flatten().filter_map(|e| read_json::<Meta>(&e.path())).collect()
    }

    /// The worktree's port slot (0 for the main checkout); assigns the lowest free one.
    pub fn slot(&self, path: &Path) -> u16 {
        if path == self.main {
            return 0;
        }
        let file = self.state.join("slots.json");
        let _l = lock(&self.state.join("slots.lock"), true, true);
        let mut slots: BTreeMap<String, u16> = read_json(&file).unwrap_or_default();
        let key = path.to_string_lossy().into_owned();
        if let Some(s) = slots.get(&key) {
            return *s;
        }
        slots.retain(|p, _| Path::new(p).is_dir());
        let used: std::collections::HashSet<u16> = slots.values().copied().collect();
        let s = (1..u16::MAX).find(|n| !used.contains(n)).unwrap_or(1);
        slots.insert(key, s);
        save_json(&file, &slots);
        s
    }

    /// The worktree's slot if it has one (no side effects; for listings).
    pub fn slot_peek(&self, path: &Path) -> Option<u16> {
        if path == self.main {
            return Some(0);
        }
        read_json::<BTreeMap<String, u16>>(&self.state.join("slots.json"))?.get(&*path.to_string_lossy()).copied()
    }

    fn free_slot(&self, path: &Path) {
        let file = self.state.join("slots.json");
        let _l = lock(&self.state.join("slots.lock"), true, true);
        let mut slots: BTreeMap<String, u16> = read_json(&file).unwrap_or_default();
        if slots.remove(&path.to_string_lossy().into_owned()).is_some() {
            save_json(&file, &slots);
        }
    }

    /// Port offset for local services in the checkout at `path`.
    pub fn port_offset(&self, path: &Path, cfg: &Config) -> u16 {
        self.slot(path).saturating_mul(cfg.port_stride.unwrap_or(10))
    }
}

/// Port offset for the checkout at `path`, cached for a minute (local services ask often).
pub fn port_offset_cached(path: &Path) -> u16 {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<std::collections::HashMap<PathBuf, (Instant, u16)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some((t, v)) = cache.lock().unwrap().get(path)
        && t.elapsed().as_secs() < 60
    {
        return *v;
    }
    let v = Repo::discover(path).map(|r| {
        let cfg = r.config(false).map(|c| c.0).unwrap_or_default();
        r.port_offset(path, &cfg)
    });
    let v = v.unwrap_or(0);
    cache.lock().unwrap().insert(path.to_path_buf(), (Instant::now(), v));
    v
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Template {
    pub generation: u32,
    /// Folder of this generation's tree.
    pub root: String,
    pub commit: String,
    pub base: String,
    pub built: u64,
    pub ms: u64,
    /// Input hash of each step that succeeded.
    pub hashes: BTreeMap<String, String>,
    pub steps: Vec<Ran>,
    /// How it was made: "copy" from the previous generation, or "checkout".
    pub how: String,
    /// The disk image holding the tree (macOS), whose volume `root` is while it's being built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Built without the steps' `warm` commands (the first build, which a `new` waits for): the
    /// hub builds it again with them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unwarmed: bool,
}

impl Template {
    /// git's record of the template's checkout (its index is what copies start from).
    fn admin(&self) -> PathBuf {
        PathBuf::from(format!("{}.admin", self.root))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    pub name: String,
    pub path: String,
    pub branch: Option<String>,
    pub base: String,
    pub created: u64,
    /// Agent or tool that asked for it (claude, t3code, orca, …); none for a person.
    pub by: Option<String>,
    /// "copy" (from the template), "checkout" (plain git worktree add) or "adopted" (made by
    /// another tool, set up by gittem).
    pub how: String,
    pub ms: u64,
    pub steps: Vec<Ran>,
    pub slot: u16,
    /// Its disk image, when it's a mounted copy of the template's (macOS).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct NewOpts {
    pub branch: String,
    /// Commit or branch to start a new branch from (default: the remote's default branch).
    pub base: Option<String>,
    /// Folder to create it in (default: `<root>/<name>`). May exist if empty.
    pub path: Option<PathBuf>,
    pub by: Option<String>,
    /// Whether an agent asked (configuration then comes from the remote's default branch).
    pub agent: bool,
    /// Don't run setup steps.
    pub no_setup: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Created {
    pub path: String,
    pub branch: String,
    pub how: String,
    pub ms: u64,
    pub steps: Vec<Ran>,
    pub port_offset: u16,
    pub notes: Vec<String>,
    /// Where the time went, ms per phase.
    pub phases: Vec<(String, u64)>,
}

/// A worktree folder name from a branch name.
pub fn folder_name(branch: &str) -> String {
    let s: String = branch
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '-' })
        .collect();
    let s = s.trim_matches(['-', '.']).to_string();
    if s.is_empty() { "worktree".into() } else { s }
}

#[derive(Debug, Clone, Default)]
pub struct RemoveOpts {
    /// Remove even with uncommitted changes (they go to the trash with it).
    pub force: bool,
    /// Also delete the branch, when all its commits are on the remote or in the base.
    pub delete_branch: bool,
    /// Delete at once instead of keeping it in the trash.
    pub purge: bool,
    pub agent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrashEntry {
    pub id: String,
    pub path: String,
    pub branch: Option<String>,
    pub head: String,
    pub removed: u64,
    /// Uncommitted files it had.
    pub changed: usize,
    pub admin: String,
    pub branch_deleted: bool,
    #[serde(default)]
    pub by: Option<String>,
    /// Its disk image's file in the trash entry's folder, when it was on one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Removed {
    pub path: String,
    pub trash: Option<String>,
    pub branch_deleted: bool,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Restored {
    pub path: String,
    /// What isn't as it was when it was removed.
    pub notes: Vec<String>,
}

/// Mount again the worktrees on disk images that aren't mounted: a restart unmounts them. Returns
/// the paths it mounted and the errors. The hub does this when it starts; `gm worktree mount` too.
pub fn mount_all(repo: &Repo) -> (Vec<PathBuf>, Vec<String>) {
    let (mut done, mut errors) = (Vec::new(), Vec::new());
    for m in repo.metas() {
        let Some(i) = &m.image else { continue };
        let (file, path) = (Path::new(i), PathBuf::from(&m.path));
        if !file.is_file() || image::is_mounted(&path) {
            continue;
        }
        match image::attach(file, &path, false) {
            Ok(()) => done.push(path),
            Err(e) => errors.push(format!("{}: {e:#}", m.path)),
        }
    }
    (done, errors)
}

#[cfg(test)]
mod tests;
