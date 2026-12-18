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
//! Commands from `.gittem/worktrees.yaml` come from the default branch on the remote when an agent
//! asks (an agent can edit its own copy), as with the secrets policy.

pub mod cli;
pub mod cow;
pub mod gitindex;
pub mod image;
pub mod integrate;
mod local;
pub mod steps;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

pub use steps::{Config, Ran, Step};

use crate::sysdetect::now_ms;

fn git_cmd(dir: &Path) -> Command {
    let mut c = Command::new(crate::sysdetect::git());
    c.arg("-C").arg(dir).args(["-c", "core.fsmonitor=false"]).env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null());
    c
}

/// Run git; stdout on success, the error text otherwise.
fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let o = git_cmd(dir).args(args).output().context("running git")?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        Err(anyhow!("git {}: {}", args.join(" "), String::from_utf8_lossy(&o.stderr).trim()))
    }
}

fn git_ok(dir: &Path, args: &[&str]) -> Option<String> {
    git(dir, args).ok().map(|s| s.trim().to_string())
}

#[cfg(test)]
thread_local! {
    /// Tests of the plain-checkout fallback turn copies off on their own thread.
    pub static NO_COPIES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Copy a template generation's tree to `dst`: in pieces on macOS, following the plan kept next
/// to it (see `cow`), made now if it's missing.
fn copy_template(root: &Path, dst: &Path) -> Result<(), cow::Unsupported> {
    #[cfg(test)]
    if NO_COPIES.with(|c| c.get()) {
        return Err(cow::Unsupported("copies are off in this test".into()));
    }
    if !cfg!(target_os = "macos") {
        return cow::copy(root, dst);
    }
    let plan = cow::Plan::cached(root, &cow::plan_path(root))
        .map_err(|e| cow::Unsupported(format!("reading {}: {e}", root.display())))?;
    cow::copy_tree(root, dst, &plan)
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
        let out = git(any, &["rev-parse", "--path-format=absolute", "--git-common-dir", "--show-object-format"])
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
        let text = if agent {
            let b = crate::hub::worktrees::default_branch(&self.main).unwrap_or_else(|| "main".into());
            let r = format!("origin/{}", b.trim_start_matches("origin/"));
            git(&self.main, &["show", &format!("{r}:{}", steps::CONFIG_FILE)]).ok().map(|t| (t, r))
        } else {
            std::fs::read_to_string(self.main.join(steps::CONFIG_FILE)).ok().map(|t| (t, "working copy".to_string()))
        };
        match text {
            Some((t, from)) => Ok((steps::parse(&t).map_err(|e| anyhow!(e))?, from)),
            None => Ok((Config::default(), "defaults".into())),
        }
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
        if git_ok(&self.main, &["rev-parse", "--verify", "--quiet", &remote]).is_some() { remote } else { b }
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
        let _ = write_json(&file, &slots);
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
            let _ = write_json(&file, &slots);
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

fn unique_admin(common: &Path, name: &str) -> String {
    let wt = common.join("worktrees");
    if !wt.join(name).exists() {
        return name.to_string();
    }
    (2..).map(|n| format!("{name}{n}")).find(|n| !wt.join(n).exists()).unwrap()
}

/// Register `tree` (a copy of a worktree whose index is at `index_from`) as a worktree with git's
/// record in `admin`, at commit `head`.
fn register_copy(
    repo: &Repo,
    tree: &Path,
    admin: &Path,
    head: &str,
    index_from: &Path,
    hidden: bool,
) -> Result<String> {
    std::fs::create_dir_all(admin)?;
    let common = if hidden { repo.common.to_string_lossy().into_owned() } else { "../..".into() };
    std::fs::write(admin.join("commondir"), format!("{common}\n"))?;
    std::fs::write(admin.join("gitdir"), format!("{}\n", tree.join(".git").display()))?;
    std::fs::write(admin.join("HEAD"), format!("{head}\n"))?;
    std::fs::write(tree.join(".git"), format!("gitdir: {}\n", admin.display()))?;
    let note = match std::fs::read(index_from)
        .map_err(anyhow::Error::from)
        .and_then(|b| gitindex::patch(&b, tree, repo.sha256))
    {
        Ok((bytes, p)) => {
            std::fs::write(admin.join("index"), bytes)?;
            format!("index carried over ({}/{} entries)", p.updated, p.entries)
        }
        Err(e) => {
            // git rebuilds stat data itself, once (slower first status).
            let _ = std::fs::copy(index_from, admin.join("index"));
            let _ = git(tree, &["update-index", "-q", "--refresh"]);
            format!("index refreshed by git ({e})")
        }
    };
    Ok(note)
}

/// Register `tree`, a mounted copy of a template's disk image, as a worktree with git's record in
/// `admin`, at commit `head`. Its files have the template's inodes and times, so the template's
/// index is right for it as it is.
fn register_image(
    repo: &Repo,
    tree: &Path,
    admin: &Path,
    head: &str,
    index_from: &Path,
    hidden: bool,
) -> Result<String> {
    std::fs::create_dir_all(admin)?;
    let common = if hidden { repo.common.to_string_lossy().into_owned() } else { "../..".into() };
    std::fs::write(admin.join("commondir"), format!("{common}\n"))?;
    std::fs::write(admin.join("gitdir"), format!("{}\n", tree.join(".git").display()))?;
    std::fs::write(admin.join("HEAD"), format!("{head}\n"))?;
    std::fs::write(tree.join(".git"), format!("gitdir: {}\n", admin.display()))?;
    std::fs::copy(index_from, admin.join("index")).context("copying the template's index")?;
    if !hidden {
        lock_admin(admin);
    }
    Ok("index carried over with the image".into())
}

/// Lock a worktree on a disk image in git's record: while it isn't mounted (after a restart),
/// `git worktree prune` would otherwise forget it, and `git worktree remove` would empty its volume.
fn lock_admin(admin: &Path) {
    let _ = std::fs::write(
        admin.join("locked"),
        "on a disk image that gm mounts (gm worktree mount); remove it with gm worktree rm\n",
    );
}

/// A copy of the template image `from` for a worktree named `name`, next to the other worktrees'
/// images.
fn clone_image(repo: &Repo, from: &Path, name: &str) -> Result<PathBuf> {
    let dir = repo.images_dir();
    if !dir.exists() {
        std::fs::create_dir_all(&dir)?;
        image::keep_out_of_backups(&dir);
    }
    let ext = from.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let file = dir.join(format!("{name}-{}.{ext}", now_ms()));
    let _shared = lock(&repo.template_dir().join("use.lock"), false, true);
    cow::copy(from, &file).map_err(|e| anyhow!("{e}"))?;
    Ok(file)
}

/// Whether checking out runs a hook (husky's folder of hooks counts).
/// Where the worktree at `path` keeps its post-checkout hook, when it has one.
fn post_checkout_hook(repo: &Repo, path: &Path) -> Option<PathBuf> {
    let dir = match git_ok(path, &["config", "--get", "core.hooksPath"]) {
        Some(h) if Path::new(&h).is_absolute() => PathBuf::from(h),
        Some(h) => path.join(h),
        None => repo.common.join("hooks"),
    };
    Some(dir.join("post-checkout")).filter(|h| h.is_file())
}

/// Put a copy of the template (detached at `at`) on its branch. When the branch starts at `at`,
/// files and index are right already and only HEAD moves: `git checkout` would first look at every
/// file (0.1–0.4 s, more on a volume just mounted). A post-checkout hook then runs as `git checkout`
/// would run it. Returns a note when the hook failed.
fn switch(
    repo: &Repo,
    path: &Path,
    checkout: &[String],
    start: Option<&str>,
    at: &str,
    base: &str,
) -> Result<Option<String>> {
    if start == Some(at) {
        let to_branch = |b: &str| {
            git(
                path,
                &[
                    "symbolic-ref",
                    "-m",
                    &format!("checkout: moving from {at} to {b}"),
                    "HEAD",
                    &format!("refs/heads/{b}"),
                ],
            )
        };
        let moved = match checkout {
            [b] => to_branch(b).map(|_| true)?,
            [nt, dash_b, b, _] if nt == "--no-track" && dash_b == "-b" => {
                git(
                    path,
                    &["update-ref", "-m", &format!("branch: Created from {base}"), &format!("refs/heads/{b}"), at, ""],
                )?;
                to_branch(b).map(|_| true)?
            }
            _ => false,
        };
        if moved {
            if post_checkout_hook(repo, path).is_none() {
                return Ok(None);
            }
            // The arguments `git checkout` gives it: previous HEAD, new HEAD, 1 for a branch.
            return Ok(git(path, &["hook", "run", "--ignore-missing", "post-checkout", "--", at, at, "1"]).err().map(
                |e| format!("the post-checkout hook failed: {}", e.to_string().lines().last().unwrap_or_default()),
            ));
        }
    }
    let mut args: Vec<&str> = vec!["checkout", "-q", "-f"];
    args.extend(checkout.iter().map(String::as_str));
    git(path, &args).map(|_| None)
}

fn admin_of(tree: &Path) -> Option<PathBuf> {
    let t = std::fs::read_to_string(tree.join(".git")).ok()?;
    let p = PathBuf::from(t.trim().strip_prefix("gitdir:")?.trim());
    Some(if p.is_absolute() { p } else { tree.join(p) })
}

/// Env for setup steps and teardown commands.
fn step_env(repo: &Repo, path: &Path, cfg: &Config) -> BTreeMap<String, String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let id = blake3::hash(path.to_string_lossy().as_bytes()).to_hex()[..8].to_string();
    BTreeMap::from([
        ("GITTEM_WORKTREE".to_string(), path.to_string_lossy().into_owned()),
        ("GITTEM_WORKTREE_NAME".to_string(), name),
        ("GITTEM_WORKTREE_ID".to_string(), id),
        ("GITTEM_MAIN_CHECKOUT".to_string(), repo.main.to_string_lossy().into_owned()),
        // The template takes no slot.
        (
            "GITTEM_PORT_OFFSET".to_string(),
            if path.starts_with(repo.template_dir()) { 0 } else { repo.port_offset(path, cfg) }.to_string(),
        ),
    ])
}

/// Run the steps that are needed: all without a template, else those whose inputs differ from the
/// template's or whose outputs are missing.
fn run_steps(
    repo: &Repo,
    path: &Path,
    cfg: &Config,
    steps: &[Step],
    template: Option<&Template>,
    log: &dyn Fn(&str),
) -> Vec<Ran> {
    let env = step_env(repo, path, cfg);
    let mut out = Vec::new();
    let hashes = steps::input_hashes(path, steps);
    // A template recorded by an older gm hashed differently: hash its tree again, once.
    let rehashed: Option<BTreeMap<String, String>> = template
        .filter(|t| t.image.is_none() && t.hashes.values().any(|h| !h.starts_with(steps::HASH_VERSION)))
        .map(|t| {
            let st: Vec<Step> = steps.iter().filter(|s| t.hashes.contains_key(&s.name)).cloned().collect();
            st.iter().map(|s| s.name.clone()).zip(steps::input_hashes(Path::new(&t.root), &st)).collect()
        });
    for (s, hash) in steps.iter().zip(hashes) {
        let why = match template.and_then(|t| rehashed.as_ref().unwrap_or(&t.hashes).get(&s.name)) {
            _ if s.always && template.is_some() => Some("runs in every worktree"),
            None if template.is_some() => Some("not in the template"),
            None => Some("new"),
            Some(h) if *h != hash => Some("inputs changed"),
            Some(_) if !s.outputs.is_empty() && !steps::has_outputs(path, s) => Some("outputs missing"),
            Some(_) => None,
        };
        if let Some(why) = why {
            log(&format!("{}: {} ({why})", s.name, s.run));
            let r = steps::run(path, s, why, &env);
            log(&format!("{}: {} in {:.1}s", s.name, if r.ok { "done" } else { "FAILED" }, r.ms as f64 / 1000.0));
            out.push(r);
        }
    }
    out
}

/// Copy untracked files (local env files by default) from the main checkout.
fn copy_files(repo: &Repo, path: &Path, cfg: &Config) -> usize {
    let patterns: Vec<String> = match &cfg.copy {
        Some(p) => p.clone(),
        // A repo whose secrets gittem manages has them in the store, for every checkout: copying
        // .env files would hand them to agents.
        None if repo.main.join(crate::secrets::POLICY_FILE).is_file() => Vec::new(),
        None => steps::DEFAULT_COPY.iter().map(|s| s.to_string()).collect(),
    };
    if patterns.is_empty() {
        return 0;
    }
    let found = local::find(&repo.main, &patterns, &repo.state.join("local-files.json"));
    let mut n = 0;
    for rel in found {
        let (src, dst) = (repo.main.join(&rel), path.join(&rel));
        if dst.exists() {
            continue;
        }
        if let Some(p) = dst.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        if cow::copy(&src, &dst).is_ok() || std::fs::copy(&src, &dst).is_ok() {
            n += 1;
        }
    }
    n
}

fn branch_exists(repo: &Repo, b: &str) -> bool {
    git_ok(&repo.main, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{b}")]).is_some()
}

/// Where `branch` is checked out, if anywhere.
fn checked_out_at(repo: &Repo, branch: &str) -> Option<PathBuf> {
    crate::hub::worktrees::list(&repo.main).into_iter().find(|w| w.branch.as_deref() == Some(branch)).map(|w| w.path)
}

/// Make a worktree for `o.branch`.
pub fn new(repo: &Repo, o: &NewOpts, log: &dyn Fn(&str)) -> Result<Created> {
    let t0 = Instant::now();
    let (cfg, from) = repo.config(o.agent)?;
    let branch = o.branch.trim().to_string();
    if !valid_branch_name(&branch) {
        bail!("{branch:?} is not a valid branch name");
    }
    // Which of the branch and its remote counterpart exist: one git call.
    let remote = format!("origin/{branch}");
    let (local_ref, remote_ref) = (format!("refs/heads/{branch}"), format!("refs/remotes/{remote}"));
    let refs = git_ok(&repo.main, &["for-each-ref", "--format=%(refname) %(objectname)", &local_ref, &remote_ref])
        .unwrap_or_default();
    let tip = |r: &str| refs.lines().find_map(|l| l.strip_prefix(r)?.strip_prefix(' ').map(String::from));
    let local_tip = tip(&local_ref);
    let (local, on_remote) = (local_tip.is_some(), tip(&remote_ref).is_some());
    if local && let Some(at) = checked_out_at(repo, &branch) {
        bail!("{branch} is already checked out at {}", at.display());
    }
    let name = folder_name(&branch);
    let path = match &o.path {
        Some(p) if p.is_absolute() => p.clone(),
        Some(p) => std::env::current_dir()?.join(p),
        None => repo.root(&cfg).join(&name),
    };
    if path.exists() {
        let empty = std::fs::read_dir(&path).map(|mut d| d.next().is_none()).unwrap_or(false);
        if !empty {
            bail!("{} already exists and isn't empty", path.display());
        }
        std::fs::remove_dir(&path)?;
    }
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    // What to check out: the branch if it exists here or on the remote, else a new one from base.
    // `start` is the commit it starts at, when known.
    let (checkout, base, start): (Vec<String>, String, Option<String>) = if local {
        (vec![branch.clone()], branch.clone(), local_tip)
    } else if on_remote {
        (vec!["-b".into(), branch.clone(), "--track".into(), remote.clone()], remote.clone(), None)
    } else {
        let base = o.base.clone().filter(|b| !b.trim().is_empty()).unwrap_or_else(|| repo.base());
        let at = git(&repo.main, &["rev-parse", "--verify", "--quiet", &format!("{base}^{{commit}}")])
            .map_err(|_| anyhow!("base {base} doesn't exist"))?;
        (vec!["--no-track".into(), "-b".into(), branch.clone(), base.clone()], base, Some(at.trim().to_string()))
    };
    let mut notes = vec![format!("configuration: {from}")];
    let mut phases: Vec<(String, u64)> = Vec::new();
    let mut lap = Instant::now();
    let mut mark = |name: &str, phases: &mut Vec<(String, u64)>| {
        phases.push((name.to_string(), lap.elapsed().as_millis() as u64));
        lap = Instant::now();
    };
    let mut template = repo.template();
    if template.is_none() && !o.no_setup && !steps::steps(&repo.main, &cfg).is_empty() {
        log(
            "building this repository's template once: a checkout with its packages installed, which every new worktree copies",
        );
        // Build caches (`warm`) are filled later, in the background.
        match build_template_with(repo, &cfg, false, log) {
            Ok(t) => template = Some(t),
            Err(e) => notes.push(format!("no template: {e}")),
        }
    }
    let mut how = "checkout";
    // This worktree's steps, worked out once it's checked out (listing tracked files costs tens
    // of milliseconds in a big repository).
    let mut wt_steps: Option<Vec<Step>> = None;
    // The worktree's disk image, when it's a mounted copy of the template's.
    let mut img: Option<PathBuf> = None;
    if let Some(t) = &template {
        let admin_name = unique_admin(&repo.common, &name);
        let admin = repo.common.join("worktrees").join(&admin_name);
        // Undo a copy that didn't work out.
        let undo = |img: &Option<PathBuf>| {
            match img {
                Some(f) => image::detach_in_background(&path, std::slice::from_ref(f)),
                None => {
                    let _ = std::fs::remove_dir_all(&path);
                }
            }
            let _ = std::fs::remove_dir_all(&admin);
        };
        let copied: Result<(), String> = if let Some(taken) = take_spare(repo, t, &path, &admin) {
            img = taken;
            mark("spare", &mut phases);
            notes.push("took the ready copy".into());
            Ok(())
        } else if let Some(timg) = &t.image {
            match clone_image(repo, Path::new(timg), &name) {
                Err(e) => Err(format!("copying the template's disk image: {e:#}")),
                Ok(file) => {
                    mark("clone image", &mut phases);
                    match image::attach(&file, &path, false) {
                        Err(e) => {
                            let _ = std::fs::remove_file(&file);
                            let _ = std::fs::remove_dir(&path);
                            Err(format!("mounting the template's disk image: {e:#}"))
                        }
                        Ok(()) => {
                            mark("mount", &mut phases);
                            img = Some(file);
                            let note = register_image(repo, &path, &admin, &t.commit, &t.admin().join("index"), false)
                                .inspect_err(|_| undo(&img))?;
                            notes.push(note);
                            mark("register", &mut phases);
                            Ok(())
                        }
                    }
                }
            }
        } else {
            let _shared = lock(&repo.template_dir().join("use.lock"), false, true);
            let c = copy_template(Path::new(&t.root), &path);
            mark("copy", &mut phases);
            if c.is_ok() {
                let r = register_copy(repo, &path, &admin, &t.commit, &t.admin().join("index"), false);
                drop(_shared);
                let note = r.inspect_err(|_| undo(&None))?;
                notes.push(note);
                mark("register", &mut phases);
            }
            c.map_err(|e| e.to_string())
        };
        match copied {
            Ok(()) => {
                match switch(repo, &path, &checkout, start.as_deref(), &t.commit, &base) {
                    Ok(note) => notes.extend(note),
                    Err(e) => {
                        undo(&img);
                        return Err(e);
                    }
                }
                mark("checkout", &mut phases);
                let st = steps::steps(&path, &cfg);
                let moved = steps::relocate_venvs(&path, Path::new(&t.root), &st);
                wt_steps = Some(st);
                if moved > 0 {
                    notes.push(format!("{moved} virtualenv(s) moved"));
                }
                mark("relocate", &mut phases);
                how = "copy";
            }
            Err(e) => notes.push(format!("plain checkout: {e}")),
        }
    }
    if how == "checkout" {
        let p = path.to_string_lossy().into_owned();
        let mut args: Vec<&str> = vec!["worktree", "add", "-q"];
        if checkout.len() == 1 {
            args.extend([p.as_str(), checkout[0].as_str()]);
        } else if checkout.contains(&"--track".to_string()) {
            args.extend(["--track", "-b", &branch, p.as_str(), remote.as_str()]);
        } else {
            args.extend(["--no-track", "-b", &branch, p.as_str(), base.as_str()]);
        }
        git(&repo.main, &args)?;
        mark("checkout", &mut phases);
    }
    let copied = copy_files(repo, &path, &cfg);
    mark("local files", &mut phases);
    if copied > 0 {
        notes.push(format!("{copied} local file(s) copied from the main checkout"));
    }
    let ran = if o.no_setup {
        Vec::new()
    } else {
        let st = wt_steps.unwrap_or_else(|| steps::steps(&path, &cfg));
        run_steps(repo, &path, &cfg, &st, template.as_ref().filter(|_| how == "copy"), log)
    };
    mark("setup steps", &mut phases);
    let slot = repo.slot(&path);
    let ms = t0.elapsed().as_millis() as u64;
    let meta = Meta {
        name: name.clone(),
        path: path.to_string_lossy().into_owned(),
        branch: Some(branch.clone()),
        base,
        created: now_ms(),
        by: o.by.clone(),
        how: how.into(),
        ms,
        steps: ran.clone(),
        slot,
        image: img.map(|p| p.to_string_lossy().into_owned()),
    };
    let _ = write_json(&repo.meta_path(&folder_name(&meta.path)), &meta);
    // The next ready copy, once this one's writes are done (an APFS clone slows writes meanwhile).
    if how == "copy" {
        refill_in_background(repo);
    }
    Ok(Created {
        path: meta.path,
        branch,
        how: how.into(),
        ms,
        steps: ran,
        port_offset: repo.port_offset(&path, &cfg),
        notes,
        phases,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Spare {
    generation: u32,
    /// For a template on a disk image: the copy's image, and where it's mounted (next to the
    /// worktrees: a mount point can only be renamed within its folder).
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    mount: Option<String>,
}

impl Spare {
    /// Whether it can be taken now (a restart unmounts an image's copy).
    fn ready(&self, dir: &Path) -> bool {
        match &self.mount {
            Some(m) => image::is_mounted(Path::new(m)),
            None => dir.join("tree").is_dir(),
        }
    }
}

/// Prefix of the ready copy's mount point, in the folder new worktrees go to.
const SPARE_MOUNT: &str = ".gm-spare-";

/// Whether to keep a ready copy of the template. `GITTEM_SPARE=0` turns it off, for a disk that is
/// short of room (a copy shares its file contents with the template, but each file still costs a
/// little metadata) or to time new worktrees without it.
pub fn spare_enabled() -> bool {
    std::env::var("GITTEM_SPARE").map(|v| v != "0").unwrap_or(true)
}

/// Prepare a copy of the template, registered and with its index carried over, so the next new
/// worktree only renames it into place. Returns whether it made one.
pub fn fill_spare(repo: &Repo) -> Result<bool> {
    let Some(t) = repo.template() else { return Ok(false) };
    let dir = repo.template_dir().join("spare");
    let Some(_l) = lock(&repo.template_dir().join("spare.lock"), true, false) else { return Ok(false) };
    let old = read_json::<Spare>(&dir.join("spare.json"));
    if old.as_ref().is_some_and(|s| s.generation == t.generation && s.ready(&dir)) {
        return Ok(false);
    }
    hold_off(repo);
    // An older template's copy, or one a restart unmounted: out of the way at once, deleted after.
    if let Some(Spare { image: Some(i), mount: Some(m), .. }) = &old {
        image::detach_in_background(Path::new(m), &[PathBuf::from(i)]);
    }
    if dir.exists() {
        delete_in_background(&dir)?;
    }
    std::fs::create_dir_all(&dir)?;
    let spare = match &t.image {
        Some(timg) => {
            let cfg = repo.config(false).map(|c| c.0).unwrap_or_default();
            let mount = repo.root(&cfg).join(format!("{SPARE_MOUNT}{}", now_ms()));
            let file = clone_image(repo, Path::new(timg), "spare")?;
            if let Err(e) = image::attach(&file, &mount, false) {
                let _ = std::fs::remove_file(&file);
                let _ = std::fs::remove_dir(&mount);
                return Err(e);
            }
            if let Err(e) = register_image(repo, &mount, &dir.join("admin"), &t.commit, &t.admin().join("index"), true)
            {
                image::detach_in_background(&mount, &[file]);
                return Err(e);
            }
            // A volume just mounted reads each file's metadata and each folder from the image:
            // done now, so the first `git status` in the worktree that takes it doesn't (0.47 s
            // against 0.17 s on typescript's 70,000 files).
            let _ = git(&mount, &["status", "--porcelain"]);
            Spare {
                generation: t.generation,
                image: Some(file.to_string_lossy().into_owned()),
                mount: Some(mount.to_string_lossy().into_owned()),
            }
        }
        None => {
            let _shared = lock(&repo.template_dir().join("use.lock"), false, true);
            copy_template(Path::new(&t.root), &dir.join("tree"))?;
            register_copy(repo, &dir.join("tree"), &dir.join("admin"), &t.commit, &t.admin().join("index"), true)?;
            Spare { generation: t.generation, image: None, mount: None }
        }
    };
    write_json(&dir.join("spare.json"), &spare)?;
    let _ = std::fs::remove_file(repo.template_dir().join("spare.hurry"));
    Ok(true)
}

/// Set by refill_in_background: how long the refill waits before copying, so the copy doesn't
/// compete with the first commands in the worktree just taken. With the copy running at once, the
/// first `git status` on next.js took 1.4–1.5 s instead of 1.0 s; running it as background work
/// instead made it 4× slower (47 s against 11 s) without curing that.
pub(crate) const REFILL_DELAY_ENV: &str = "GITTEM_REFILL_DELAY_MS";
const REFILL_DELAY_MS: u64 = 2000;

/// The refill's wait. A `new` waiting for the spare (`spare.hurry`, see take_spare) ends it.
fn hold_off(repo: &Repo) {
    let ms = std::env::var(REFILL_DELAY_ENV).ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let hurry = repo.template_dir().join("spare.hurry");
    let until = Instant::now() + std::time::Duration::from_millis(ms);
    while Instant::now() < until && !hurry.exists() {
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let _ = std::fs::remove_file(&hurry);
}

/// How long `new` waits for a copy being made before making its own.
const SPARE_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

/// Move the ready copy to `path`, with git's record at `admin`. None when there is none (or it's
/// being made, or it's of an older template, or it's on a disk image mounted in another folder
/// than `path`'s); else the copy's disk image, if it has one.
fn take_spare(repo: &Repo, t: &Template, path: &Path, admin: &Path) -> Option<Option<PathBuf>> {
    if !spare_enabled() {
        return None;
    }
    let dir = repo.template_dir().join("spare");
    // A copy being made is waited for: it's further along than one started now, which would
    // also compete with it for the disk.
    let waited = Instant::now();
    let mut hurried = false;
    let _l = loop {
        if let Some(l) = lock(&repo.template_dir().join("spare.lock"), true, false) {
            break l;
        }
        // A refill holding off (see hold_off) starts now.
        if !hurried {
            hurried = true;
            let _ = std::fs::write(repo.template_dir().join("spare.hurry"), "");
        }
        if waited.elapsed() > SPARE_WAIT {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let s = read_json::<Spare>(&dir.join("spare.json")).filter(|s| s.generation == t.generation && s.ready(&dir))?;
    let _ = std::fs::create_dir_all(admin.parent().unwrap_or(admin));
    let img = match (&s.image, &s.mount) {
        (Some(i), Some(m)) => {
            let mount = PathBuf::from(m);
            let folder = |p: &Path| p.parent().and_then(|p| p.canonicalize().ok());
            if folder(path).is_none() || folder(path) != folder(&mount) {
                return None;
            }
            std::fs::rename(dir.join("admin"), admin).ok()?;
            if std::fs::rename(&mount, path).is_err() {
                let _ = std::fs::rename(admin, dir.join("admin"));
                return None;
            }
            lock_admin(admin);
            Some(PathBuf::from(i))
        }
        _ => {
            std::fs::rename(dir.join("tree"), path).ok()?;
            if std::fs::rename(dir.join("admin"), admin).is_err() {
                let _ = std::fs::rename(path, dir.join("tree"));
                return None;
            }
            None
        }
    };
    let _ = std::fs::remove_file(dir.join("spare.json"));
    let ok = std::fs::write(admin.join("commondir"), "../..\n").is_ok()
        && std::fs::write(admin.join("gitdir"), format!("{}\n", path.join(".git").display())).is_ok()
        && std::fs::write(path.join(".git"), format!("gitdir: {}\n", admin.display())).is_ok();
    ok.then_some(img)
}

/// Make the next ready copy in a process of its own (it outlives a CLI call).
pub fn refill_in_background(repo: &Repo) {
    if cfg!(test) || !spare_enabled() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let mut c = Command::new(exe);
    c.args(["worktree", "template", "spare"])
        .current_dir(&repo.main)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    use std::os::unix::process::CommandExt;
    c.process_group(0);
    c.env(REFILL_DELAY_ENV, REFILL_DELAY_MS.to_string());
    let _ = c.spawn();
}

/// Build (or bring up to date) the template at the remote's default branch. Another build already
/// running makes this one return that build's result when it's done.
pub fn build_template(repo: &Repo, cfg: &Config, log: &dyn Fn(&str)) -> Result<Template> {
    build_template_with(repo, cfg, true, log)
}

/// Build the template; with `warm`, the steps' warm commands run too.
pub fn build_template_with(repo: &Repo, cfg: &Config, warm: bool, log: &dyn Fn(&str)) -> Result<Template> {
    let t0 = Instant::now();
    let dir = repo.template_dir();
    if !dir.exists() {
        std::fs::create_dir_all(&dir)?;
        image::keep_out_of_backups(&dir);
    }
    let Some(_build) = lock(&dir.join("build.lock"), true, false) else {
        log("another template build is running: waiting for it");
        let _w = lock(&dir.join("build.lock"), true, true);
        return repo.template().ok_or_else(|| anyhow!("the other build made no template"));
    };
    let base = repo.base();
    let commit = git_ok(&repo.main, &["rev-parse", "--verify", "--quiet", &format!("{base}^{{commit}}")])
        .ok_or_else(|| anyhow!("{base} doesn't exist"))?;
    let prev = repo.template();
    let on_image = image::wanted(cfg.store.as_deref(), &repo.main);
    // Up to date, unless it's to move into a disk image (or out of one), or to be warmed.
    if prev.as_ref().is_some_and(|t| t.commit == commit && t.image.is_some() == on_image && !(warm && t.unwarmed)) {
        return Ok(prev.unwrap());
    }
    let generation = prev.as_ref().map(|t| t.generation + 1).unwrap_or(1);
    // On a disk image, the tree is the image's volume, mounted while it's built.
    let file = image::format().filter(|_| on_image).map(|f| dir.join(format!("gen-{generation}.{}", f.ext())));
    let root = dir.join(if file.is_some() { format!("gen-{generation}.mnt") } else { format!("gen-{generation}") });
    let admin = PathBuf::from(format!("{}.admin", root.display()));
    // What a build that died left behind.
    let _ = image::detach(&root, true);
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&admin);
    if let Some(f) = &file {
        let _ = std::fs::remove_file(f);
        image::exclude_volume_files(&repo.common);
    }
    let g = Generation { file: file.as_deref(), root: &root, admin: &admin, commit: &commit, base: &base };
    let built = build_tree(repo, cfg, prev.as_ref(), &g, warm, log);
    // An image is detached once built, so copies of its file are whole.
    if file.is_some() {
        let sealed = image::detach(&root, true);
        if built.is_ok() {
            sealed?;
        }
    }
    let Built { how, ran, hashes, unwarmed } = built?;
    // How to copy it in pieces, worked out now rather than on the first `new`.
    if cfg!(target_os = "macos") && file.is_none() {
        let _ = std::fs::remove_file(cow::plan_path(&root));
        let _ = cow::Plan::cached(&root, &cow::plan_path(&root));
    }
    let t = Template {
        generation,
        root: root.to_string_lossy().into_owned(),
        commit,
        base,
        built: now_ms(),
        ms: t0.elapsed().as_millis() as u64,
        hashes,
        steps: ran,
        how: how.into(),
        image: file.map(|f| f.to_string_lossy().into_owned()),
        unwarmed,
    };
    write_json(&dir.join(format!("gen-{generation}.json")), &t)?;
    // Switch, and move older generations aside once nobody is copying from them (a rename, so
    // new worktrees wait only a moment); delete them after letting go.
    let old = dir.join("old");
    {
        let _x = lock(&dir.join("use.lock"), true, true);
        std::fs::write(dir.join("current"), format!("{generation}\n"))?;
        std::fs::create_dir_all(&old)?;
        for e in std::fs::read_dir(&dir)?.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let g: Option<u32> = n.strip_prefix("gen-").and_then(|r| r.split('.').next()).and_then(|r| r.parse().ok());
            if g.is_some_and(|g| g < generation) {
                // A mount point can't move to another folder (nor should its volume be deleted).
                let _ = image::detach(&e.path(), true);
                let _ = std::fs::rename(e.path(), old.join(&n));
            }
        }
    }
    if old.exists() {
        let _ = delete_in_background(&old);
    }
    refill_in_background(repo);
    Ok(t)
}

/// Where a new template generation goes, and what it holds.
struct Generation<'a> {
    /// Its disk image, when it's on one.
    file: Option<&'a Path>,
    /// Its tree: the image's volume, or a folder.
    root: &'a Path,
    /// Its `.git/worktrees`-style admin folder.
    admin: &'a Path,
    commit: &'a str,
    /// The branch `commit` is the tip of.
    base: &'a str,
}

/// How a generation's tree was made.
struct Built {
    /// "copy" or "checkout".
    how: &'static str,
    ran: Vec<Ran>,
    /// Each ready step's input hash.
    hashes: BTreeMap<String, String>,
    /// Build caches weren't filled.
    unwarmed: bool,
}

/// Make the template's tree at `g.root` (in the image `g.file`, when there is one): a copy of the
/// previous generation moved to `g.commit`, else a checkout of it, then the setup steps that need
/// to run.
fn build_tree(
    repo: &Repo,
    cfg: &Config,
    prev: Option<&Template>,
    g: &Generation,
    warm: bool,
    log: &dyn Fn(&str),
) -> Result<Built> {
    let Generation { file, root, admin, commit, base } = *g;
    let mut how = "checkout";
    // The previous generation, when it's of the same kind.
    let from = prev.filter(|p| p.image.is_some() == file.is_some());
    if let Some(p) = from {
        let copied = match (file, &p.image) {
            (Some(f), Some(pimg)) => cow::copy(Path::new(pimg), f).is_ok() && image::attach(f, root, false).is_ok(),
            _ => copy_template(Path::new(&p.root), root).is_ok(),
        };
        if copied {
            let index = p.admin().join("index");
            if file.is_some() {
                register_image(repo, root, admin, &p.commit, &index, true)?;
            } else {
                register_copy(repo, root, admin, &p.commit, &index, true)?;
            }
            git(root, &["checkout", "-q", "-f", "--detach", commit])?;
            how = "copy";
        }
    }
    if how == "checkout" {
        let _ = image::detach(root, true);
        let _ = std::fs::remove_dir_all(root);
        match file {
            Some(f) => {
                let _ = std::fs::remove_file(f);
                image::create(f, &format!("{}-gittem", repo.name))?;
                image::attach(f, root, false)?;
                // Spotlight leaves the volume alone (git ignores the file, see image::VOLUME_FILES).
                let _ = std::fs::write(root.join(".metadata_never_index"), "");
            }
            None => std::fs::create_dir_all(root)?,
        }
        std::fs::create_dir_all(admin)?;
        std::fs::write(admin.join("commondir"), format!("{}\n", repo.common.display()))?;
        std::fs::write(admin.join("gitdir"), format!("{}\n", root.join(".git").display()))?;
        std::fs::write(admin.join("HEAD"), format!("{commit}\n"))?;
        std::fs::write(root.join(".git"), format!("gitdir: {}\n", admin.display()))?;
        log(&format!("checking out {base} ({})", &commit[..commit.len().min(10)]));
        git(root, &["reset", "-q", "--hard", commit])?;
    }
    let st = steps::steps(root, cfg);
    if let Some(p) = from.filter(|_| how == "copy") {
        steps::relocate_venvs(root, Path::new(&p.root), &st);
    }
    let mut ran = run_steps(repo, root, cfg, &st, from.filter(|_| how == "copy"), log);
    // Build caches every copy inherits; a failure leaves what was built and changes nothing else.
    let warms: Vec<&Step> =
        st.iter().filter(|s| s.warm.is_some() && ran.iter().all(|r| r.name != s.name || r.ok)).collect();
    if warm && !warms.is_empty() {
        let env = step_env(repo, root, cfg);
        for s in warms.iter().copied() {
            let w = Step {
                name: format!("{} (warm)", s.name),
                run: s.warm.clone().unwrap_or_default(),
                always: false,
                warm: None,
                ..s.clone()
            };
            log(&format!("{}: {}", w.name, w.run));
            let r = steps::run(root, &w, "fills the build cache", &env);
            log(&format!(
                "{}: {} in {:.1}s",
                w.name,
                if r.ok { "done" } else { "FAILED (copies get what was built)" },
                r.ms as f64 / 1000.0
            ));
            ran.push(r);
        }
    }
    let unwarmed = !warm && !warms.is_empty();
    // Hashes: carried over for steps that didn't need to run, new for those that ran and worked.
    let mut hashes = BTreeMap::new();
    for (s, h) in st.iter().zip(steps::input_hashes(root, &st)) {
        let ran_ok = ran.iter().find(|r| r.name == s.name).map(|r| r.ok);
        let carried =
            from.and_then(|p| p.hashes.get(&s.name)).is_some_and(|p| *p == h || !p.starts_with(steps::HASH_VERSION));
        if ran_ok == Some(true) || (ran_ok.is_none() && carried) {
            hashes.insert(s.name.clone(), h);
        }
    }
    // The index's stat data must match the files the steps touched, or every copy hashes them
    // again on its first `git status` (0.3 s more on cal.com).
    let _ = git(root, &["update-index", "-q", "--refresh"]);
    Ok(Built { how, ran, hashes, unwarmed })
}

/// Set up a worktree another tool made: copy the template's installed folders in, then run the
/// steps that are still needed.
pub fn setup(path: &Path, by: Option<String>, agent: bool, log: &dyn Fn(&str)) -> Result<Created> {
    let path = path.canonicalize()?;
    let top = PathBuf::from(git(&path, &["rev-parse", "--show-toplevel"])?.trim());
    let repo = Repo::discover(&top)?;
    // One setup of a worktree at a time: the hub may be setting up one another tool just made.
    let _l = lock(&setup_lock(&repo, &top), true, true);
    setup_in(&repo, &top, by, agent, log)
}

fn setup_lock(repo: &Repo, top: &Path) -> PathBuf {
    repo.state.join("setup").join(format!("{}.lock", folder_name(&top.to_string_lossy())))
}

/// Set up a worktree another tool just made, as the hub does: with the committed configuration,
/// and only if nothing else has set it up or is setting it up. `None` when it was left alone.
pub fn setup_new(repo: &Repo, path: &Path, by: &str) -> Result<Option<Created>> {
    let top = path.canonicalize()?;
    let Some(_l) = lock(&setup_lock(repo, &top), true, false) else { return Ok(None) };
    if repo.meta_for(&top).is_some() || top == repo.main {
        return Ok(None);
    }
    setup_in(repo, &top, Some(by.to_string()), true, &|_| {}).map(Some)
}

fn setup_in(repo: &Repo, top: &Path, by: Option<String>, agent: bool, log: &dyn Fn(&str)) -> Result<Created> {
    let t0 = Instant::now();
    let top = top.to_path_buf();
    let (cfg, from) = repo.config(agent)?;
    let mut notes = vec![format!("configuration: {from}")];
    let mut phases: Vec<(String, u64)> = Vec::new();
    let mut lap = Instant::now();
    let mut mark = |name: &str, phases: &mut Vec<(String, u64)>| {
        phases.push((name.to_string(), lap.elapsed().as_millis() as u64));
        lap = Instant::now();
    };
    let template = repo.template();
    let top_steps = steps::steps(&top, &cfg);
    let mut copied = 0;
    if template.as_ref().is_some_and(|t| t.image.is_some()) && top != repo.main {
        // Files can share blocks only within one volume, and the template's is a disk image.
        notes.push("the template is on a disk image, so its installed folders can't be shared with a worktree made elsewhere: the setup steps run here (worktrees made by `gm worktree new` don't need them)".into());
    } else if let Some(t) = &template
        && top != repo.main
    {
        let troot = Path::new(&t.root);
        let _shared = lock(&repo.template_dir().join("use.lock"), false, true);
        let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
        for s in steps::steps(troot, &cfg) {
            for out in steps::output_dirs(troot, &s) {
                let Ok(rel) = out.strip_prefix(troot) else { continue };
                let dst = top.join(rel);
                if !dst.exists() && dst.parent().is_some_and(Path::exists) && !pairs.iter().any(|p| p.1 == dst) {
                    pairs.push((out, dst));
                }
            }
        }
        // Each in pieces where it's big (see `cow`): the template's plan covers its folders.
        let plan = if cfg!(target_os = "macos") { cow::Plan::cached(troot, &cow::plan_path(troot)).ok() } else { None };
        let results: Vec<Result<(), cow::Unsupported>> = pairs
            .iter()
            .map(|(src, dst)| {
                let rel = src.strip_prefix(troot).map(|r| r.to_string_lossy().into_owned()).unwrap_or_default();
                match plan.as_ref().and_then(|p| p.under(&rel)) {
                    Some(sub) => cow::copy_tree(src, dst, &sub),
                    None => cow::copy(src, dst),
                }
            })
            .collect();
        copied = results.iter().filter(|r| r.is_ok()).count();
        if let Some(Err(e)) = results.iter().find(|r| r.is_err()) {
            notes.push(format!("can't copy installed folders: {e}"));
        }
        drop(_shared);
        mark("copy installed folders", &mut phases);
        let moved = steps::relocate_venvs(&top, troot, &top_steps);
        if copied > 0 {
            notes.push(format!(
                "{copied} installed folder(s) copied from the template{}",
                if moved > 0 { format!(", {moved} virtualenv(s) moved") } else { String::new() }
            ));
        }
    }
    mark("relocate", &mut phases);
    let files = copy_files(repo, &top, &cfg);
    mark("local files", &mut phases);
    if files > 0 {
        notes.push(format!("{files} local file(s) copied from the main checkout"));
    }
    let ran = run_steps(repo, &top, &cfg, &top_steps, template.as_ref().filter(|_| copied > 0), log);
    mark("setup steps", &mut phases);
    let branch = git_ok(&top, &["symbolic-ref", "--quiet", "--short", "HEAD"]);
    let slot = repo.slot(&top);
    let ms = t0.elapsed().as_millis() as u64;
    if top != repo.main {
        let meta = Meta {
            name: folder_name(&top.file_name().unwrap_or_default().to_string_lossy()),
            path: top.to_string_lossy().into_owned(),
            branch: branch.clone(),
            base: repo.base(),
            created: now_ms(),
            by,
            how: "adopted".into(),
            ms,
            steps: ran.clone(),
            slot,
            image: None,
        };
        let _ = write_json(&repo.meta_path(&folder_name(&meta.path)), &meta);
    }
    Ok(Created {
        path: top.to_string_lossy().into_owned(),
        branch: branch.unwrap_or_default(),
        how: "adopted".into(),
        ms,
        steps: ran,
        port_offset: repo.port_offset(&top, &cfg),
        notes,
        phases,
    })
}

/// Run the configured teardown commands in a worktree.
pub fn teardown(repo: &Repo, path: &Path, cfg: &Config) -> Vec<Ran> {
    let env = step_env(repo, path, cfg);
    cfg.teardown
        .iter()
        .enumerate()
        .map(|(i, c)| {
            steps::run(
                path,
                &Step { name: format!("teardown {}", i + 1), run: c.clone(), ..Default::default() },
                "remove",
                &env,
            )
        })
        .collect()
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

/// The worktree that `target` (a path inside it, or a folder or branch name) names.
pub fn resolve(repo: &Repo, target: &str) -> Result<PathBuf> {
    let list = crate::hub::worktrees::list(&repo.main);
    let p = Path::new(target);
    if p.exists() {
        let c = p.canonicalize()?;
        if let Some(w) = list.iter().filter(|w| c.starts_with(&w.path)).max_by_key(|w| w.path.as_os_str().len()) {
            return Ok(w.path.clone());
        }
        bail!("{target} is not a worktree of {}", repo.main.display());
    }
    list.iter()
        .find(|w| w.branch.as_deref() == Some(target) || w.path.file_name().is_some_and(|n| n == target))
        .map(|w| w.path.clone())
        .ok_or_else(|| anyhow!("no worktree named {target}"))
}

pub fn remove(repo: &Repo, path: &Path, o: &RemoveOpts, log: &dyn Fn(&str)) -> Result<Removed> {
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if path == repo.main {
        bail!("that's the main checkout");
    }
    let mut notes = Vec::new();
    // On a disk image that isn't mounted (after a restart): mounted first, so it's removed (or
    // trashed) with its files like any other.
    if let Some(i) = repo.meta_for(&path).and_then(|m| m.image).map(PathBuf::from).filter(|i| i.is_file())
        && !image::is_mounted(&path)
    {
        image::attach(&i, &path, false).with_context(|| format!("mounting {} to remove it", path.display()))?;
    }
    if !path.exists() {
        // Folder already gone (another tool deleted it): forget git's record of it.
        let _ = git(&repo.main, &["worktree", "prune"]);
        repo.free_slot(&path);
        return Ok(Removed {
            path: path.to_string_lossy().into_owned(),
            trash: None,
            branch_deleted: false,
            notes: vec!["folder was already gone".into()],
        });
    }
    let status = git(&path, &["status", "--porcelain"]).unwrap_or_default();
    let changed = status.lines().filter(|l| !l.is_empty()).count();
    if changed > 0 && !o.force {
        bail!(
            "{} has {changed} uncommitted change(s). --force removes it anyway: it goes to the trash with them, and `gm worktree restore` brings it back",
            path.display()
        );
    }
    let branch = git_ok(&path, &["symbolic-ref", "--quiet", "--short", "HEAD"]);
    let head = git_ok(&path, &["rev-parse", "HEAD"]).unwrap_or_default();
    let (cfg, _) = repo.config(o.agent).unwrap_or_default();
    for r in teardown(repo, &path, &cfg) {
        log(&format!("{}: {}", r.name, if r.ok { "done" } else { "failed" }));
        if !r.ok {
            notes.push(format!("{} failed: {}", r.name, r.tail.lines().last().unwrap_or("")));
        }
    }
    let admin = admin_of(&path).ok_or_else(|| anyhow!("{} has no .git file: not a linked worktree", path.display()))?;
    let id = format!("{}-{}", folder_name(&path.file_name().unwrap_or_default().to_string_lossy()), now_ms());
    let tdir = repo.state.join("trash").join(&id);
    let mut trash = None;
    let meta = repo.meta_for(&path);
    let img = meta
        .as_ref()
        .and_then(|m| m.image.as_ref())
        .map(PathBuf::from)
        .filter(|i| i.is_file() && image::is_mounted(&path));
    let mut trash_image = None;
    if let Some(img) = &img {
        // The image goes to the trash; its volume is renamed aside in its folder (a mount point
        // can't move to another) and detached in the background.
        if !o.purge {
            std::fs::create_dir_all(&tdir)?;
            let f = format!("image.{}", img.extension().unwrap_or_default().to_string_lossy());
            match std::fs::rename(img, tdir.join(&f)) {
                Ok(()) => {
                    let _ = std::fs::rename(&admin, tdir.join("admin"));
                    trash = Some(id.clone());
                    trash_image = Some(f);
                }
                Err(e) if changed > 0 => {
                    let _ = std::fs::remove_dir_all(&tdir);
                    bail!(
                        "can't move {}'s disk image to the trash ({e}); --purge deletes it with its {changed} uncommitted change(s)",
                        path.display()
                    );
                }
                Err(_) => {
                    let _ = std::fs::remove_dir_all(&tdir);
                    notes.push("deleted: the trash is on another volume".into());
                }
            }
        }
        let delete: Vec<PathBuf> = if trash.is_none() { vec![img.clone()] } else { Vec::new() };
        if trash.is_none() {
            let _ = std::fs::remove_dir_all(&admin);
        }
        let aside = path.with_file_name(format!(
            "{DELETING}{}-{}",
            folder_name(&path.file_name().unwrap_or_default().to_string_lossy()),
            now_ms()
        ));
        let at = if std::fs::rename(&path, &aside).is_ok() { aside } else { path.clone() };
        image::detach_in_background(&at, &delete);
    } else if !o.purge {
        std::fs::create_dir_all(&tdir)?;
        match std::fs::rename(&path, tdir.join("tree")) {
            Ok(()) => {
                let _ = std::fs::rename(&admin, tdir.join("admin"));
                trash = Some(id.clone());
            }
            Err(e) if changed > 0 => {
                let _ = std::fs::remove_dir_all(&tdir);
                bail!(
                    "can't move {} to the trash ({e}); --purge deletes it with its {changed} uncommitted change(s)",
                    path.display()
                );
            }
            Err(_) => {
                let _ = std::fs::remove_dir_all(&tdir);
                notes.push("deleted: the trash is on another volume".into());
            }
        }
    }
    if trash.is_none() && img.is_none() {
        delete_in_background(&path).with_context(|| format!("deleting {}", path.display()))?;
        let _ = std::fs::remove_dir_all(&admin);
    }
    let _ = git(&repo.main, &["worktree", "prune"]);
    // The branch: only when nothing on it would be lost.
    let mut branch_deleted = false;
    if o.delete_branch
        && let Some(b) = &branch
    {
        let base = repo.base();
        let only_here = git_ok(&repo.main, &["rev-list", "--count", b, "--not", "--remotes", &base])
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or(1);
        if only_here == 0 {
            branch_deleted = git(&repo.main, &["branch", "-D", b]).is_ok();
        } else {
            notes.push(format!("kept branch {b}: {only_here} commit(s) are neither pushed nor in {base}"));
        }
    }
    if let Some(id) = &trash {
        let by = meta.as_ref().and_then(|m| m.by.clone());
        let e = TrashEntry {
            id: id.clone(),
            path: path.to_string_lossy().into_owned(),
            branch: branch.clone(),
            head,
            removed: now_ms(),
            changed,
            admin: admin.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            branch_deleted,
            by,
            image: trash_image,
        };
        write_json(&tdir.join("entry.json"), &e)?;
        // Who made it and how, for `restore` to put back.
        if let Some(m) = &meta {
            let _ = write_json(&tdir.join("meta.json"), m);
        }
    }
    if let Some(m) = &meta {
        let _ = std::fs::remove_file(repo.meta_path(&folder_name(&m.path)));
    }
    repo.free_slot(&path);
    purge_trash(repo, cfg.trash_days.unwrap_or(3));
    Ok(Removed { path: path.to_string_lossy().into_owned(), trash, branch_deleted, notes })
}

pub fn trash(repo: &Repo) -> Vec<TrashEntry> {
    let Ok(rd) = std::fs::read_dir(repo.state.join("trash")) else { return Vec::new() };
    let mut v: Vec<TrashEntry> = rd
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with(DELETING))
        .filter_map(|e| read_json(&e.path().join("entry.json")))
        .collect();
    v.sort_by_key(|e| std::cmp::Reverse(e.removed));
    v
}

/// Delete trash entries older than `days`.
pub fn purge_trash(repo: &Repo, days: u64) -> usize {
    let cutoff = now_ms().saturating_sub(days * 86_400_000);
    let mut n = 0;
    for e in trash(repo) {
        if e.removed < cutoff && delete_in_background(&repo.state.join("trash").join(&e.id)).is_ok() {
            n += 1;
        }
    }
    n
}

/// Prefix of a folder being deleted in the background (next to where it was).
const DELETING: &str = ".gm-deleting-";

/// Delete a folder without waiting for it: rename it aside (instant) and delete it in a process of
/// its own. A worktree is tens of thousands of files; deleting them takes seconds.
pub fn delete_in_background(dir: &Path) -> std::io::Result<()> {
    // A mounted volume is detached, never emptied file by file.
    if image::is_mounted(dir) {
        image::detach_in_background(dir, &[]);
        return Ok(());
    }
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let aside = dir.with_file_name(format!("{DELETING}{name}-{}-{}", now_ms(), std::process::id()));
    if std::fs::rename(dir, &aside).is_err() {
        return std::fs::remove_dir_all(dir);
    }
    let mut c = Command::new("/bin/rm");
    c.arg("-rf").arg(&aside).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    use std::os::unix::process::CommandExt;
    c.process_group(0);
    if cfg!(test) || c.spawn().is_err() {
        return std::fs::remove_dir_all(&aside);
    }
    Ok(())
}

/// Put a removed worktree back where it was, with its uncommitted changes.
pub fn restore(repo: &Repo, id: &str) -> Result<PathBuf> {
    let tdir = repo.state.join("trash").join(id);
    let e: TrashEntry =
        read_json(&tdir.join("entry.json")).ok_or_else(|| anyhow!("nothing in the trash called {id}"))?;
    let path = PathBuf::from(&e.path);
    if path.exists() {
        bail!("{} exists again: move it away first", path.display());
    }
    if let Some(b) = &e.branch
        && let Some(at) = checked_out_at(repo, b)
    {
        bail!("{b} is checked out at {} now", at.display());
    }
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let admin_name = unique_admin(&repo.common, &e.admin);
    let admin = repo.common.join("worktrees").join(&admin_name);
    std::fs::create_dir_all(repo.common.join("worktrees"))?;
    std::fs::rename(tdir.join("admin"), &admin).context("putting git's record back")?;
    // A worktree on a disk image: its image goes back with the others and is mounted where it was.
    let mut img = None;
    if let Some(f) = &e.image {
        let dir = repo.images_dir();
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(format!(
            "{}-{}.{}",
            folder_name(&e.admin),
            now_ms(),
            Path::new(f).extension().unwrap_or_default().to_string_lossy()
        ));
        std::fs::rename(tdir.join(f), &file).context("putting the disk image back")?;
        if let Err(err) = image::attach(&file, &path, false) {
            let _ = std::fs::rename(&file, tdir.join(f));
            let _ = std::fs::rename(&admin, tdir.join("admin"));
            let _ = std::fs::remove_dir(&path);
            return Err(err.context("mounting it again"));
        }
        img = Some(file.to_string_lossy().into_owned());
    } else if let Err(err) = std::fs::rename(tdir.join("tree"), &path) {
        let _ = std::fs::rename(&admin, tdir.join("admin"));
        bail!("putting the folder back: {err}");
    }
    std::fs::write(path.join(".git"), format!("gitdir: {}\n", admin.display()))?;
    std::fs::write(admin.join("gitdir"), format!("{}\n", path.join(".git").display()))?;
    if let Some(b) = &e.branch
        && !branch_exists(repo, b)
    {
        let _ = git(&repo.main, &["branch", b, &e.head]);
    }
    if let Some(mut m) = read_json::<Meta>(&tdir.join("meta.json")) {
        if img.is_some() {
            m.image = img;
        }
        let _ = write_json(&repo.meta_path(&folder_name(&m.path)), &m);
    }
    let _ = std::fs::remove_dir_all(&tdir);
    // Its services get ports of their own again (its old slot may have been taken since).
    repo.slot(&path);
    Ok(path)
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

/// Worktrees whose work has landed: the branch's upstream is gone (deleted after merging) or all
/// its commits are in the base, and nothing is uncommitted. `merged_prs` adds branches whose pull
/// request was merged (squash merges leave commits that aren't in the base).
pub fn landed(repo: &Repo, merged_prs: &[String]) -> Vec<(PathBuf, String, String)> {
    let base = repo.base();
    let tracks: BTreeMap<String, String> =
        git_ok(&repo.main, &["for-each-ref", "--format=%(refname:short)\t%(upstream:track)", "refs/heads"])
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once('\t').map(|(a, b)| (a.to_string(), b.to_string())))
            .collect();
    let mut out = Vec::new();
    for crate::hub::worktrees::Listed { path, head, branch, .. } in crate::hub::worktrees::list(&repo.main) {
        let Some(b) = branch else { continue };
        if path == repo.main {
            continue;
        }
        let why = if merged_prs.contains(&b) {
            "pull request merged".to_string()
        } else if tracks.get(&b).is_some_and(|t| t.contains("gone")) {
            "its remote branch was deleted".to_string()
        } else if git_ok(&repo.main, &["rev-list", "--count", &format!("{base}..{head}")]).as_deref() == Some("0")
            && had_commits(&repo.main, &b)
        {
            format!("merged into {base}")
        } else {
            continue;
        };
        let dirty = git(&path, &["status", "--porcelain"]).map(|s| !s.trim().is_empty()).unwrap_or(true);
        if !dirty {
            out.push((path, b, why));
        }
    }
    out
}

/// Whether commits were made on the branch (a fresh branch is "in its base" too, but hasn't
/// landed anything): its reflog has more than the entry that created it.
fn had_commits(main: &Path, branch: &str) -> bool {
    git_ok(main, &["reflog", "show", "--format=%H", &format!("refs/heads/{branch}")])
        .is_some_and(|s| s.lines().count() > 1)
}

#[cfg(test)]
mod tests;
