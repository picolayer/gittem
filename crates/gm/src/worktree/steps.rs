//! Setup steps: what makes a fresh checkout usable (installing packages, mostly).
//!
//! Steps are detected from tracked lockfiles, and `gittem.toml` can add, replace or skip
//! them. Each step has inputs (files whose content decides its result). The template records each
//! step's input hash; a new worktree reruns only the steps whose hash differs, so a branch that
//! didn't touch a lockfile installs nothing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub name: String,
    /// Shell command, run in `dir`.
    pub run: String,
    /// Folder it runs in, relative to the worktree root.
    #[serde(default)]
    pub dir: String,
    /// Files (relative to the worktree root, globs allowed) whose content decides the result.
    #[serde(default)]
    pub inputs: Vec<String>,
    /// Folders it produces (names searched under `dir`, such as node_modules), copied into
    /// worktrees made by other tools.
    #[serde(default)]
    pub outputs: Vec<String>,
    /// Run with this secrets stage (through `gm run --stage`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// Run in every new worktree, even when the inputs match the template's: for a step whose
    /// output records the worktree's own path, such as `dotnet restore`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub always: bool,
    /// Run after `run` when the template is built, to fill build caches its copies inherit
    /// (`cargo build`). Never run in a worktree, where the build tool fills them as needed; a
    /// failure is only noted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warm: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Where new worktrees go; `{repo}` is the repository folder's name. Relative to the main
    /// checkout's parent folder. Default `{repo}.worktrees`.
    #[serde(default)]
    pub root: Option<String>,
    /// Detect install steps from lockfiles (default true).
    #[serde(default)]
    pub detect: Option<bool>,
    /// Steps to add, or to replace detected ones of the same name.
    #[serde(default)]
    pub steps: Vec<Step>,
    /// Detected steps to leave out, by name or folder.
    #[serde(default)]
    pub skip: Vec<String>,
    /// Untracked files to copy from the main checkout (globs). Default: .env files, unless the repo
    /// manages secrets with gittem.
    #[serde(default)]
    pub copy: Option<Vec<String>>,
    /// Commands run in a worktree before it is removed (stopping its containers, say).
    #[serde(default)]
    pub teardown: Vec<String>,
    /// Ports of local services in the n-th worktree are shifted by n × this (default 10).
    #[serde(default)]
    pub port_stride: Option<u16>,
    /// Days a removed worktree stays restorable (default 3).
    #[serde(default)]
    pub trash_days: Option<u64>,
    /// Days a snapshot of uncommitted work is kept (default 3); 0: none are taken.
    #[serde(default)]
    pub snapshot_days: Option<u64>,
    /// Megabytes of files all of the repository's snapshots may hold (default 500).
    #[serde(default)]
    pub snapshot_mb: Option<u64>,
    /// Where the template and worktrees live on macOS: `image` (a disk image, so a new worktree
    /// costs the same whatever its size) or `dir` (plain folders, copied file by file). Unset, a
    /// checkout of 10,000 files or more gets an image. `GITTEM_WORKTREE_STORE` overrides it.
    #[serde(default)]
    pub store: Option<String>,
    /// The hub sets up worktrees other tools make (`git worktree add`, an editor, an agent app)
    /// a few seconds after they appear, as `gm worktree setup` would. Default false.
    #[serde(default)]
    pub setup_new: Option<bool>,
}

/// How messages name the settings.
pub const CONFIG: &str = "`worktrees` in gittem.toml";

/// Tools whose steps build: their lockfiles in vendored or nested folders are left out.
const BUILD_TOOLS: &[&str] = &["cargo", "go", "bundler", "gradle"];

/// Folders whose lockfiles belong to code that isn't built here: vendored copies, test
/// fixtures and examples.
fn vendored(dir: &str) -> bool {
    dir.split('/').any(|p| {
        matches!(
            p,
            "vendor"
                | "third_party"
                | "third-party"
                | "testdata"
                | "fixtures"
                | "test-fixtures"
                | "examples"
                | "tests"
                | "test"
        )
    })
}

/// Folders whose lockfiles are data for tests, or someone else's code: nothing installs them. A
/// package in `examples` or `tests` may be worked on, so it isn't left out for installers.
pub fn test_data(dir: &str) -> bool {
    let data =
        ["vendor", "third_party", "third-party", "testdata", "fixtures", "test-fixtures", "__fixtures__", "__tests__"];
    dir.split('/').any(|p| data.contains(&p))
}

/// The default `copy`: the local env files most projects keep out of git.
pub const DEFAULT_COPY: &[&str] = &["**/.env", "**/.env.local", "**/.env.*.local", "**/.envrc", "**/.dev.vars"];

pub fn parse(text: &str) -> Result<Config, String> {
    crate::config::yaml(text).map_err(|e| format!("{CONFIG}: {e}"))
}

/// How long and how much of snapshots a `worktrees` section says to keep: days, megabytes.
pub fn snapshot_limits(text: &str) -> Option<(Option<u64>, Option<u64>)> {
    parse(text).ok().map(|c| (c.snapshot_days, c.snapshot_mb))
}

/// Lockfile, step name prefix, command, extra inputs, outputs.
/// (file that marks it, tool, command, other inputs, outputs, warm command).
type Kind =
    (&'static str, &'static str, &'static str, &'static [&'static str], &'static [&'static str], Option<&'static str>);
const KINDS: &[Kind] = &[
    (
        "pnpm-lock.yaml",
        "pnpm",
        "pnpm install --frozen-lockfile --prefer-offline",
        &["package.json", "pnpm-workspace.yaml", ".npmrc"],
        &["node_modules"],
        None,
    ),
    ("bun.lock", "bun", "bun install --frozen-lockfile", &["package.json"], &["node_modules"], None),
    ("bun.lockb", "bun", "bun install --frozen-lockfile", &["package.json"], &["node_modules"], None),
    ("yarn.lock", "yarn", "yarn install --frozen-lockfile", &["package.json", ".yarnrc.yml"], &["node_modules"], None),
    (
        "package-lock.json",
        "npm",
        "npm install --prefer-offline --no-audit --no-fund",
        &["package.json", ".npmrc"],
        &["node_modules"],
        None,
    ),
    ("uv.lock", "uv", "uv sync --frozen", &["pyproject.toml", ".python-version"], &[".venv"], None),
    ("poetry.lock", "poetry", "poetry install --no-interaction", &["pyproject.toml"], &[".venv"], None),
    // Crates download to ~/.cargo, shared already; what a copy gains is the template's target/
    // with them built.
    (
        "Cargo.lock",
        "cargo",
        "cargo fetch --locked",
        &["Cargo.toml", "rust-toolchain.toml", "rust-toolchain"],
        &["target"],
        Some("cargo build --locked --all-targets"),
    ),
    // Modules and the build cache are per user (~/go, the Go build cache): warming fills them.
    ("go.sum", "go", "go mod download", &["go.mod"], &[], Some("go build ./... && go test -run '^$' ./... >/dev/null")),
    ("Gemfile.lock", "bundler", "BUNDLE_FROZEN=true bundle install", &["Gemfile", ".ruby-version"], &[], None),
    (
        "gradlew",
        "gradle",
        "./gradlew --quiet help",
        &[
            "settings.gradle",
            "settings.gradle.kts",
            "build.gradle",
            "build.gradle.kts",
            "gradle.properties",
            "gradle/libs.versions.toml",
            "gradle/wrapper/gradle-wrapper.properties",
        ],
        &["build"],
        Some("./gradlew --quiet assemble"),
    ),
];

pub fn tracked(root: &Path) -> Vec<String> {
    let out = crate::git::read_command(root).args(["ls-files", "-z"]).stderr(Stdio::null()).output();
    match out {
        Ok(o) if o.status.success() => o
            .stdout
            .split(|&b| b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect(),
        _ => Vec::new(),
    }
}

/// `steps`, remembered until the index or the configuration changes: listing tracked files
/// takes tens of milliseconds in a big repository and the hub asks on every page load.
pub fn steps_cached(root: &Path, index: &Path, cfg: &Config) -> Vec<Step> {
    use std::sync::{LazyLock, Mutex};
    type Key = (Option<std::time::SystemTime>, u64, String);
    type Cache = BTreeMap<PathBuf, (Key, Vec<Step>)>;
    static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);
    let meta = std::fs::metadata(index).ok();
    let key: Key =
        (meta.as_ref().and_then(|m| m.modified().ok()), meta.map(|m| m.len()).unwrap_or(0), format!("{cfg:?}"));
    if let Some((k, v)) = CACHE.lock().unwrap().get(root)
        && *k == key
    {
        return v.clone();
    }
    let v = steps(root, cfg);
    CACHE.lock().unwrap().insert(root.to_path_buf(), (key, v.clone()));
    v
}

/// Steps for the checkout at `root`: detected ones (unless turned off), then the configured ones.
pub fn steps(root: &Path, cfg: &Config) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    if cfg.detect.unwrap_or(true) {
        let files = tracked(root);
        let set: std::collections::HashSet<&str> = files.iter().map(String::as_str).collect();
        let mut dirs_done = std::collections::HashSet::new();
        for f in &files {
            let (dir, name) = match f.rsplit_once('/') {
                Some((d, n)) => (d.to_string(), n),
                None => (String::new(), f.as_str()),
            };
            if f.contains("node_modules/") {
                continue;
            }
            let Some((lock, tool, run, extra, outputs, warm)) = KINDS.iter().find(|k| k.0 == name) else { continue };
            // Folders of their own with a lockfile: vendored code, test fixtures.
            if test_data(&dir) || BUILD_TOOLS.contains(tool) && vendored(&dir) {
                continue;
            }
            // One installer per folder (bun.lock and bun.lockb, say).
            if !dirs_done.insert((dir.clone(), *tool)) {
                continue;
            }
            let at = |n: &str| if dir.is_empty() { n.to_string() } else { format!("{dir}/{n}") };
            let mut inputs = vec![at(lock)];
            inputs.extend(extra.iter().map(|e| at(e)).filter(|p| set.contains(p.as_str())));
            let step = Step {
                name: if dir.is_empty() { tool.to_string() } else { format!("{tool} {dir}") },
                run: run.to_string(),
                dir,
                inputs,
                outputs: outputs.iter().map(|s| s.to_string()).collect(),
                stage: None,
                always: false,
                warm: warm.map(str::to_string),
            };
            if cfg.skip.iter().any(|s| *s == step.name || *s == step.dir) {
                continue;
            }
            out.push(step);
        }
        // One per tool down a branch of folders: a nested Go module or Cargo workspace (fuzz/,
        // tools/) builds with the one above it or not at all; dozens of steps would cost more.
        let tops: Vec<(String, String)> = out
            .iter()
            .filter(|s| BUILD_TOOLS.iter().any(|t| s.name.split(' ').next() == Some(*t)))
            .map(|s| (s.name.split(' ').next().unwrap_or_default().to_string(), s.dir.clone()))
            .collect();
        out.retain(|s| {
            let tool = s.name.split(' ').next().unwrap_or_default();
            !BUILD_TOOLS.contains(&tool)
                || !tops
                    .iter()
                    .any(|(t, d)| t == tool && *d != s.dir && (d.is_empty() || s.dir.starts_with(&format!("{d}/"))))
        });
    }
    for s in &cfg.steps {
        match out.iter_mut().find(|o| o.name == s.name) {
            Some(o) => *o = s.clone(),
            None => out.push(s.clone()),
        }
    }
    out
}

/// Marks hashes made the current way, so a template recorded by an older gm is hashed again
/// instead of making every step rerun.
pub const HASH_VERSION: &str = "2:";

/// Tracked files and the id git stored for each, from the index (no file is read).
fn tracked_ids(root: &Path) -> Vec<(String, String)> {
    let out = crate::git::read_command(root).args(["ls-files", "-s", "-z"]).stderr(Stdio::null()).output();
    let Ok(o) = out else { return Vec::new() };
    if !o.status.success() {
        return Vec::new();
    }
    // "<mode> <id> <stage>\t<path>"
    o.stdout
        .split(|&b| b == 0)
        .filter_map(|rec| {
            let rec = String::from_utf8_lossy(rec);
            let (meta, path) = rec.split_once('\t')?;
            Some((path.to_string(), meta.split(' ').nth(1)?.to_string()))
        })
        .collect()
}

/// What decides each step's result: its command and its inputs. A named input is read; a glob
/// input counts the id git stored for each tracked file it matches, so a step watching a whole
/// source folder costs one `git ls-files`, not a read of every file in it.
pub fn input_hashes(root: &Path, steps: &[Step]) -> Vec<String> {
    let globs = |i: &String| i.contains(['*', '?', '[']);
    let ids: Vec<(String, String)> =
        if steps.iter().any(|s| s.inputs.iter().any(globs)) { tracked_ids(root) } else { Vec::new() };
    steps
        .iter()
        .map(|s| {
            let mut h = blake3::Hasher::new();
            h.update(s.run.as_bytes());
            h.update(b"\0");
            h.update(s.dir.as_bytes());
            h.update(b"\0");
            h.update(s.stage.as_deref().unwrap_or("").as_bytes());
            let mut named: Vec<&str> = Vec::new();
            let mut globbed: Vec<(&str, &str)> = Vec::new();
            for i in &s.inputs {
                if globs(i) {
                    if let Ok(g) = globset::Glob::new(i) {
                        let m = g.compile_matcher();
                        globbed
                            .extend(ids.iter().filter(|(f, _)| m.is_match(f)).map(|(f, id)| (f.as_str(), id.as_str())));
                    }
                } else {
                    named.push(i);
                }
            }
            named.sort_unstable();
            named.dedup();
            for f in named {
                h.update(f.as_bytes());
                h.update(b"\0");
                match std::fs::read(root.join(f)) {
                    Ok(b) => h.update(&b),
                    Err(_) => h.update(b"\x01missing"),
                };
            }
            globbed.sort_unstable();
            globbed.dedup();
            for (f, id) in globbed {
                h.update(f.as_bytes());
                h.update(b"\0");
                h.update(id.as_bytes());
            }
            format!("{HASH_VERSION}{}", &h.finalize().to_hex()[..16])
        })
        .collect()
}

/// Where a step's outputs are under `root` (each output name found under the step's folder, not
/// looking inside a found one or inside .git).
pub fn output_dirs(root: &Path, s: &Step) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let base = root.join(&s.dir);
    fn walk(dir: &Path, names: &[String], depth: usize, found: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if !ft.is_dir() {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if names.contains(&name) {
                found.push(e.path());
            } else if depth < 6 && name != ".git" && !name.starts_with('.') {
                walk(&e.path(), names, depth + 1, found);
            }
        }
    }
    walk(&base, &s.outputs, 0, &mut found);
    found
}

/// Whether any of a step's outputs is under `root`: the step's own folder first, then a walk that
/// stops at the first one found (`output_dirs` walks the whole tree).
pub fn has_outputs(root: &Path, s: &Step) -> bool {
    let base = root.join(&s.dir);
    // A generator's output can be a file.
    if s.outputs.iter().any(|o| base.join(o).exists()) {
        return true;
    }
    fn walk(dir: &Path, names: &[String], depth: usize) -> bool {
        let Ok(rd) = std::fs::read_dir(dir) else { return false };
        let mut subdirs = Vec::new();
        for e in rd.flatten() {
            if !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if names.contains(&name) {
                return true;
            }
            if depth < 6 && name != ".git" && !name.starts_with('.') {
                subdirs.push(e.path());
            }
        }
        subdirs.iter().any(|d| walk(d, names, depth + 1))
    }
    walk(&base, &s.outputs, 0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ran {
    pub name: String,
    pub ok: bool,
    pub ms: u64,
    /// Why it ran: "new", "inputs changed", "outputs missing".
    pub why: String,
    /// Last lines of output, when it failed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tail: String,
}

/// Run one step in the worktree at `root`. `env` is added to its environment.
pub fn run(root: &Path, s: &Step, why: &str, env: &BTreeMap<String, String>) -> Ran {
    let t = std::time::Instant::now();
    let cwd = root.join(&s.dir);
    // With a stage, `gm run` decides: it knows whether the step gets secrets.
    let cache = if s.stage.is_none() { crate::build_cache::env(root) } else { BTreeMap::new() };
    let mut cmd = match &s.stage {
        Some(stage) => {
            let gm = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("gm"));
            let mut c = Command::new(gm);
            c.args(["run", "--redact", "--stage", stage, "--", "sh", "-c", &s.run]);
            c
        }
        None => {
            let mut c = Command::new("sh");
            c.args(["-c", &s.run]);
            c
        }
    };
    cmd.current_dir(&cwd)
        .envs(&cache)
        .env("PATH", crate::toolchain::path_env())
        .envs(env)
        .env("CI", "true")
        .env(crate::secrets::KEPT_OUTPUT, "1")
        .stdin(Stdio::null());
    let out = cmd.output();
    let ms = t.elapsed().as_millis() as u64;
    crate::build_cache::count(&cache);
    match out {
        Ok(o) if o.status.success() => Ran { name: s.name.clone(), ok: true, ms, why: why.into(), tail: String::new() },
        Ok(o) => {
            let all = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            let lines: Vec<&str> = all.lines().collect();
            let tail = lines[lines.len().saturating_sub(15)..].join("\n");
            Ran { name: s.name.clone(), ok: false, ms, why: why.into(), tail }
        }
        Err(e) => Ran { name: s.name.clone(), ok: false, ms, why: why.into(), tail: e.to_string() },
    }
}

/// Python virtualenvs record absolute paths (script shebangs, `activate`, `pyvenv.cfg`, editable
/// installs). In a copy they still name the original, so rewrite those few text files.
/// (The same fix clove makes, https://github.com/pierre-borckmans/clove, MIT.)
pub fn relocate_venvs(root: &Path, from_root: &Path, steps: &[Step]) -> usize {
    let (from, to) = (format!("{}/", from_root.display()), format!("{}/", root.display()));
    if from == to {
        return 0;
    }
    let mut moved = 0;
    for s in steps.iter().filter(|s| s.outputs.iter().any(|o| o == ".venv")) {
        for venv in output_dirs(root, s) {
            let mut files: Vec<PathBuf> = vec![venv.join("pyvenv.cfg")];
            for sub in ["bin", "Scripts"] {
                if let Ok(rd) = std::fs::read_dir(venv.join(sub)) {
                    files.extend(rd.flatten().map(|e| e.path()));
                }
            }
            if let Ok(rd) = std::fs::read_dir(venv.join("lib")) {
                for py in rd.flatten() {
                    if let Ok(sp) = std::fs::read_dir(py.path().join("site-packages")) {
                        for e in sp.flatten() {
                            let n = e.file_name().to_string_lossy().into_owned();
                            if n.ends_with(".pth") || n.starts_with("__editable__") {
                                files.push(e.path());
                            } else if n.ends_with(".dist-info") {
                                files.push(e.path().join("direct_url.json"));
                            }
                        }
                    }
                }
            }
            // Tens of scripts, each a read, a write and a rename: spread over a few threads.
            let fix = |f: &PathBuf| -> bool {
                let Ok(md) = std::fs::symlink_metadata(f) else { return false };
                if !md.is_file() || md.len() > 1 << 20 {
                    return false;
                }
                let Ok(b) = std::fs::read(f) else { return false };
                if b.contains(&0) {
                    return false;
                }
                let s = String::from_utf8_lossy(&b);
                if !s.contains(&from) {
                    return false;
                }
                // Replace the file rather than write through: it may share blocks with the original.
                let mut tmp = f.clone().into_os_string();
                tmp.push(".gm-tmp");
                let tmp = PathBuf::from(tmp);
                if std::fs::write(&tmp, s.replace(&from, &to)).is_err() {
                    return false;
                }
                let _ = std::fs::set_permissions(&tmp, md.permissions());
                std::fs::rename(&tmp, f).is_ok()
            };
            let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
            let chunk = files.len().div_ceil(threads).max(8);
            let any = std::thread::scope(|sc| {
                let fix = &fix;
                files
                    .chunks(chunk)
                    .map(|c| sc.spawn(move || c.iter().fold(false, |a, f| fix(f) | a)))
                    .collect::<Vec<_>>()
                    .into_iter()
                    .any(|h| h.join().unwrap_or(false))
            });
            moved += any as usize;
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_parses_and_rejects_unknown() {
        let c = parse(
            "steps:\n  - name: api\n    run: make deps\n    inputs: [api/go.sum]\nskip: [POC]\nport_stride: 100\n",
        )
        .unwrap();
        assert_eq!(c.steps[0].name, "api");
        assert_eq!(c.port_stride, Some(100));
        assert!(parse("stepz: []").is_err());
    }

    #[test]
    fn detects_lockfiles() {
        let base = std::env::temp_dir().join(format!("gm-steps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("web")).unwrap();
        for (f, c) in [
            ("uv.lock", "x"),
            ("pyproject.toml", "x"),
            ("web/pnpm-lock.yaml", "x"),
            ("web/src/__tests__/fixtures/hash/yarn.lock", "x"),
            ("web/package.json", "{}"),
            ("POC/package-lock.json", "{}"),
        ] {
            std::fs::create_dir_all(base.join(f).parent().unwrap()).unwrap();
            std::fs::write(base.join(f), c).unwrap();
        }
        let git = |a: &[&str]| {
            assert!(
                Command::new(crate::sysdetect::git())
                    .arg("-C")
                    .arg(&base)
                    .args(a)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .unwrap()
                    .success()
            )
        };
        git(&["init", "-q"]);
        git(&["add", "."]);
        let cfg = parse(
            "skip: [POC]\nsteps:\n  - { name: uv, run: uv sync --all-packages, inputs: [uv.lock], outputs: [.venv] }\n",
        )
        .unwrap();
        let s = steps(&base, &cfg);
        let names: Vec<_> = s.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["uv", "pnpm web"]);
        assert_eq!(s[1].inputs, vec!["web/pnpm-lock.yaml", "web/package.json"]);
        assert_eq!(s[0].run, "uv sync --all-packages");
        let h1 = input_hashes(&base, &s[1..2]).remove(0);
        std::fs::write(base.join("web/package.json"), "{\"x\":1}").unwrap();
        assert_ne!(h1, input_hashes(&base, &s[1..2]).remove(0));
        let _ = std::fs::remove_dir_all(&base);
    }
}
