//! Compile caches shared by every worktree on a machine (`gm cache on`): sccache for Rust, ccache
//! for C and C++ built with CMake.
//!
//! A worktree gittem makes starts with the template's build output, so this is for what a copy
//! can't cover: worktrees other tools made, a cleaned `target/`, a branch with other
//! dependencies, several repositories using the same crates. gittem turns the cache on through
//! environment variables, only for commands it runs, and never installs a tool or edits a
//! config file outside its own folder. Languages whose tools share a cache by themselves are
//! only looked at ([`detect`]).
//!
//! Who may change what: a person's file decides the folder and the size, and can turn a cache off
//! for good. A repository can ask for one or refuse it, nothing more.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub mod cli;
pub mod detect;
pub mod stats;
#[cfg(test)]
mod tests;

/// How messages name a person's settings.
const MINE: &str = "`build_cache` in your gittem.toml";
/// What one cache may take on disk, unless the person says otherwise.
const SIZE: &str = "5G";
/// Seconds without a compile before sccache's server stops.
const IDLE_SECONDS: &str = "600";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Sccache,
    Ccache,
}

pub const TOOLS: [Tool; 2] = [Tool::Sccache, Tool::Ccache];

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Tool::Sccache => "sccache",
            Tool::Ccache => "ccache",
        }
    }

    pub fn parse(s: &str) -> Option<Tool> {
        TOOLS.into_iter().find(|t| t.name() == s)
    }

    fn bin(self) -> Option<PathBuf> {
        crate::toolchain::search_path().into_iter().map(|d| d.join(self.name())).find(|p| p.is_file())
    }
}

/// `[build_cache]` in the person's file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Unset: the repository decides, and without its word the cache is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sccache: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ccache: Option<bool>,
    /// The most each cache may take on disk, such as `5G`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// Where the caches are kept (default `build-cache` in the data folder).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<PathBuf>,
}

/// `[build_cache]` in a repository's gittem.toml.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RepoSettings {
    pub sccache: Option<bool>,
    pub ccache: Option<bool>,
}

#[derive(Deserialize, Default)]
struct ProjectFile {
    #[serde(default)]
    build_cache: Option<RepoSettings>,
}

/// A size both tools read: a whole number and K, M, G or T.
pub fn valid_size(s: &str) -> bool {
    let digits = s.strip_suffix(['K', 'M', 'G', 'T']).unwrap_or("");
    digits.parse::<u32>().is_ok_and(|n| n > 0)
}

pub fn size_bytes(s: &str) -> u64 {
    let Some((digits, unit)) = s.split_at_checked(s.len().saturating_sub(1)) else { return 0 };
    let shift = match unit {
        "K" => 10,
        "M" => 20,
        "G" => 30,
        "T" => 40,
        _ => return 0,
    };
    digits.parse::<u64>().unwrap_or(0) << shift
}

/// The person's settings, and what's wrong with the file when it can't be read (the caches are
/// then off).
pub fn load(home: &Path) -> (Settings, Option<String>) {
    let off = |e: String| (Settings { sccache: Some(false), ccache: Some(false), ..Default::default() }, Some(e));
    let text = match crate::config::user(home, crate::config::Section::BuildCache) {
        Ok(Some(t)) if !t.trim().is_empty() => t,
        Ok(_) => return Default::default(),
        Err(e) => return off(e),
    };
    match crate::config::yaml::<Settings>(&text) {
        Ok(s) => match &s.size {
            Some(size) if !valid_size(size) => {
                off(format!("{MINE}: size `{size}` isn't a whole number with K, M, G or T, such as 5G"))
            }
            _ => (s, None),
        },
        Err(e) => off(format!("{MINE}: {e}")),
    }
}

/// Compile caches shared by every worktree on this machine (`gm cache on`, `gm cache off`).
pub fn save(home: &Path, s: &Settings) -> Result<(), String> {
    crate::config::edit_user(home, |doc| {
        let mine = doc.entry("build_cache").or_insert_with(toml_edit::table);
        // A key nothing knows kept the caches off.
        if let Some(t) = mine.as_table_like_mut() {
            let odd = |k: &&str| !["sccache", "ccache", "size", "dir"].contains(k);
            let odd: Vec<String> = t.iter().map(|(k, _)| k).filter(odd).map(String::from).collect();
            odd.iter().for_each(|k| drop(t.remove(k)));
        }
        for (k, v) in [("sccache", s.sccache), ("ccache", s.ccache)] {
            if let Some(v) = v {
                mine[k] = toml_edit::value(v);
            }
        }
        if let Some(size) = &s.size {
            mine["size"] = toml_edit::value(size);
        }
    })
}

pub fn repo_settings(root: &Path) -> RepoSettings {
    let y = crate::config::project(root, "build_cache");
    serde_yaml_ng::from_str::<ProjectFile>(&y).ok().and_then(|f| f.build_cache).unwrap_or_default()
}

/// Whether a cache is wanted: either side's `false` wins, then either side's `true`.
pub fn wanted(tool: Tool, user: &Settings, repo: &RepoSettings) -> bool {
    let (u, r) = match tool {
        Tool::Sccache => (user.sccache, repo.sccache),
        Tool::Ccache => (user.ccache, repo.ccache),
    };
    u != Some(false) && r != Some(false) && (u == Some(true) || r == Some(true))
}

/// The folder of one tool's cache.
pub fn dir(home: &Path, user: &Settings, tool: Tool) -> PathBuf {
    user.dir.clone().unwrap_or_else(|| home.join("build-cache")).join(tool.name())
}

/// What already decides how a language compiles here, which gittem then leaves alone.
pub fn set_elsewhere(root: &Path, tool: Tool, own: &Path, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    // A shell where `gm cache env` ran has the variables from us.
    let folder = if tool == Tool::Sccache { "SCCACHE_DIR" } else { "CCACHE_DIR" };
    if env(folder).is_some_and(|d| Path::new(&d) == own) {
        return None;
    }
    let vars: &[&str] = match tool {
        Tool::Sccache => &["RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER"],
        Tool::Ccache => &["CMAKE_C_COMPILER_LAUNCHER", "CMAKE_CXX_COMPILER_LAUNCHER"],
    };
    if let Some(v) = vars.iter().find(|v| env(v).is_some_and(|x| !x.is_empty())) {
        return Some(format!("${v}"));
    }
    if tool != Tool::Sccache {
        return None;
    }
    // Cargo reads .cargo/config.toml from the folder up, then the person's own.
    let own = env("CARGO_HOME").map(PathBuf::from).or_else(|| env("HOME").map(|h| Path::new(&h).join(".cargo")));
    root.ancestors()
        .map(|d| d.join(".cargo"))
        .chain(own)
        .flat_map(|d| [d.join("config.toml"), d.join("config")])
        .find(|f| {
            std::fs::read_to_string(f).ok().and_then(|t| t.parse::<toml::Table>().ok()).is_some_and(|t| {
                t.get("build")
                    .and_then(|b| b.get("rustc-wrapper"))
                    .and_then(|w| w.as_str())
                    .is_some_and(|w| !w.is_empty())
            })
        })
        .map(|f| f.display().to_string())
}

/// The file that says a repository has something for `tool` to cache.
fn marker(tool: Tool) -> &'static str {
    match tool {
        Tool::Sccache => "Cargo.toml",
        Tool::Ccache => "CMakeLists.txt",
    }
}

/// Whether the repository has code `tool` caches: its file at the top, or tracked in any folder
/// that isn't test data. The report and the commands gittem runs both go by this.
fn uses(root: &Path, files: &[String], tool: Tool) -> bool {
    let name = marker(tool);
    root.join(name).is_file()
        || files.iter().any(|f| f.rsplit('/').next() == Some(name) && !crate::worktree::steps::test_data(f))
}

/// [`uses`] before a command. Listing what git tracks takes tens of milliseconds in a big
/// repository, so the answers are kept until the checkout's index changes, as it does when a
/// file is added.
fn has(root: &Path, tool: Tool) -> bool {
    use std::sync::Mutex;
    type Key = (Option<std::time::SystemTime>, u64);
    type Seen = BTreeMap<PathBuf, (PathBuf, Key, [bool; 2])>;
    static SEEN: Mutex<Seen> = Mutex::new(BTreeMap::new());
    if root.join(marker(tool)).is_file() {
        return true;
    }
    let key = |index: &Path| -> Key {
        let m = std::fs::metadata(index).ok();
        (m.as_ref().and_then(|m| m.modified().ok()), m.map_or(0, |m| m.len()))
    };
    let place = tool as usize;
    let known = SEEN.lock().unwrap().get(root).cloned();
    if let Some((index, k, found)) = &known
        && *k == key(index)
    {
        return found[place];
    }
    let index = match known {
        Some((index, ..)) => index,
        // A worktree's index is in the main checkout's `.git`.
        None => match crate::git::read_trimmed(root, &["rev-parse", "--git-path", "index"]) {
            Some(p) => root.join(p),
            None => return false,
        },
    };
    // Read before the list: a file added meanwhile is looked for again.
    let k = key(&index);
    let files = crate::worktree::steps::tracked(root);
    let found = TOOLS.map(|t| uses(root, &files, t));
    SEEN.lock().unwrap().insert(root.to_path_buf(), (index, k, found));
    found[place]
}

/// What stands in for the compiler.
///
/// sccache only for packages Cargo downloaded, the compiler itself for
/// the repository's own code. Your own crates compile incrementally, which sccache can't cache;
/// and where they don't (a release build), a macro that reads files Cargo doesn't know about would
/// get an old answer from the cache, and a path compiled in could be another worktree's. The name
/// matters: the `cc` crate compiles C through a `RUSTC_WRAPPER` called sccache.
///
/// ccache not for debug builds: their objects hold the checkout's path, so another worktree
/// rarely gets one, and looking costs more than compiling. CMake remembers the launcher in its
/// build folder, so the script also runs where our variables aren't set, such as a command that
/// gets secrets: then it only compiles.
#[cfg(unix)]
fn wrapper(tool: Tool, bin: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    let at = dir.with_extension("bin").join(tool.name());
    let bin = crate::impact::shell_quote(&bin.display().to_string());
    let text = match tool {
        Tool::Ccache => format!(
            "#!/bin/sh\n# Written by gittem: debug builds, and commands without gittem's cache folder, skip the cache.\n\
             [ -n \"${{CCACHE_DIR-}}\" ] || exec \"$@\"\n\
             for a in \"$@\"; do\n    case \"$a\" in\n    -g0) ;;\n    -g*) exec \"$@\" ;;\n    esac\ndone\n\
             exec {bin} \"$@\"\n"
        ),
        Tool::Sccache => format!(
            "#!/bin/sh\n# Written by gittem: only packages Cargo downloaded go through the shared cache.\n\
         case \"${{CARGO_MANIFEST_DIR-}}\" in\n\
         \"${{CARGO_HOME:-$HOME/.cargo}}\"/registry/src/* | \"${{CARGO_HOME:-$HOME/.cargo}}\"/git/checkouts/*)\n    \
         exec {bin} \"$@\" ;;\nesac\nexec \"$@\"\n"
        ),
    };
    if std::fs::read_to_string(&at).is_ok_and(|t| t == text) {
        return Ok(at);
    }
    let parent = at.parent().unwrap_or(dir);
    make_private(parent)?;
    // Written aside and renamed, for a build that is starting it now.
    let tmp = parent.join(format!("{}.{}", tool.name(), std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    std::fs::rename(&tmp, &at)?;
    Ok(at)
}

#[cfg(not(unix))]
fn wrapper(_: Tool, bin: &Path, _: &Path) -> std::io::Result<PathBuf> {
    Ok(bin.to_path_buf())
}

/// The variables that make one tool's cache apply to what a command compiles. `roots`: the
/// checkouts whose own path doesn't count, so what one compiled fits the others.
pub fn vars(tool: Tool, wrapper: &Path, dir: &Path, size: &str, roots: &[PathBuf]) -> BTreeMap<String, String> {
    let wrapper = wrapper.display().to_string();
    let joined = roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>().join(":");
    let mut v = BTreeMap::new();
    let mut set = |k: &str, x: String| {
        v.insert(k.to_string(), x);
    };
    match tool {
        Tool::Sccache => {
            set("RUSTC_WRAPPER", wrapper);
            set("SCCACHE_DIR", dir.display().to_string());
            set("SCCACHE_CACHE_SIZE", size.into());
            set("SCCACHE_IDLE_TIMEOUT", IDLE_SECONDS.into());
            // Its server listens in the cache's folder, which only this user can open; on a port,
            // anyone on the machine could ask it to compile. A long path can't be a socket's.
            let socket = socket(dir);
            if cfg!(unix) && socket.as_os_str().len() < 100 {
                set("SCCACHE_SERVER_UDS", socket.display().to_string());
            }
            // For versions without the socket: not the port of a server the person runs.
            set("SCCACHE_SERVER_PORT", "4427".into());
            set("SCCACHE_BASEDIRS", joined);
            set("SCCACHE_CACHE_PROC_MACROS", "1".into());
            // With CARGO_INCREMENTAL=1 sccache fails the build unless it's told to let those pass.
            set("SCCACHE_ALLOW_INCREMENTAL", "1".into());
            // A server that goes away in the middle of a build: compile without it.
            set("SCCACHE_IGNORE_SERVER_IO_ERROR", "1".into());
        }
        Tool::Ccache => {
            set("CMAKE_C_COMPILER_LAUNCHER", wrapper.clone());
            set("CMAKE_CXX_COMPILER_LAUNCHER", wrapper);
            set("CCACHE_DIR", dir.display().to_string());
            set("CCACHE_MAXSIZE", size.into());
            set("CCACHE_BASEDIR", joined);
        }
    }
    v
}

fn socket(dir: &Path) -> PathBuf {
    dir.join("server.sock")
}

/// The checkouts sccache has been used in, with `root`: those that are still there.
fn roots(dir: &Path, root: &Path) -> Vec<PathBuf> {
    let file = dir.with_extension("roots");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let known: Vec<PathBuf> = text.lines().map(PathBuf::from).collect();
    let mut all: Vec<PathBuf> = known.iter().filter(|p| p.is_dir()).cloned().collect();
    // The variable separates folders with a colon.
    if !all.iter().any(|p| p == root) && !root.to_string_lossy().contains(':') {
        all.push(root.to_path_buf());
    }
    if all != known {
        let text: String = all.iter().map(|p| format!("{}\n", p.display())).collect();
        let _ = crate::files::write_atomic(&file, text.as_bytes());
    }
    all
}

/// What to add to the environment of a command gittem runs in `root`; empty when no cache is on.
/// Never for a command that gets secrets: a value a crate compiles in would stay in the cache.
pub fn env(root: &Path) -> BTreeMap<String, String> {
    let home = crate::sysdetect::gittem_dir();
    let (user, _) = load(&home);
    let root = crate::up::git_root(root).unwrap_or_else(|| root.to_path_buf());
    let repo = repo_settings(&root);
    let mut out = BTreeMap::new();
    for tool in TOOLS {
        let d = dir(&home, &user, tool);
        if !wanted(tool, &user, &repo)
            || set_elsewhere(&root, tool, &d, &|k| std::env::var(k).ok()).is_some()
            || !has(&root, tool)
        {
            continue;
        }
        let Some(bin) = tool.bin() else { continue };
        if make_private(&d).is_err() {
            continue;
        }
        let size = user.size.as_deref().unwrap_or(SIZE);
        let Ok(w) = wrapper(tool, &bin, &d) else { continue };
        if tool == Tool::Ccache {
            out.extend(vars(tool, &w, &d, size, std::slice::from_ref(&root)));
        } else {
            let v = vars(tool, &w, &d, size, &roots(&d, &root));
            serve(&bin, &d, &v, &root);
            out.extend(v);
        }
    }
    out
}

/// Count what a command run with [`env`]'s variables did, before the server that knows stops.
pub fn count(env: &BTreeMap<String, String>) {
    if let Some(dir) = env.get("SCCACHE_DIR") {
        let _ = stats::sample(Path::new(dir));
    }
}

/// Take the caches out of the environment of a command that gets secrets, where a shell set up
/// with `gm cache env` put them. Another wrapper of the person's stays: it's theirs to choose.
pub fn without(c: &mut std::process::Command) {
    let home = crate::sysdetect::gittem_dir();
    let (user, _) = load(&home);
    for tool in TOOLS {
        let d = dir(&home, &user, tool);
        if from_us(tool, &d, &|k| std::env::var(k).ok()) {
            for k in vars(tool, Path::new(""), &d, SIZE, &[]).keys() {
                c.env_remove(k);
            }
        }
    }
}

/// Whether these variables are gittem's: they name its folder, or its script. The folder alone
/// isn't enough, since the settings can have changed after the shell got them.
fn from_us(tool: Tool, dir: &Path, env: &dyn Fn(&str) -> Option<String>) -> bool {
    let (folder, launchers): (&str, &[&str]) = match tool {
        Tool::Sccache => ("SCCACHE_DIR", &["RUSTC_WRAPPER"]),
        Tool::Ccache => ("CCACHE_DIR", &["CMAKE_C_COMPILER_LAUNCHER", "CMAKE_CXX_COMPILER_LAUNCHER"]),
    };
    let script = |v: &&str| {
        env(v).is_some_and(|f| std::fs::read_to_string(f).is_ok_and(|t| t.contains("\n# Written by gittem")))
    };
    env(folder).is_some_and(|x| Path::new(&x) == dir) || launchers.iter().any(script)
}

/// The cache's folder, for this user only: what's in it ends up in other worktrees' programs.
fn make_private(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// Whether sccache's server for `dir` answers.
pub fn serving(dir: &Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::net::UnixStream::connect(socket(dir)).is_ok();
    #[cfg(not(unix))]
    false
}

/// Start sccache's server, if it isn't running or doesn't know `root` yet, with almost none of
/// our environment: one started by the first compile would keep that command's variables, tokens
/// included, for as long as it runs.
fn serve(bin: &Path, dir: &Path, vars: &BTreeMap<String, String>, root: &Path) {
    if serving(dir) {
        if stats::sample(dir).is_none_or(|known| known.iter().any(|b| b == root)) {
            return;
        }
        let _ = sccache(bin, "--stop-server", vars).status();
    }
    let _ = sccache(bin, "--start-server", vars).status();
}

fn sccache(bin: &Path, what: &str, vars: &BTreeMap<String, String>) -> std::process::Command {
    let keep = ["HOME", "PATH", "TMPDIR", "USER", "LANG"];
    let mut c = std::process::Command::new(bin);
    c.arg(what)
        .env_clear()
        .envs(keep.iter().filter_map(|k| std::env::var_os(k).map(|v| (k, v))))
        .envs(vars.iter().filter(|(k, _)| k.starts_with("SCCACHE_")))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    c
}
