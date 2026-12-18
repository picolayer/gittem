//! Verified results (L3 in the change-to-merge spec): `gm verify` run by the hub on a committed
//! tree, recorded with what ran, how it went and on which machine, and signed with the hub's key.
//!
//! The hub runs the commands, not the agent. Agents (the MCP tool, `gm verify --record`) can ask
//! for a verification; nothing lets them write or change a result. A result is bound to its commit
//! and tree, so a worktree with uncommitted changes can't be verified. Results are kept in
//! `~/.gittem/verified/`, and can be posted to GitHub as the commit status `gittem/verified`.
//!
//! The signature says which hub produced a result and that it wasn't edited since. It doesn't
//! keep a process running as the same OS user from reading the hub's key: that needs the hub to
//! run as another user, or the key in a hardware keystore.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StepResult {
    pub workflow: String,
    pub job: String,
    /// The job's key in the workflow (`github.job` in CI) and the matrix values of this copy.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub job_id: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub matrix: BTreeMap<String, String>,
    pub name: String,
    pub kind: String,
    pub command: String,
    pub ok: bool,
    pub code: Option<i32>,
    pub secs: f64,
    pub timed_out: bool,
    /// `continue-on-error`: its failure doesn't fail the result.
    #[serde(default)]
    pub may_fail: bool,
    #[serde(default)]
    pub failing_tests: Vec<String>,
    /// Failing tests that were quarantined on the default branch: the step counts as passed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quarantined: Vec<String>,
    /// The step's output, on the machine that ran it: relative to `~/.gittem/verified/` when kept
    /// there.
    pub log: Option<String>,
}

/// A step of a started job that didn't run in the verification, and why.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LeftOut {
    pub workflow: String,
    pub job: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub job_id: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub matrix: BTreeMap<String, String>,
    pub name: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    pub why: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Machine {
    /// The hub's public key (hex): who signed.
    pub hub: String,
    pub user: String,
    pub host: String,
    pub os: String,
    pub arch: String,
    /// gittem's version.
    pub gm: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Record {
    pub v: u32,
    /// owner/name on the forge, when the repository has one.
    pub repo: Option<String>,
    pub commit: String,
    pub tree: String,
    /// The commit it was compared with: the merge base with the base branch.
    pub base: Option<String>,
    pub changed: usize,
    /// The tests the change reaches, as `gm verify` found them.
    pub selection: String,
    pub workflows: Vec<String>,
    pub ok: bool,
    /// RFC 3339, UTC.
    pub started: String,
    pub secs: f64,
    pub steps: Vec<StepResult>,
    /// Steps of the started jobs that didn't run here, counted by why.
    pub not_run: BTreeMap<String, usize>,
    /// Jobs left out, and why.
    pub jobs_left_out: Vec<(String, String)>,
    /// Files the steps changed (a formatter that rewrote something, a generator).
    pub wrote: Vec<String>,
    /// Versions of the toolchains the commands used.
    pub tools: BTreeMap<String, String>,
    /// The verified commit this built on: test steps that passed there ran only what changed since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// Test steps that passed in that result and that nothing since reaches, so they didn't run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub carried: Vec<String>,
    /// `--job`: only these jobs ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    /// `--all`: test steps ran whole.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all: bool,
    /// Each step left out, with its job: what CI checks before it skips a job (`gm ci verified`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<LeftOut>,
    pub machine: Machine,
    /// ed25519 over this record with `sig` empty, by `machine.hub`.
    pub sig: String,
}

fn canonical(r: &Record) -> Vec<u8> {
    let mut c = r.clone();
    c.sig.clear();
    serde_json::to_vec(&c).unwrap_or_default()
}

pub fn sign(r: &mut Record, me: &crate::hub::team::Identity) {
    r.machine.hub = me.id.clone();
    r.sig = me.sign(&canonical(r));
}

/// The signature checks out against the key the record names.
pub fn valid(r: &Record) -> bool {
    crate::hub::team::verify(&r.machine.hub, &canonical(r), &r.sig)
}

pub fn dir() -> PathBuf {
    crate::sysdetect::gittem_dir().join("verified")
}

fn path_of(commit: &str) -> PathBuf {
    dir().join(format!("{commit}.json"))
}

pub fn save(r: &Record) -> std::io::Result<()> {
    std::fs::create_dir_all(dir())?;
    let tmp = dir().join(format!(".{}.tmp", r.commit));
    std::fs::write(&tmp, serde_json::to_vec_pretty(r).unwrap_or_default())?;
    std::fs::rename(tmp, path_of(&r.commit))
}

pub fn load(commit: &str) -> Option<Record> {
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    serde_json::from_slice(&std::fs::read(path_of(commit)).ok()?).ok()
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stderr(Stdio::null())
        .output()
        .ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// The commit and tree `rev` names.
pub fn resolve(root: &Path, rev: &str) -> Option<(String, String)> {
    let c = git(root, &["rev-parse", "--verify", "--quiet", &format!("{rev}^{{commit}}")])?;
    let t = git(root, &["rev-parse", &format!("{c}^{{tree}}")])?;
    Some((c, t))
}

/// Files changed or added and not ignored: what a commit doesn't hold.
pub fn uncommitted(root: &Path) -> Vec<String> {
    let o = Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false", "status", "--porcelain=v1", "-z", "--untracked-files=all"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stderr(Stdio::null())
        .output();
    let Ok(o) = o else { return vec!["(git status failed)".into()] };
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    let mut out = Vec::new();
    let mut it = text.split('\0');
    while let Some(e) = it.next() {
        if e.len() > 3 {
            out.push(e[3..].to_string());
            // A rename's old path follows.
            if e.starts_with('R') || e.starts_with('C') {
                it.next();
            }
        }
    }
    out
}

/// The toolchain versions behind the commands that ran.
fn tools(steps: &[StepResult], root: &Path) -> BTreeMap<String, String> {
    const KNOWN: &[(&str, &[&str], &[&str])] = &[
        ("go", &["go", "golangci-lint", "make"], &["go", "version"]),
        ("rust", &["cargo", "rustc", "cargo-nextest"], &["rustc", "--version"]),
        (
            "python",
            &["python", "python3", "pytest", "tox", "nox", "pip", "uv", "ruff", "mypy"],
            &["python3", "--version"],
        ),
        ("node", &["node", "npm", "npx", "pnpm", "yarn", "bun"], &["node", "--version"]),
        ("pnpm", &["pnpm"], &["pnpm", "--version"]),
        ("tox", &["tox"], &["tox", "--version"]),
        ("golangci-lint", &["golangci-lint"], &["golangci-lint", "--version"]),
    ];
    let words: std::collections::BTreeSet<&str> = steps
        .iter()
        .flat_map(|s| s.command.split(|c: char| c.is_whitespace() || c == ';' || c == '&' || c == '|'))
        .map(|w| w.rsplit('/').next().unwrap_or(w))
        .collect();
    let mut out = BTreeMap::new();
    for (name, uses, cmd) in KNOWN {
        if !uses.iter().any(|u| words.contains(u)) {
            continue;
        }
        let v = Command::new(cmd[0])
            .args(&cmd[1..])
            .current_dir(root)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success());
        if let Some(line) =
            v.and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().map(|l| l.trim().to_string()))
        {
            out.insert(name.to_string(), line.chars().take(120).collect());
        }
    }
    out
}

fn host() -> String {
    Command::new("hostname")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

/// A record from `gm verify --json`'s output, before it's signed.
pub fn from_outcome(out: &Value, root: &Path, commit: &str, tree: &str, started: &str, logs: Option<&Path>) -> Record {
    let plan = &out["plan"];
    let steps = plan["steps"].as_array().cloned().unwrap_or_default();
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let ran: Vec<StepResult> = out["ran"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let i = r["step"].as_u64().unwrap_or(0) as usize;
            let st = steps.get(i).cloned().unwrap_or(Value::Null);
            // Relative to ~/.gittem/verified/ when kept there: a published record names no home folder.
            let log = logs.map(|d| d.join(format!("{i}.log"))).filter(|p| p.is_file()).map(|p| {
                p.strip_prefix(dir())
                    .map(|r| r.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| p.to_string_lossy().into_owned())
            });
            StepResult {
                workflow: s(&st["workflow"]),
                job: s(&st["job"]),
                job_id: s(&st["job_id"]),
                matrix: strmap(&st["matrix"]),
                name: s(&st["name"]),
                kind: s(&st["kind"]),
                command: s(&st["command"]),
                ok: r["ok"].as_bool().unwrap_or(false),
                code: r["code"].as_i64().map(|c| c as i32),
                secs: (r["secs"].as_f64().unwrap_or(0.0) * 10.0).round() / 10.0,
                timed_out: r["timed_out"].as_bool().unwrap_or(false),
                may_fail: st["may_fail"].as_bool().unwrap_or(false),
                failing_tests: r["failing_tests"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| t.as_str().map(str::to_string))
                    .collect(),
                quarantined: r["quarantined"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| t.as_str().map(str::to_string))
                    .collect(),
                log,
            }
        })
        .collect();
    let mut not_run = BTreeMap::new();
    for st in &steps {
        if let Some(why) = st["skip"].as_str().filter(|w| !w.starts_with("passed in the verified")) {
            // "runs the action x/y@sha" → "runs an action"; keep reasons countable.
            let why = why.split(" (").next().unwrap_or(why);
            let why = if why.starts_with("runs the action") {
                "runs an action"
            } else if why.starts_with("the same as in") {
                "the same command as another job"
            } else {
                why
            };
            *not_run.entry(why.to_string()).or_insert(0) += 1;
        }
    }
    let left_out: Vec<LeftOut> = steps
        .iter()
        .filter_map(|st| {
            Some(LeftOut {
                why: st["skip"].as_str()?.to_string(),
                workflow: s(&st["workflow"]),
                job: s(&st["job"]),
                job_id: s(&st["job_id"]),
                matrix: strmap(&st["matrix"]),
                name: s(&st["name"]),
                kind: s(&st["kind"]),
                command: st["command"].as_str().map(str::to_string),
            })
        })
        .collect();
    let pairs = |v: &Value| -> Vec<(String, String)> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_str()?.to_string())))
            .collect()
    };
    Record {
        v: 1,
        repo: crate::forge::detect(root).map(|r| format!("{}/{}", r.owner, r.name)),
        commit: commit.into(),
        tree: tree.into(),
        base: plan["base_sha"].as_str().map(str::to_string),
        changed: plan["changed"].as_array().map(|a| a.len()).unwrap_or(0),
        selection: s(&plan["selection"]),
        workflows: plan["workflows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| w.as_str().map(str::to_string))
            .collect(),
        ok: out["ok"].as_bool().unwrap_or(false),
        started: started.into(),
        secs: (out["secs"].as_f64().unwrap_or(0.0) * 10.0).round() / 10.0,
        tools: tools(&ran, root),
        since: plan["since"].as_str().map(str::to_string),
        carried: plan["carried"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c.as_str().map(str::to_string))
            .collect(),
        job: None,
        all: false,
        left_out,
        steps: ran,
        not_run,
        jobs_left_out: pairs(&plan["jobs_left_out"]),
        wrote: out["wrote"].as_array().into_iter().flatten().filter_map(|w| w.as_str().map(str::to_string)).collect(),
        machine: Machine {
            hub: String::new(),
            user: std::env::var("USER").unwrap_or_default(),
            host: host(),
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            gm: env!("CARGO_PKG_VERSION").into(),
        },
        sig: String::new(),
    }
}

/// The newest passing, untampered result for HEAD or one of the 30 commits before it (first
/// parents), made of every job: what `--since auto` builds on.
pub fn nearest(root: &Path) -> Option<Record> {
    let ok = |c: &str| load(c.trim()).filter(|r| r.ok && r.job.is_none() && valid(r));
    let revs = git(root, &["rev-list", "--first-parent", "-n", "30", "HEAD"])?;
    if let Some(r) = revs.lines().find_map(ok) {
        return Some(r);
    }
    // A rebase takes the commits verified before it out of the branch's history; the branch's
    // reflog still has them. The diff from such a commit is everything that differs from it, the
    // base's changes included, so building on it is as sound as building on an ancestor.
    let branch = git(root, &["symbolic-ref", "-q", "--short", "HEAD"])?;
    let log = git(root, &["reflog", "show", "--format=%H", "-n", "50", &format!("refs/heads/{}", branch.trim())])?;
    log.lines().find_map(ok)
}

/// What a later verification builds on: the test steps that passed in `r`, ran or carried.
pub fn since_of(r: &Record) -> crate::verify::Since {
    let mut passed: std::collections::BTreeSet<String> = r
        .steps
        .iter()
        .filter(|s| s.ok && s.kind == "test")
        .map(|s| crate::verify::step_key(&s.workflow, &s.job, &s.name))
        .collect();
    passed.extend(r.carried.iter().cloned());
    crate::verify::Since { commit: r.commit.clone(), passed }
}

/// A JSON object of matrix values as strings, nested keys joined with `.`: `{"py": 3.12,
/// "os": {"name": "x"}}` → `py=3.12, os.name=x`. Anything else is empty.
pub fn strmap(v: &Value) -> BTreeMap<String, String> {
    fn walk(prefix: &str, v: &Value, out: &mut BTreeMap<String, String>) {
        match v {
            Value::Object(m) => {
                for (k, v) in m {
                    walk(&if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") }, v, out);
                }
            }
            Value::String(s) => {
                out.insert(prefix.to_string(), s.clone());
            }
            Value::Null => {}
            x => {
                out.insert(prefix.to_string(), x.to_string());
            }
        }
    }
    let mut out = BTreeMap::new();
    if v.is_object() {
        walk("", v, &mut out);
    }
    out
}

// ---- CI skips what's verified (L4) ----

/// Where a record travels with its commit: a commit with no parent whose tree holds `record.json`.
pub const REF_PREFIX: &str = "refs/gittem/verified/";
/// The keys of the hubs CI trusts, one per line (`<hex key>  label`), read from the base branch.
pub const KEYS_FILE: &str = ".gittem/verified-keys";

fn git_in(root: &Path, args: &[&str], stdin: Option<&[u8]>) -> Result<String, String> {
    use std::io::Write;
    let mut c = Command::new(crate::sysdetect::git());
    c.arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin.is_some() {
        c.stdin(Stdio::piped());
    }
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    if let (Some(input), Some(mut w)) = (stdin, child.stdin.take()) {
        w.write_all(input).map_err(|e| e.to_string())?;
    }
    let o = child.wait_with_output().map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().lines().last().unwrap_or("git failed").to_string())
    }
}

/// Keep `r` in the repository as `refs/gittem/verified/<commit>`.
pub fn store_ref(root: &Path, r: &Record) -> Result<String, String> {
    let json = serde_json::to_vec_pretty(r).map_err(|e| e.to_string())?;
    let blob = git_in(root, &["hash-object", "-w", "--stdin"], Some(&json))?;
    let tree = git_in(root, &["mktree"], Some(format!("100644 blob {blob}\trecord.json\n").as_bytes()))?;
    let msg = format!("gittem verified {}", r.commit);
    let c = git_in(
        root,
        &["-c", "user.name=gittem", "-c", "user.email=verified@gittem.invalid", "commit-tree", &tree, "-m", &msg],
        None,
    )?;
    let name = format!("{REF_PREFIX}{}", r.commit);
    git_in(root, &["update-ref", &name, &c], None)?;
    Ok(name)
}

/// Push `refs/gittem/verified/<commit>` to `remote`, replacing an older result.
pub fn push_ref(root: &Path, remote: &str, commit: &str) -> Result<String, String> {
    let name = format!("{REF_PREFIX}{commit}");
    git_in(root, &["push", "--quiet", remote, &format!("+{name}:{name}")], None)
        .map(|_| format!("pushed {name} to {remote}"))
}

pub fn read_ref(root: &Path, name: &str) -> Option<Record> {
    serde_json::from_str(&git_in(root, &["show", &format!("{name}:record.json")], None).ok()?).ok()
}

/// Whether `r` verified CI's job `job_id` in `workflow`, for its `matrix` values: Ok(what ran) or
/// Err(why it can't be skipped).
pub fn covers(r: &Record, workflow: &str, job_id: &str, matrix: &BTreeMap<String, String>) -> Result<String, String> {
    let same = |w: &str, id: &str, m: &BTreeMap<String, String>| w == workflow && id == job_id && m == matrix;
    let ran: Vec<&StepResult> = r.steps.iter().filter(|s| same(&s.workflow, &s.job_id, &s.matrix)).collect();
    let left: Vec<&LeftOut> = r.left_out.iter().filter(|s| same(&s.workflow, &s.job_id, &s.matrix)).collect();
    if ran.is_empty() && left.is_empty() {
        let why = r
            .jobs_left_out
            .iter()
            .find(|(n, _)| n == job_id || n.starts_with(&format!("{job_id} (")))
            .map(|(_, w)| w.clone());
        return Err(match why {
            Some(w) => format!("the verification left this job out: {w}"),
            None if matrix.is_empty() => "the verification didn't run this job".into(),
            None => "the verification didn't run this copy of the job's matrix".into(),
        });
    }
    if let Some(f) = ran.iter().find(|s| !s.ok && !s.may_fail) {
        return Err(format!("`{}` failed in the verification", f.name));
    }
    let mut carried = 0;
    for l in &left {
        if l.why.starts_with("passed in the verified") {
            carried += 1;
            continue;
        }
        // The same command ran in another job: fine when it passed everywhere it ran.
        let same_ran = l.why.starts_with("the same as in")
            && l.command.as_ref().is_some_and(|c| {
                r.steps.iter().any(|s| &s.command == c) && r.steps.iter().filter(|s| &s.command == c).all(|s| s.ok)
            });
        if !(matches!(l.kind.as_str(), "setup" | "env" | "ci") || same_ran) {
            return Err(format!("`{}` didn't run in the verification: {}", l.name, l.why));
        }
    }
    let worked = ran.iter().filter(|s| matches!(s.kind.as_str(), "check" | "test" | "build" | "run")).count() + carried;
    if worked == 0 {
        return Err("only setup steps of this job ran in the verification".into());
    }
    Ok(format!(
        "{} step{} passed{}",
        ran.len(),
        if ran.len() == 1 { "" } else { "s" },
        if carried > 0 { format!(", {carried} carried over from an earlier verified commit") } else { String::new() }
    ))
}

/// What `gm ci verified` was asked.
pub struct CiCheck {
    pub job: String,
    pub matrix: BTreeMap<String, String>,
    pub workflow: Option<String>,
    pub commit: Option<String>,
    pub base: Option<String>,
    pub remote: String,
}

/// In a GitHub Actions job of a pull request: whether a trusted, passing verified result covers
/// this job for exactly the tree CI checked out. (verified, why).
/// Where CI may skip what's verified, from `.gittem/ci.yaml` on the base branch.
pub const POLICY_FILE: &str = ".gittem/ci.yaml";

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CiPolicy {
    /// Pull requests into these branches (globs) may skip jobs a verified result covers. Unset:
    /// any branch.
    #[serde(default)]
    pub verified_skips: Option<Vec<String>>,
    /// Branches (globs) where everything always runs: pull requests into them skip nothing.
    /// Pushes never skip.
    #[serde(default)]
    pub full_suite: Vec<String>,
}

/// Whether the policy lets a pull request into `branch` skip verified jobs. A policy that doesn't
/// parse skips nothing.
pub fn policy_allows(text: Option<&str>, branch: &str) -> Result<(), String> {
    let Some(text) = text.filter(|t| !t.trim().is_empty()) else { return Ok(()) };
    let p: CiPolicy = serde_yaml_ng::from_str(text)
        .map_err(|e| format!("{POLICY_FILE} on the base branch doesn't parse, so everything runs: {e}"))?;
    let matches = |globs: &[String]| {
        globs.iter().any(|g| globset::Glob::new(g).map(|g| g.compile_matcher().is_match(branch)).unwrap_or(g == branch))
    };
    if matches(&p.full_suite) {
        return Err(format!("the policy in {POLICY_FILE} runs the full suite for pull requests into {branch}"));
    }
    if let Some(allowed) = &p.verified_skips
        && !matches(allowed)
    {
        return Err(format!(
            "the policy in {POLICY_FILE} lets only pull requests into {} skip verified jobs, not into {branch}",
            allowed.join(", ")
        ));
    }
    Ok(())
}

pub fn ci_check(root: &Path, o: &CiCheck) -> (bool, String) {
    if std::env::var("GITTEM_VERIFIED").is_ok_and(|v| v == "off" || v == "0") {
        return (false, "turned off (GITTEM_VERIFIED=off)".into());
    }
    let event: Value = std::env::var("GITHUB_EVENT_PATH")
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    let pr = &event["pull_request"];
    if pr.is_null() && o.commit.is_none() {
        return (false, "only pull request runs are checked".into());
    }
    let Some(head) = o.commit.clone().or_else(|| pr["head"]["sha"].as_str().map(str::to_string)) else {
        return (false, "no head commit".into());
    };
    let Ok(tree) = git_in(root, &["rev-parse", "HEAD^{tree}"], None) else { return (false, "no checkout here".into()) };
    // CI checks out the merge of the head into the base: its first parent is the base.
    let parents: Vec<String> = git_in(root, &["cat-file", "-p", "HEAD"], None)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("parent ").map(str::to_string))
        .collect();
    let base = o
        .base
        .clone()
        .or_else(|| (parents.len() == 2 && parents[1] == head).then(|| parents[0].clone()))
        .or_else(|| pr["base"]["sha"].as_str().map(str::to_string));
    let Some(base) = base else { return (false, "no base commit to read the trusted keys from".into()) };
    if git_in(root, &["cat-file", "-e", &format!("{base}^{{commit}}")], None).is_err() {
        let _ = git_in(root, &["fetch", "--quiet", "--no-tags", "--depth=1", &o.remote, &base], None);
    }
    // The policy and the keys come from the base branch, never from the change being checked: a
    // change can't loosen the rules for itself.
    let into = pr["base"]["ref"]
        .as_str()
        .map(str::to_string)
        .or_else(|| std::env::var("GITHUB_BASE_REF").ok().filter(|b| !b.is_empty()));
    if let Some(into) = &into {
        let policy = git_in(root, &["show", &format!("{base}:{POLICY_FILE}")], None).ok();
        if let Err(why) = policy_allows(policy.as_deref(), into) {
            return (false, why);
        }
    }
    let keys: Vec<String> = git_in(root, &["show", &format!("{base}:{KEYS_FILE}")], None)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|k| k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_lowercase)
        .collect();
    if keys.is_empty() {
        return (false, format!("no hub is trusted: the base branch has no keys in {KEYS_FILE}"));
    }
    let name = format!("{REF_PREFIX}{head}");
    let mut found = read_ref(root, &name);
    let head_repo = pr["head"]["repo"]["clone_url"].as_str().map(str::to_string);
    for remote in std::iter::once(o.remote.clone()).chain(head_repo) {
        if found.is_some() {
            break;
        }
        if git_in(root, &["fetch", "--quiet", "--no-tags", "--depth=1", &remote, &format!("+{name}:{name}")], None)
            .is_ok()
        {
            found = read_ref(root, &name);
        }
    }
    let short = &head[..12.min(head.len())];
    let Some(r) = found else { return (false, format!("no verified result for {short}")) };
    if r.commit != head || !valid(&r) {
        return (
            false,
            format!("the verified result for {short} doesn't check out: it was changed after it was signed"),
        );
    }
    if !keys.contains(&r.machine.hub.to_lowercase()) {
        return (
            false,
            format!(
                "signed by a hub the base branch doesn't trust ({}…, {}@{})",
                &r.machine.hub[..8.min(r.machine.hub.len())],
                r.machine.user,
                r.machine.host
            ),
        );
    }
    if r.tree != tree {
        return (
            false,
            format!(
                "CI runs a different tree than the one verified: the base moved since {short} was verified. Rebase or merge, verify again and push"
            ),
        );
    }
    let workflow = o
        .workflow
        .clone()
        .or_else(|| {
            std::env::var("GITHUB_WORKFLOW_REF")
                .ok()
                .and_then(|w| w.split('@').next().and_then(|p| p.rsplit('/').next()).map(str::to_string))
        })
        .unwrap_or_default();
    match covers(&r, &workflow, &o.job, &o.matrix) {
        Ok(what) => (
            true,
            format!("verified on {}@{} at {}: {what} ({})", r.machine.user, r.machine.host, r.started, r.selection),
        ),
        Err(why) => (false, why),
    }
}

fn dur(s: f64) -> String {
    if s < 60.0 { format!("{s:.1} s") } else { format!("{}m{:02}s", (s / 60.0) as u64, (s % 60.0) as u64) }
}

/// One line: what passed, how long it took, where.
pub fn headline(r: &Record) -> String {
    let failed = r.steps.iter().filter(|s| !s.ok && !s.may_fail).count();
    let what = if r.steps.is_empty() {
        "nothing CI would run reaches this change".to_string()
    } else if failed == 0 {
        format!("{} step{} passed", r.steps.len(), if r.steps.len() == 1 { "" } else { "s" })
    } else {
        format!("{failed} of {} steps failed", r.steps.len())
    };
    format!("{what} in {} on {} ({}, {})", dur(r.secs), r.machine.host, r.machine.os, r.machine.arch)
}

/// The record for a person: `signer` says whose key signed it ("this hub", "teammate ann", …).
pub fn render(r: &Record, valid: bool, signer: &str) -> String {
    let mut o = format!(
        "{} {}: {}.\nTree {}, compared with {} ({} changed file{}; tests: {}). Started {}.\n",
        &r.commit[..12.min(r.commit.len())],
        if r.ok { "verified" } else { "failed verification" },
        headline(r),
        &r.tree[..12.min(r.tree.len())],
        r.base.as_deref().map(|b| &b[..12.min(b.len())]).unwrap_or("the base"),
        r.changed,
        if r.changed == 1 { "" } else { "s" },
        r.selection,
        r.started,
    );
    o.push_str(&format!(
        "Signed by hub {} ({signer}): {}.\n",
        &r.machine.hub[..8.min(r.machine.hub.len())],
        if valid {
            "the signature checks out"
        } else {
            "THE SIGNATURE DOES NOT MATCH: the record was changed after it was signed"
        }
    ));
    let mut job = String::new();
    for s in &r.steps {
        let j = format!("{} · {}", s.workflow, s.job);
        if j != job {
            o.push_str(&format!("\n{j}\n"));
            job = j;
        }
        let mark = if s.ok {
            "ok  "
        } else if s.may_fail {
            "fail (allowed)"
        } else {
            "FAIL"
        };
        let cmd: String = s.command.lines().next().unwrap_or("").chars().take(100).collect();
        o.push_str(&format!("  {mark} {:<6} {:>8}  {cmd}\n", s.kind, dur(s.secs)));
        if !s.failing_tests.is_empty() {
            o.push_str(&format!(
                "       failing: {}\n",
                s.failing_tests.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
            ));
        }
    }
    if let Some(s) = &r.since {
        if r.carried.is_empty() {
            o.push_str(&format!(
                "\nBuilt on the verified {}: test steps that passed there ran what changed since.\n",
                &s[..12.min(s.len())]
            ));
        } else {
            o.push_str(&format!(
                "\nCarried over from the verified {} (nothing they test changed since): {}.\n",
                &s[..12.min(s.len())],
                r.carried.join("; ")
            ));
        }
    }
    if !r.not_run.is_empty() {
        o.push_str(&format!(
            "\nNot run here: {}.\n",
            r.not_run.iter().map(|(k, n)| format!("{k} ({n})")).collect::<Vec<_>>().join("; ")
        ));
    }
    if !r.jobs_left_out.is_empty() {
        o.push_str(&format!(
            "Jobs left out: {}.\n",
            r.jobs_left_out
                .iter()
                .map(|(j, w)| format!("{j} ({})", w.split(" (").next().unwrap_or(w)))
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    if !r.wrote.is_empty() {
        o.push_str(&format!("Steps changed files: {}.\n", r.wrote.join(", ")));
    }
    if !r.tools.is_empty() {
        o.push_str(&format!("Toolchains: {}.\n", r.tools.values().cloned().collect::<Vec<_>>().join("; ")));
    }
    o
}

/// The commit status's description: GitHub keeps 140 characters.
pub fn status_description(r: &Record) -> String {
    let d = format!("{} · signed {}", headline(r), &r.machine.hub[..8.min(r.machine.hub.len())]);
    if d.chars().count() <= 140 { d } else { d.chars().take(139).collect::<String>() + "…" }
}

/// Posts the result to GitHub as the commit status `gittem/verified`.
pub async fn publish(r: &Record, root: &Path, http: &reqwest::Client) -> anyhow::Result<String> {
    let repo = crate::forge::detect(root).ok_or_else(|| anyhow::anyhow!("the repository has no GitHub remote"))?;
    if repo.host != "github.com" {
        anyhow::bail!("only GitHub is supported, not {}", repo.host);
    }
    let (token, _) = crate::forge::github_token(&repo.host)
        .ok_or_else(|| anyhow::anyhow!("no GitHub token: set GITHUB_TOKEN or run `gh auth login`"))?;
    let body = serde_json::json!({
        "state": if r.ok { "success" } else { "failure" },
        "context": "gittem/verified",
        "description": status_description(r),
    });
    let url = format!("https://api.github.com/repos/{}/{}/statuses/{}", repo.owner, repo.name, r.commit);
    let resp = http
        .post(&url)
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "gittem")
        .json(&body)
        .send()
        .await?;
    if !resp.status().is_success() {
        let code = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("GitHub answered {code}: {}", text.chars().take(200).collect::<String>());
    }
    Ok(format!(
        "posted gittem/verified ({}) on {}/{}@{}",
        body["state"].as_str().unwrap_or(""),
        repo.owner,
        repo.name,
        &r.commit[..12]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> Record {
        let out = serde_json::json!({
            "plan": {
                "base_sha": "b".repeat(40), "changed": ["src/a.py"], "selection": "1 of 9 test files", "workflows": ["ci.yml"],
                "jobs_left_out": [["windows", "runs on Windows"]],
                "steps": [
                    {"workflow": "ci.yml", "job": "test", "name": "Test", "kind": "test", "command": "pytest tests/test_a.py", "skip": null, "may_fail": false},
                    {"workflow": "ci.yml", "job": "test", "name": "Setup", "kind": "setup", "command": null, "skip": "runs the action actions/setup-python@abc", "may_fail": false},
                    {"workflow": "ci.yml", "job": "lint", "name": "Lint", "kind": "check", "command": "ruff check .", "skip": null, "may_fail": true}
                ]
            },
            "ran": [
                {"step": 0, "ok": true, "code": 0, "secs": 3.21, "timed_out": false, "failing_tests": [], "summary": null},
                {"step": 2, "ok": false, "code": 1, "secs": 0.4, "timed_out": false, "failing_tests": [], "summary": "x"}
            ],
            "ok": true, "secs": 3.7, "wrote": []
        });
        from_outcome(&out, Path::new("."), &"c".repeat(40), &"t".repeat(40), "2026-12-18T12:00:00Z", None)
    }

    #[test]
    fn the_policy_decides_where_skips_happen() {
        assert!(policy_allows(None, "main").is_ok());
        let p = "full_suite: [\"release/*\"]\n";
        assert!(policy_allows(Some(p), "main").is_ok());
        assert!(policy_allows(Some(p), "release/1.2").unwrap_err().contains("full suite"));
        let p = "verified_skips: [main]\nfull_suite: [stable]\n";
        assert!(policy_allows(Some(p), "main").is_ok());
        assert!(policy_allows(Some(p), "develop").unwrap_err().contains("only pull requests into main"));
        assert!(policy_allows(Some(p), "stable").is_err());
        // A typo skips nothing rather than everything.
        assert!(policy_allows(Some("verified_skip: [main]\n"), "main").unwrap_err().contains("doesn't parse"));
    }

    #[test]
    fn ci_skips_only_jobs_the_record_covers() {
        let m = |pairs: &[(&str, &str)]| {
            pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>()
        };
        let out = serde_json::json!({
            "plan": {
                "base_sha": null, "changed": ["a.py"], "selection": "1 of 2 test files", "workflows": ["ci.yml"],
                "jobs_left_out": [["windows (3.12)", "runs on Windows"]],
                "steps": [
                    {"workflow": "ci.yml", "job": "test (3.12)", "job_id": "test", "matrix": {"py": "3.12"}, "name": "Setup", "kind": "setup", "command": null, "skip": "runs the action actions/setup-python@v5", "may_fail": false},
                    {"workflow": "ci.yml", "job": "test (3.12)", "job_id": "test", "matrix": {"py": "3.12"}, "name": "Tests", "kind": "test", "command": "pytest", "skip": null, "may_fail": false},
                    {"workflow": "ci.yml", "job": "lint", "job_id": "lint", "name": "Lint", "kind": "check", "command": "ruff check .", "skip": null, "may_fail": false},
                    {"workflow": "ci.yml", "job": "e2e", "job_id": "e2e", "name": "E2E", "kind": "test", "command": "pytest e2e", "skip": "needs a secret (${{ secrets.X }})", "may_fail": false},
                    {"workflow": "ci.yml", "job": "docs", "job_id": "docs", "name": "Lint again", "kind": "check", "command": "ruff check .", "skip": "the same as in lint", "may_fail": false},
                    {"workflow": "ci.yml", "job": "unit", "job_id": "unit", "name": "Unit", "kind": "test", "command": "pytest unit", "skip": "passed in the verified abc123abc123, and nothing it tests changed since", "may_fail": false}
                ]
            },
            "ran": [
                {"step": 1, "ok": true, "code": 0, "secs": 1.0, "timed_out": false, "failing_tests": []},
                {"step": 2, "ok": false, "code": 1, "secs": 0.2, "timed_out": false, "failing_tests": []}
            ],
            "ok": false, "secs": 1.2, "wrote": []
        });
        let r = from_outcome(
            &out,
            Path::new("/nonexistent"),
            &"a".repeat(40),
            &"b".repeat(40),
            "2026-12-18T10:00:00Z",
            None,
        );
        // The CI copy of the matrix that ran, with setup left out: covered.
        assert!(covers(&r, "ci.yml", "test", &m(&[("py", "3.12")])).is_ok());
        // Another copy of the matrix, another workflow: not.
        assert!(covers(&r, "ci.yml", "test", &m(&[("py", "3.11")])).unwrap_err().contains("copy of the job's matrix"));
        assert!(covers(&r, "other.yml", "lint", &m(&[])).is_err());
        // A failed step, a step that needs a secret, a job left out.
        assert!(covers(&r, "ci.yml", "lint", &m(&[])).unwrap_err().contains("failed"));
        assert!(covers(&r, "ci.yml", "e2e", &m(&[])).unwrap_err().contains("needs a secret"));
        assert!(covers(&r, "ci.yml", "windows", &m(&[])).unwrap_err().contains("runs on Windows"));
        // The same command ran in another job and failed there: not covered.
        assert!(covers(&r, "ci.yml", "docs", &m(&[])).is_err());
        // Carried over from an earlier verified commit: covered.
        assert!(covers(&r, "ci.yml", "unit", &m(&[])).unwrap().contains("carried over"));
        // Matrix values from CI's toJSON(matrix), numbers included.
        assert_eq!(
            strmap(&serde_json::json!({"py": 3.12, "os": {"name": "u"}})),
            m(&[("py", "3.12"), ("os.name", "u")])
        );
        assert!(strmap(&serde_json::Value::Null).is_empty());
    }

    #[test]
    fn records_are_signed_and_edits_are_caught() {
        let r0 = record();
        assert_eq!(r0.steps.len(), 2);
        assert_eq!(r0.steps[0].command, "pytest tests/test_a.py");
        assert!(r0.steps[1].may_fail && !r0.steps[1].ok);
        assert_eq!(r0.not_run.get("runs an action"), Some(&1));
        assert_eq!(r0.changed, 1);
        let me = crate::hub::team::Identity::for_test(9);
        let mut r = r0.clone();
        sign(&mut r, &me);
        assert!(valid(&r));
        let mut forged = r.clone();
        forged.ok = false;
        assert!(!valid(&forged));
        let mut forged = r.clone();
        forged.steps[0].secs = 1.0;
        assert!(!valid(&forged));
        // A record re-signed by another key names that key.
        let other = crate::hub::team::Identity::for_test(3);
        let mut theirs = r.clone();
        sign(&mut theirs, &other);
        assert!(valid(&theirs) && theirs.machine.hub != r.machine.hub);
        // Stored and read back, it still checks out.
        let back: Record = serde_json::from_slice(&serde_json::to_vec_pretty(&r).unwrap()).unwrap();
        assert!(valid(&back));
        assert!(headline(&r).starts_with("2 steps passed in 3.7 s on "));
        assert!(status_description(&r).chars().count() <= 140);
        let text = render(&r, true, "this hub");
        assert!(text.contains("verified") && text.contains("fail (allowed)") && text.contains("runs an action (1)"));
    }
}
