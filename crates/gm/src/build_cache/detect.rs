//! Which caches the tools of a repository's languages have, whether they are on and shared
//! between worktrees, and what to do when they aren't. Read from tracked files, the user's
//! config files and the environment; nothing is built, and no build tool is run.

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::stats::{self, Counts};
use super::{RepoSettings, Settings, TOOLS, Tool};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// Used, and shared between worktrees.
    On,
    /// It's there, but each worktree fills its own.
    PerWorktree,
    Off,
    NotInstalled,
}

#[derive(Debug, Clone, Serialize)]
pub struct Cache {
    /// `sccache`, `go`, `gradle`…
    pub tool: String,
    pub title: String,
    /// What it keeps: "compiled crates", "packages".
    pub keeps: String,
    pub state: State,
    /// gittem turns it on and off itself (`gm cache on`).
    pub managed: bool,
    /// Why it's in this state, or what to know about it.
    pub why: String,
    /// What to do to turn it on or share it. Empty when there's nothing to do.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fix: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counts: Option<Counts>,
}

type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

/// What a repository tracks, and where its user's config files are.
pub struct Repo<'a> {
    pub root: &'a Path,
    pub files: &'a [String],
    pub home: &'a Path,
    pub env: Env<'a>,
}

impl Repo<'_> {
    fn named(&self, names: &[&str]) -> Vec<&str> {
        self.files
            .iter()
            .map(String::as_str)
            .filter(|f| names.contains(&f.rsplit('/').next().unwrap_or(f)) && !crate::worktree::steps::test_data(f))
            .collect()
    }

    fn any(&self, names: &[&str]) -> bool {
        !self.named(names).is_empty()
    }

    fn ends(&self, ends: &[&str]) -> bool {
        self.files.iter().any(|f| ends.iter().any(|e| f.ends_with(e)) && !crate::worktree::steps::test_data(f))
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.root.join(rel)).unwrap_or_default()
    }

    fn at_home(&self, rel: &str) -> String {
        std::fs::read_to_string(self.home.join(rel)).unwrap_or_default()
    }

    fn var(&self, name: &str) -> Option<String> {
        (self.env)(name).filter(|v| !v.is_empty())
    }
}

/// `key = value` or `key: value` in a properties, ini or flat YAML file; the last one counts.
fn setting(text: &str, key: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix(key)?.trim_start();
            let v = rest.strip_prefix(['=', ':'])?;
            Some(v.trim().trim_matches(['"', '\'']).to_string())
        })
        .next_back()
}

fn own(tool: &str, title: &str, keeps: &str, state: State, why: &str, fix: &str) -> Cache {
    Cache {
        tool: tool.into(),
        title: title.into(),
        keeps: keeps.into(),
        state,
        managed: false,
        why: why.into(),
        fix: if state == State::On { String::new() } else { fix.into() },
        dir: None,
        bytes: None,
        limit: None,
        counts: None,
    }
}

/// The caches of the languages' own tools.
pub fn others(r: &Repo) -> Vec<Cache> {
    let mut out = Vec::new();
    if r.any(&["go.mod"]) {
        let mut c = own(
            "go",
            "Go build cache",
            "compiled packages and test results",
            State::On,
            "Per user, so every worktree shares the dependencies. The module's own packages are kept per folder; `-trimpath` in GOFLAGS shares those too.",
            "",
        );
        c.dir = r.var("GOCACHE");
        out.push(c);
    }
    if r.any(&["gradlew", "settings.gradle", "settings.gradle.kts"]) {
        let key = "org.gradle.caching";
        let user = r.var("GRADLE_USER_HOME").map_or_else(
            || r.at_home(".gradle/gradle.properties"),
            |d| std::fs::read_to_string(Path::new(&d).join("gradle.properties")).unwrap_or_default(),
        );
        // The user's file wins over the project's.
        let on = setting(&user, key)
            .or_else(|| r.named(&["gradle.properties"]).iter().find_map(|f| setting(&r.read(f), key)))
            .is_some_and(|v| v.eq_ignore_ascii_case("true"));
        out.push(own(
            "gradle",
            "Gradle build cache",
            "task outputs",
            if on { State::On } else { State::Off },
            if on { "Per user, so every worktree shares it." } else { "Gradle leaves it off unless it's asked for." },
            "Add `org.gradle.caching=true` to gradle.properties (for the project) or ~/.gradle/gradle.properties (for you).",
        ));
    }
    if r.any(&["pom.xml"]) {
        let on = r.named(&["extensions.xml"]).iter().any(|f| r.read(f).contains("maven-build-cache-extension"));
        out.push(own(
            "maven",
            "Maven build cache",
            "module outputs",
            if on { State::On } else { State::Off },
            if on {
                "Per user, so every worktree shares it."
            } else {
                "Downloads are shared in ~/.m2, but every worktree compiles every module."
            },
            "Add the maven-build-cache-extension to .mvn/extensions.xml.",
        ));
    }
    if r.ends(&[".csproj", ".fsproj", ".vbproj"]) {
        out.push(own(
            "nuget",
            "NuGet packages",
            "packages",
            State::On,
            "Per user, so every worktree shares them. MSBuild has no cache of compiled output, so each worktree compiles its projects.",
            "",
        ));
    }
    if r.any(&["MODULE.bazel", "WORKSPACE", "WORKSPACE.bazel"]) {
        let rc = [r.read(".bazelrc"), r.at_home(".bazelrc")].join("\n");
        let on = rc.lines().any(|l| {
            let l = l.trim();
            !l.starts_with('#') && (l.contains("--disk_cache") || l.contains("--remote_cache="))
        });
        out.push(own(
            "bazel",
            "Bazel disk cache",
            "action outputs",
            if on { State::On } else { State::PerWorktree },
            if on {
                "A disk or remote cache is set in .bazelrc."
            } else {
                "Each worktree has an output base of its own, so it builds everything again."
            },
            "Add `common --disk_cache=~/.cache/bazel-disk` to ~/.bazelrc, and `common --experimental_disk_cache_gc_max_size=10G` to limit it (Bazel 7.4 and later).",
        ));
    }
    if let Some(f) = r.named(&["turbo.json", "turbo.jsonc"]).first() {
        let dir = r.var("TURBO_CACHE_DIR").or_else(|| json_string(&r.read(f), "cacheDir"));
        let per = dir.as_deref().is_some_and(|d| !Path::new(d).is_absolute() && !d.starts_with(".."));
        out.push(own(
            "turborepo",
            "Turborepo cache",
            "task outputs",
            if per { State::PerWorktree } else { State::On },
            if per {
                "`cacheDir` is a folder inside the checkout, which turns off sharing with the main checkout."
            } else {
                "Linked worktrees use the main checkout's cache (Turborepo 2.8 and later). It has no size limit unless `cacheMaxSize` is set."
            },
            "Remove `cacheDir` from turbo.json, or set TURBO_CACHE_DIR to a folder outside the checkouts.",
        ));
    }
    if let Some(f) = r.named(&["nx.json"]).first() {
        let dir = r.var("NX_CACHE_DIRECTORY").or_else(|| json_string(&r.read(f), "cacheDirectory"));
        let per = dir.as_deref().is_some_and(|d| !Path::new(d).is_absolute() && !d.starts_with(".."))
            || dir.is_none() && r.root.join(".nx/cache").is_dir();
        out.push(own(
            "nx",
            "Nx cache",
            "task outputs",
            if per { State::PerWorktree } else { State::On },
            if per {
                "It's kept inside the checkout (`cacheDirectory`, or an older Nx)."
            } else {
                "Recent versions keep one per workspace in ~/.nx, for every checkout."
            },
            "Remove `cacheDirectory` from nx.json and update Nx, or set NX_CACHE_DIRECTORY to a folder outside the checkouts.",
        ));
    }
    packages(r, &mut out);
    out
}

/// A top-level (or `global`) string in a JSON file that may have comments.
fn json_string(text: &str, key: &str) -> Option<String> {
    let at = text.lines().map(str::trim).find_map(|l| l.strip_prefix(&format!("\"{key}\"")))?;
    let v = at.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    v.split('"').next().filter(|s| !s.is_empty()).map(str::to_string)
}

/// Installers: each has a store per user, which some settings turn off.
fn packages(r: &Repo, out: &mut Vec<Cache>) {
    let shared = "Per user, so a worktree's install downloads nothing it has had before.";
    if r.any(&["pnpm-lock.yaml"]) {
        let dir =
            setting(&r.read("pnpm-workspace.yaml"), "storeDir").or_else(|| setting(&r.read(".npmrc"), "store-dir"));
        let per = dir.is_some_and(|d| !Path::new(&d).is_absolute() && !d.starts_with("~") && !d.starts_with(".."));
        out.push(own(
            "pnpm",
            "pnpm store",
            "packages",
            if per { State::PerWorktree } else { State::On },
            if per { "`storeDir` is a folder inside the checkout." } else { shared },
            "Remove `storeDir` (or `store-dir` in .npmrc), so pnpm uses one store per disk.",
        ));
    }
    if r.any(&["package-lock.json"]) {
        out.push(own("npm", "npm cache", "packages", State::On, shared, ""));
    }
    if r.any(&["yarn.lock"]) {
        // Yarn 2 and 3 keep the cache in the project unless told otherwise; 1 and 4 don't.
        let old = ["yarn@2", "yarn@3"].iter().any(|v| r.read("package.json").contains(v));
        let off = setting(&r.read(".yarnrc.yml"), "enableGlobalCache").map_or(old, |v| v == "false");
        out.push(own(
            "yarn",
            "Yarn cache",
            "packages",
            if off { State::PerWorktree } else { State::On },
            if off { "Each checkout keeps its packages (`enableGlobalCache` is off)." } else { shared },
            "Set `enableGlobalCache: true` in .yarnrc.yml, unless the packages are committed on purpose.",
        ));
    }
    if r.any(&["bun.lock", "bun.lockb"]) {
        out.push(own("bun", "Bun cache", "packages", State::On, shared, ""));
    }
    if r.any(&["uv.lock"]) {
        let off = r.var("UV_NO_CACHE").is_some_and(|v| v != "0" && v != "false")
            || setting(&r.read("uv.toml"), "no-cache").is_some_and(|v| v == "true");
        out.push(own(
            "uv",
            "uv cache",
            "packages and built wheels",
            if off { State::Off } else { State::On },
            if off { "`no-cache` or UV_NO_CACHE is set." } else { shared },
            "Unset UV_NO_CACHE and remove `no-cache` from uv.toml.",
        ));
    }
}

/// How to install a tool, for the person to run.
fn install(tool: Tool) -> &'static str {
    match (tool, cfg!(target_os = "macos")) {
        (Tool::Sccache, true) => "brew install sccache",
        (Tool::Sccache, false) => "cargo install sccache --locked",
        (Tool::Ccache, true) => "brew install ccache",
        (Tool::Ccache, false) => "your package manager's ccache",
    }
}

pub fn how_to_install(tool: Tool) -> String {
    format!("Install it ({}), then `gm cache on {}`.", install(tool), tool.name())
}

/// The compile caches gittem runs, for the languages the repository has.
fn managed(r: &Repo, data: &Path, user: &Settings, repo: &RepoSettings) -> Vec<Cache> {
    let mut out = Vec::new();
    for tool in TOOLS {
        let used = match tool {
            Tool::Sccache => r.any(&["Cargo.toml"]),
            Tool::Ccache => r.any(&["CMakeLists.txt"]),
        };
        if !used {
            continue;
        }
        let (title, keeps) = match tool {
            Tool::Sccache => ("sccache (Rust)", "compiled crates"),
            Tool::Ccache => ("ccache (C and C++)", "compiled objects"),
        };
        let mut c = own(tool.name(), title, keeps, State::Off, "", "");
        c.managed = true;
        let dir = super::dir(data, user, tool);
        let elsewhere = super::set_elsewhere(r.root, tool, &dir, r.env);
        let wanted = super::wanted(tool, user, repo);
        let refused = match tool {
            Tool::Sccache => repo.sccache,
            Tool::Ccache => repo.ccache,
        } == Some(false);
        if let Some(at) = elsewhere {
            c.state = State::On;
            c.managed = false;
            c.why = format!("A compiler wrapper is already set in {at}, so gittem leaves it alone.");
        } else if tool.bin().is_none() {
            c.state = State::NotInstalled;
            c.why = "gittem doesn't install it for you.".into();
            c.fix = how_to_install(tool);
        } else if wanted {
            c.state = State::On;
            c.why = "Commands gittem runs use it. In a shell: `eval \"$(gm cache env)\"`.".into();
        } else if refused {
            c.why = "The repository turns it off (`[build_cache]` in gittem.toml).".into();
        } else {
            c.why = match tool {
                Tool::Sccache => "Worktrees gittem makes start with built crates; this helps where they don't: other tools' worktrees, a cleaned target/, changed dependencies.".into(),
                Tool::Ccache => "Each worktree compiles every file. This helps builds without debug information; debug builds skip it.".into(),
            };
            c.fix = format!("gm cache on {}", tool.name());
        }
        if c.managed && dir.is_dir() {
            let (counts, bytes) = stats::read(tool, &dir);
            c.counts = Some(counts);
            c.bytes = Some(bytes);
            c.dir = Some(dir.display().to_string());
        }
        if c.managed && c.state == State::On {
            c.limit = Some(super::size_bytes(user.size.as_deref().unwrap_or(super::SIZE)));
        }
        out.push(c);
    }
    out
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub caches: Vec<Cache>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_error: Option<String>,
    pub config_file: String,
}

/// Every cache that matters for the repository at `root`.
pub fn report(root: &Path) -> Report {
    let data = crate::sysdetect::gittem_dir();
    let (user, config_error) = super::load(&data);
    let files = crate::worktree::steps::tracked(root);
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let env = |k: &str| std::env::var(k).ok();
    let r = Repo { root, files: &files, home: &home, env: &env };
    let mut caches = managed(&r, &data, &user, &super::repo_settings(root));
    caches.extend(others(&r));
    Report { caches, config_error, config_file: crate::config::user_file(&data).display().to_string() }
}
