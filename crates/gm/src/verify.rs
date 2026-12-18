//! `gm verify`: run what CI would run for this change, here, before the push.
//!
//! It reads the repository's GitHub Actions workflows and keeps the jobs a pull request with this
//! change would start: workflows that run on pull requests, or on pushes to any branch, whose
//! path filters the change matches. Their steps run in this worktree, job after job. Lint and type
//! checks run as CI writes them. Test steps are narrowed to the tests the change reaches, as
//! `gm test --affected` finds them. Setup (installs, caches, checkouts, toolchains) and steps that
//! need CI itself (secrets, uploads, other jobs' outputs) are left out, each with its reason. A
//! matrix runs on the values that suit this machine: one OS and one version of each toolchain,
//! and every value of the other axes (features, shards, packages).

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use serde::Serialize;
use serde_yaml_ng::{Mapping, Value as Y};

type Vars = BTreeMap<String, String>;

/// Matrix combinations of one job, at most, before copies of one command are merged.
const MAX_COMBOS: usize = 24;

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub workflow: String,
    pub job: String,
    /// The job's key in the workflow (`github.job` in CI).
    pub job_id: String,
    /// The matrix values this copy of the job runs with.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub matrix: Vars,
    pub name: String,
    /// check, test, build or run. setup and ci steps don't run here.
    pub kind: &'static str,
    pub command: Option<String>,
    /// Where it runs, relative to the repository; empty for its root.
    pub dir: String,
    /// Why it doesn't run here.
    pub skip: Option<String>,
    /// How a test step was narrowed, or why it wasn't.
    pub note: Option<String>,
    /// `continue-on-error`: its failure doesn't fail the job.
    pub may_fail: bool,
    #[serde(skip)]
    env: Vars,
    #[serde(skip)]
    shell: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Plan {
    pub base: Option<String>,
    pub base_sha: Option<String>,
    pub changed: Vec<String>,
    /// Workflows a pull request with this change starts.
    pub workflows: Vec<String>,
    /// The others, and why not.
    pub not_started: Vec<(String, String)>,
    /// Jobs left out, and why.
    pub jobs_left_out: Vec<(String, String)>,
    pub jobs: usize,
    pub steps: Vec<Step>,
    /// The tests the change reaches, e.g. "4 of 210 test files".
    pub selection: String,
    /// The verified commit test steps build on (`--since`): those that passed there run only
    /// the tests the diff since reaches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// Test steps that passed in that commit's result and that nothing since reaches.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub carried: Vec<String>,
}

/// How a test step carried over from a verified result is marked (its skip reason starts so).
const CARRIED: &str = "passed in the verified";

/// A step's identity across runs: workflow, job and step name.
pub fn step_key(workflow: &str, job: &str, name: &str) -> String {
    format!("{workflow} · {job} · {name}")
}

/// A verified result to build on: its commit, and the test steps that passed in it.
#[derive(Debug, Default, Clone)]
pub struct Since {
    pub commit: String,
    pub passed: BTreeSet<String>,
}

#[derive(Debug, Default, Clone)]
pub struct Options {
    pub base: Option<String>,
    /// Run test steps as written.
    pub all: bool,
    /// Also run install steps.
    pub setup: bool,
    /// Only these kinds.
    pub only: Vec<String>,
    /// Only jobs whose name contains this.
    pub job: Option<String>,
    /// Build on this verified result.
    pub since: Option<Since>,
}

/// The tests to narrow to.
struct Sel {
    all: bool,
    full: Option<String>,
    /// Test files and directories (ending in `/`), repository-relative.
    files: Vec<String>,
    total: usize,
    crates: Vec<String>,
    /// No test is reached, and nothing changed outside what the index reads.
    nothing: bool,
}

struct Cx<'a> {
    root: &'a Path,
    file: String,
    sel: &'a Sel,
    /// The selection since a verified commit, for test steps that passed there.
    inc: Option<&'a Sel>,
    opts: &'a Options,
    changed: &'a [String],
    /// Paths the workflow's jobs upload for other jobs (`upload-artifact`, `…/save`).
    uploaded: Vec<String>,
}

// ---- expressions ----

static EXPR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$\{\{\s*(.*?)\s*\}\}").unwrap());

fn runner_os() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(windows) {
        "Windows"
    } else {
        "Linux"
    }
}

fn scalar(v: &Y) -> Option<String> {
    match v {
        Y::String(s) => Some(s.clone()),
        Y::Number(n) => Some(n.to_string()),
        Y::Bool(b) => Some(b.to_string()),
        Y::Null => Some(String::new()),
        _ => None,
    }
}

/// What the expressions gittem can answer here refer to.
struct Ctx<'a> {
    matrix: &'a Vars,
    env: &'a Vars,
    inputs: &'a Vars,
    root: &'a Path,
}

// GitHub's expression language, as far as it can be answered on this machine. The run is a
// push to an open pull request from a fork, with no labels: CI's secrets aren't here, and steps
// that need them shouldn't run. Jobs a job needs passed. What can't be known here is Unknown,
// and so is everything computed from it, except where `&&`, `||` or a comparison settles it.

#[derive(Clone, Debug, PartialEq)]
enum V {
    S(String),
    B(bool),
    N(f64),
    Null,
    Arr(Vec<V>),
    Unknown,
}

impl V {
    fn truthy(&self) -> Option<bool> {
        match self {
            V::S(s) => Some(!s.is_empty()),
            V::B(b) => Some(*b),
            V::N(n) => Some(*n != 0.0),
            V::Null => Some(false),
            V::Arr(_) => Some(true),
            V::Unknown => None,
        }
    }

    fn text(&self) -> Option<String> {
        match self {
            V::S(s) => Some(s.clone()),
            V::B(b) => Some(b.to_string()),
            V::N(n) => Some(if n.fract() == 0.0 { format!("{}", *n as i64) } else { n.to_string() }),
            V::Null => Some(String::new()),
            V::Arr(a) => Some(format!("[{}]", a.iter().filter_map(V::text).collect::<Vec<_>>().join(","))),
            V::Unknown => None,
        }
    }

    /// `==`: strings compare without case; a number with what parses as one.
    fn eq(&self, o: &V) -> Option<bool> {
        match (self, o) {
            (V::Unknown, _) | (_, V::Unknown) => None,
            (V::N(a), b) | (b, V::N(a)) => Some(b.text().and_then(|t| t.parse::<f64>().ok()) == Some(*a)),
            (V::Null, V::Null) => Some(true),
            (V::Null, x) | (x, V::Null) => Some(x.truthy() == Some(false) && !matches!(x, V::B(_))),
            (a, b) => Some(a.text()?.to_lowercase() == b.text()?.to_lowercase()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Id(String),
    Str(String),
    Num(f64),
    Op(&'static str),
}

fn tokens(e: &str) -> Option<Vec<Tok>> {
    let cs: Vec<char> = e.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '\'' {
            let mut s = String::new();
            i += 1;
            loop {
                match cs.get(i) {
                    None => return None,
                    Some('\'') if cs.get(i + 1) == Some(&'\'') => {
                        s.push('\'');
                        i += 2;
                    }
                    Some('\'') => {
                        i += 1;
                        break;
                    }
                    Some(ch) => {
                        s.push(*ch);
                        i += 1;
                    }
                }
            }
            out.push(Tok::Str(s));
        } else if c.is_ascii_digit() || (c == '-' && cs.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let st = i;
            i += 1;
            while i < cs.len() && (cs[i].is_ascii_alphanumeric() || cs[i] == '.') {
                i += 1;
            }
            out.push(Tok::Num(cs[st..i].iter().collect::<String>().parse().ok()?));
        } else if c.is_alphabetic() || c == '_' {
            let mut id = String::new();
            while i < cs.len() {
                let ch = cs[i];
                if ch.is_alphanumeric() || "_-.*".contains(ch) {
                    id.push(ch);
                    i += 1;
                } else if ch == '[' {
                    // `matrix['python-version']`, `needs.*.result`
                    let close = cs[i..].iter().position(|x| *x == ']')? + i;
                    let inner: String = cs[i + 1..close].iter().collect();
                    id.push('.');
                    id.push_str(inner.trim().trim_matches('\''));
                    i = close + 1;
                } else {
                    break;
                }
            }
            out.push(Tok::Id(id));
        } else {
            let two: String = cs[i..(i + 2).min(cs.len())].iter().collect();
            let op = ["==", "!=", "<=", ">=", "&&", "||"].into_iter().find(|o| *o == two);
            match op {
                Some(o) => {
                    out.push(Tok::Op(o));
                    i += 2;
                }
                None => {
                    out.push(Tok::Op(match c {
                        '!' => "!",
                        '<' => "<",
                        '>' => ">",
                        '(' => "(",
                        ')' => ")",
                        ',' => ",",
                        _ => return None,
                    }));
                    i += 1;
                }
            }
        }
    }
    Some(out)
}

/// `owner/name` of the repository's GitHub remote: `upstream`, else `origin`.
fn repo_slug(root: &Path) -> Option<String> {
    static SLUGS: LazyLock<Mutex<BTreeMap<PathBuf, Option<String>>>> = LazyLock::new(Default::default);
    if let Some(s) = SLUGS.lock().ok().and_then(|m| m.get(root).cloned()) {
        return s;
    }
    let slug = ["upstream", "origin"].iter().find_map(|r| {
        let o = Command::new(crate::sysdetect::git())
            .arg("-C")
            .arg(root)
            .args(["remote", "get-url", r])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let url = String::from_utf8_lossy(&o.stdout).trim().trim_end_matches(".git").to_string();
        let rest = url.split("github.com").nth(1)?.trim_start_matches([':', '/']).to_string();
        (rest.matches('/').count() == 1).then_some(rest)
    });
    if let Ok(mut m) = SLUGS.lock() {
        m.insert(root.to_path_buf(), slug.clone());
    }
    slug
}

/// What a context path is here.
fn lookup(id: &str, c: &Ctx) -> V {
    let (head, rest) = id.split_once('.').unwrap_or((id, ""));
    let s = |x: &str| V::S(x.to_string());
    match head {
        "true" if rest.is_empty() => V::B(true),
        "false" if rest.is_empty() => V::B(false),
        "null" if rest.is_empty() => V::Null,
        // A key this combination doesn't have is null.
        "matrix" => c.matrix.get(rest).map(|v| s(v)).unwrap_or(V::Null),
        "inputs" => c.inputs.get(rest).map(|v| s(v)).unwrap_or(V::Null),
        // A step may still set it through $GITHUB_ENV.
        "env" => c.env.get(rest).map(|v| s(v)).unwrap_or(V::Unknown),
        "runner" => match rest {
            "os" => s(runner_os()),
            "arch" => s(if cfg!(target_arch = "aarch64") { "ARM64" } else { "X64" }),
            "temp" | "tool_cache" => s(&std::env::temp_dir().to_string_lossy()),
            _ => V::Unknown,
        },
        "needs" if rest == "*.result" => V::Arr(vec![s("success")]),
        "needs" if rest.ends_with(".result") => s("success"),
        "steps" if rest.ends_with(".outcome") || rest.ends_with(".conclusion") => s("success"),
        "job" if rest == "status" => s("success"),
        "github" => {
            let slug = repo_slug(c.root);
            match rest {
                "event_name" => s("pull_request"),
                "ref" => s("refs/pull/1/merge"),
                "ref_type" => s("branch"),
                "workspace" => s(&c.root.to_string_lossy()),
                "repository" => slug.map(|x| s(&x)).unwrap_or(V::Unknown),
                "repository_owner" => slug.and_then(|x| x.split('/').next().map(s)).unwrap_or(V::Unknown),
                "event.action" => s("synchronize"),
                "event.pull_request.draft" => V::B(false),
                "event.pull_request.head.repo.fork" => V::B(true),
                "event.pull_request.head.repo.full_name" => s("a-fork/of-this"),
                "actor" | "triggering_actor" | "event.pull_request.user.login" | "event.sender.login" => {
                    s("a-contributor")
                }
                r if r.ends_with("labels.*.name") || r.ends_with("labels") => V::Arr(Vec::new()),
                _ => V::Unknown,
            }
        }
        _ => V::Unknown,
    }
}

struct Parser<'a, 'c> {
    t: Vec<Tok>,
    i: usize,
    c: &'a Ctx<'c>,
}

impl Parser<'_, '_> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }

    fn op(&mut self, o: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Op(x)) if *x == o) {
            self.i += 1;
            return true;
        }
        false
    }

    fn or(&mut self) -> Option<V> {
        let mut a = self.and()?;
        while self.op("||") {
            let b = self.and()?;
            a = match a.truthy() {
                Some(true) => a,
                Some(false) => b,
                None if b.truthy() == Some(true) => V::B(true),
                None => V::Unknown,
            };
        }
        Some(a)
    }

    fn and(&mut self) -> Option<V> {
        let mut a = self.cmp()?;
        while self.op("&&") {
            let b = self.cmp()?;
            a = match a.truthy() {
                Some(false) => a,
                Some(true) => b,
                None if b.truthy() == Some(false) => V::B(false),
                None => V::Unknown,
            };
        }
        Some(a)
    }

    fn cmp(&mut self) -> Option<V> {
        let a = self.unary()?;
        for o in ["==", "!=", "<=", ">=", "<", ">"] {
            if self.op(o) {
                let b = self.unary()?;
                return Some(match o {
                    "==" => a.eq(&b).map(V::B).unwrap_or(V::Unknown),
                    "!=" => a.eq(&b).map(|x| V::B(!x)).unwrap_or(V::Unknown),
                    _ => {
                        let n = |v: &V| v.text().and_then(|t| t.parse::<f64>().ok());
                        match (n(&a), n(&b)) {
                            (Some(x), Some(y)) => V::B(match o {
                                "<" => x < y,
                                ">" => x > y,
                                "<=" => x <= y,
                                _ => x >= y,
                            }),
                            _ => V::Unknown,
                        }
                    }
                });
            }
        }
        Some(a)
    }

    fn unary(&mut self) -> Option<V> {
        if self.op("!") {
            let v = self.unary()?;
            return Some(v.truthy().map(|b| V::B(!b)).unwrap_or(V::Unknown));
        }
        self.primary()
    }

    fn primary(&mut self) -> Option<V> {
        let t = self.t.get(self.i)?.clone();
        self.i += 1;
        match t {
            Tok::Str(s) => Some(V::S(s)),
            Tok::Num(n) => Some(V::N(n)),
            Tok::Op("(") => {
                let v = self.or()?;
                self.op(")").then_some(v)
            }
            Tok::Id(id) if self.op("(") => {
                let mut args = Vec::new();
                if !self.op(")") {
                    loop {
                        args.push(self.or()?);
                        if self.op(")") {
                            break;
                        }
                        if !self.op(",") {
                            return None;
                        }
                    }
                }
                Some(call(&id, &args))
            }
            Tok::Id(id) => Some(lookup(&id, self.c)),
            _ => None,
        }
    }
}

fn call(f: &str, a: &[V]) -> V {
    let str_of = |v: &V| v.text().map(|t| t.to_lowercase());
    match f.to_lowercase().as_str() {
        "always" | "success" => V::B(true),
        "failure" | "cancelled" => V::B(false),
        "contains" => match (a.first(), a.get(1)) {
            (Some(V::Arr(xs)), Some(n)) => {
                let r: Vec<Option<bool>> = xs.iter().map(|x| x.eq(n)).collect();
                if r.contains(&Some(true)) {
                    V::B(true)
                } else if r.contains(&None) || matches!(n, V::Unknown) {
                    V::Unknown
                } else {
                    V::B(false)
                }
            }
            (Some(h), Some(n)) => match (str_of(h), str_of(n)) {
                (Some(h), Some(n)) => V::B(h.contains(&n)),
                _ => V::Unknown,
            },
            _ => V::Unknown,
        },
        "startswith" | "endswith" => match (a.first().and_then(str_of), a.get(1).and_then(str_of)) {
            (Some(h), Some(n)) => {
                V::B(if f.eq_ignore_ascii_case("startswith") { h.starts_with(&n) } else { h.ends_with(&n) })
            }
            _ => V::Unknown,
        },
        "format" => {
            let Some(mut fmt) = a.first().and_then(V::text) else { return V::Unknown };
            for (i, x) in a.iter().enumerate().skip(1) {
                let Some(t) = x.text() else { return V::Unknown };
                fmt = fmt.replace(&format!("{{{}}}", i - 1), &t);
            }
            V::S(fmt)
        }
        _ => V::Unknown,
    }
}

/// An expression's value here; Unknown when it can't be answered outside CI.
fn evaluate(e: &str, c: &Ctx) -> V {
    let Some(t) = tokens(e) else { return V::Unknown };
    let mut p = Parser { t, i: 0, c };
    match p.or() {
        Some(v) if p.i == p.t.len() => v,
        _ => V::Unknown,
    }
}

/// One expression's value as text, when it can be known outside CI.
fn eval(e: &str, c: &Ctx) -> Option<String> {
    evaluate(e, c).text()
}

/// `s` with its `${{ … }}` filled in; Err with the first that can't be known here.
fn subst(s: &str, c: &Ctx) -> Result<String, String> {
    let mut err = None;
    let out = EXPR.replace_all(s, |m: &regex::Captures| match eval(&m[1], c) {
        Some(v) => v,
        None => {
            err.get_or_insert_with(|| m[1].to_string());
            String::new()
        }
    });
    match err {
        Some(e) => Err(e),
        None => Ok(out.into_owned()),
    }
}

/// Why an `if:` keeps this out of a pull request's run here, when it does.
fn condition(cond: &Y, c: &Ctx) -> Option<String> {
    let raw = scalar(cond)?;
    let e = raw.trim();
    let e = e.strip_prefix("${{").and_then(|x| x.strip_suffix("}}")).unwrap_or(e).trim().replace('"', "'");
    let short: String = e.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
    match evaluate(&e, c).truthy() {
        Some(true) => None,
        Some(false) if e.contains("failure()") || e.contains("cancelled()") => Some("runs only after a failure".into()),
        Some(false) if e.contains("labels") => Some(format!("runs only with a label ({short})")),
        Some(false) if e.contains("refs/tags") => Some(format!("runs only on tags ({short})")),
        Some(false) => Some(format!("its condition is false here ({short})")),
        // Can't tell here: it runs, unless it's about secrets, which aren't here.
        None if e.contains("secrets.") => Some(format!("needs CI's secrets ({short})")),
        None => None,
    }
}

// ---- triggers ----

fn glob(p: &str) -> Option<globset::GlobMatcher> {
    globset::GlobBuilder::new(p).literal_separator(true).build().ok().map(|g| g.compile_matcher())
}

/// Whether `file` passes a list of patterns, `!` excluding: the last matching pattern decides.
fn matches(patterns: &[String], file: &str) -> bool {
    let mut hit = false;
    for p in patterns {
        let (neg, p) = match p.strip_prefix('!') {
            Some(p) => (true, p),
            None => (false, p.as_str()),
        };
        if glob(p).is_some_and(|g| g.is_match(file)) {
            hit = !neg;
        }
    }
    hit
}

fn strings(v: Option<&Y>) -> Option<Vec<String>> {
    match v? {
        Y::Sequence(s) => Some(s.iter().filter_map(scalar).collect()),
        x => scalar(x).map(|s| vec![s]),
    }
}

/// Ok when a pull request with these changed files starts the workflow; Err with why not.
/// Whether a branch filter (`branches` / `branches-ignore`) lets `branch` through.
fn branch_ok(c: Option<&Y>, branch: &str) -> bool {
    let pat = |p: &str| {
        globset::GlobBuilder::new(p)
            .literal_separator(true)
            .build()
            .ok()
            .is_some_and(|g| g.compile_matcher().is_match(branch))
    };
    if let Some(b) = strings(c.and_then(|c| c.get("branches"))) {
        return matches_with(&b, branch, pat);
    }
    if let Some(b) = strings(c.and_then(|c| c.get("branches-ignore"))) {
        return !b.iter().any(|p| pat(p));
    }
    true
}

fn matches_with(patterns: &[String], s: &str, pat: impl Fn(&str) -> bool) -> bool {
    let mut hit = false;
    for p in patterns {
        match p.strip_prefix('!') {
            Some(p) if pat(p) => hit = false,
            None if pat(p) => hit = true,
            _ => {}
        }
    }
    let _ = s;
    hit
}

/// Ok when a pull request from `branch` into `base` with these changed files starts the
/// workflow; Err with why not.
fn started(on: Option<&Y>, changed: &[String], branch: &str, base: &str) -> Result<(), String> {
    let Some(on) = on else { return Err("it has no `on:`".into()) };
    let names: Vec<String> = match on {
        Y::Mapping(m) => m.keys().filter_map(scalar).collect(),
        x => strings(Some(x)).unwrap_or_default(),
    };
    let cfg = |k: &str| on.as_mapping().and_then(|m| m.get(k));
    let paths = |c: Option<&Y>| -> Result<(), String> {
        if let Some(p) = strings(c.and_then(|c| c.get("paths")))
            && !changed.iter().any(|f| matches(&p, f))
        {
            return Err(format!("no changed file is in its paths ({})", p.join(", ")));
        }
        if let Some(p) = strings(c.and_then(|c| c.get("paths-ignore")))
            && changed.iter().all(|f| p.iter().any(|x| glob(x).is_some_and(|g| g.is_match(f))))
        {
            return Err(format!("every changed file is in its paths-ignore ({})", p.join(", ")));
        }
        Ok(())
    };
    let mut why = None;
    for k in ["pull_request", "pull_request_target"] {
        if names.iter().any(|n| n == k) {
            let c = cfg(k);
            // By default a pull request's run starts when it's opened, pushed to or reopened.
            if let Some(t) = strings(c.and_then(|c| c.get("types")))
                && !t.iter().any(|x| matches!(x.as_str(), "opened" | "synchronize" | "reopened"))
            {
                why = Some(format!("runs when a pull request is {}", t.join(", ")));
                continue;
            }
            if !branch_ok(c, base) {
                why = Some(format!("runs on pull requests into other branches than {base}"));
                continue;
            }
            return paths(c);
        }
    }
    if names.iter().any(|n| n == "push") {
        let c = cfg("push");
        let tags_only = c.is_some_and(|c| {
            c.get("tags").is_some() && c.get("branches").is_none() && c.get("branches-ignore").is_none()
        });
        if tags_only {
            return Err("runs on tags".into());
        }
        if !branch_ok(c, branch) {
            return Err(format!(
                "runs on pushes to {}",
                strings(c.and_then(|c| c.get("branches"))).unwrap_or_default().join(", ")
            ));
        }
        return paths(c);
    }
    if let Some(w) = why {
        return Err(w);
    }
    Err(format!(
        "runs on {}",
        if names.is_empty() { "nothing a pull request starts".to_string() } else { names.join(", ") }
    ))
}

// ---- matrix ----

fn os_like(v: &str) -> bool {
    let v = v.to_lowercase();
    ["ubuntu", "macos", "windows", "linux", "darwin"].iter().any(|o| v.contains(o))
}

fn os_here(v: &str) -> bool {
    let v = v.to_lowercase();
    match runner_os() {
        "macOS" => v.contains("macos") || v.contains("darwin"),
        "Windows" => v.contains("windows"),
        _ => v.contains("ubuntu") || v.contains("linux"),
    }
}

fn version(v: &str) -> Option<Vec<u64>> {
    let v = v.trim_start_matches(['v', 'V']);
    let parts: Vec<u64> = v.split(['.', '-']).map_while(|p| p.parse().ok()).collect();
    (!parts.is_empty()).then_some(parts)
}

/// Axes where one value is enough: the OS and toolchain versions change the machine, not the
/// commands.
fn pick_one(key: &str, vals: &[Vars]) -> bool {
    let words: Vec<String> = key.to_lowercase().split(['-', '_', '.']).map(str::to_string).collect();
    let named = words.iter().any(|w| {
        [
            "os",
            "python",
            "py",
            "node",
            "go",
            "golang",
            "rust",
            "toolchain",
            "version",
            "versions",
            "runner",
            "platform",
            "java",
            "jdk",
            "ruby",
            "php",
            "dotnet",
            "arch",
            "image",
            "container",
            "ver",
            "msrv",
            "deno",
            "bun",
            "zig",
            "elixir",
            "otp",
            "erlang",
        ]
        .contains(&w.as_str())
    });
    let first = |v: &Vars| v.values().next().cloned().unwrap_or_default();
    named
        || vals.iter().all(|v| {
            let s = first(v);
            os_like(&s) || version(&s).is_some() || ["stable", "beta", "nightly", "latest", "lts"].contains(&s.as_str())
        })
}

/// The value of a pick-one axis to run: this machine's OS; the newest version; `stable`.
fn best(vals: &[Vars]) -> Vars {
    let first = |v: &Vars| v.values().next().cloned().unwrap_or_default();
    if let Some(v) = vals.iter().find(|v| os_here(&first(v))) {
        return v.clone();
    }
    if vals.iter().any(|v| os_like(&first(v)))
        && let Some(v) = vals.iter().find(|v| {
            let s = first(v).to_lowercase();
            s.contains("ubuntu") || s.contains("linux")
        })
    {
        return v.clone();
    }
    if let Some(v) = vals.iter().find(|v| first(v) == "stable") {
        return v.clone();
    }
    if let Some(v) = vals.iter().filter(|v| version(&first(v)).is_some()).max_by_key(|v| version(&first(v))) {
        return v.clone();
    }
    vals[0].clone()
}

/// A matrix value as `key` → value, objects as `key.field`.
fn flatten(key: &str, v: &Y, out: &mut Vars) {
    match v {
        Y::Mapping(m) => {
            for (k, x) in m {
                if let Some(k) = scalar(k) {
                    flatten(&if key.is_empty() { k } else { format!("{key}.{k}") }, x, out);
                }
            }
        }
        Y::Sequence(s) => {
            out.insert(
                key.to_string(),
                serde_json::to_string(&s.iter().filter_map(scalar).collect::<Vec<_>>()).unwrap_or_default(),
            );
        }
        x => {
            if let Some(s) = scalar(x) {
                out.insert(key.to_string(), s);
            }
        }
    }
}

fn one(key: &str, v: &Y) -> Vars {
    let mut out = Vars::new();
    flatten(key, v, &mut out);
    out
}

/// The matrix combinations to run here.
fn combos(m: &Y) -> Result<Vec<Vars>, String> {
    if let Some(s) = m.as_str() {
        return Err(format!("its matrix is computed in CI ({})", s.trim()));
    }
    let Some(map) = m.as_mapping() else { return Ok(vec![Vars::new()]) };
    let mut axes: Vec<(String, Vec<Vars>)> = Vec::new();
    for (k, v) in map {
        let k = scalar(k).unwrap_or_default();
        if k == "include" || k == "exclude" {
            continue;
        }
        match v {
            Y::Sequence(s) => axes.push((k.clone(), s.iter().map(|x| one(&k, x)).collect())),
            Y::String(s) if s.contains("${{") => return Err(format!("its matrix is computed in CI ({k})")),
            x => axes.push((k.clone(), vec![one(&k, x)])),
        }
    }
    let one_keys: BTreeSet<String> = axes.iter().filter(|(k, v)| pick_one(k, v)).map(|(k, _)| k.clone()).collect();
    let mut out: Vec<Vars> = vec![Vars::new()];
    for (k, vals) in &axes {
        if vals.is_empty() {
            continue;
        }
        let chosen: Vec<Vars> = if one_keys.contains(k) { vec![best(vals)] } else { vals.clone() };
        out = out
            .iter()
            .flat_map(|c| {
                chosen
                    .iter()
                    .map(move |v| c.iter().chain(v.iter()).map(|(a, b)| (a.clone(), b.clone())).collect::<Vars>())
            })
            .collect();
    }
    if let Some(ex) = map.get("exclude").and_then(Y::as_sequence) {
        let ex: Vec<Vars> = ex.iter().map(|e| one("", e)).collect();
        out.retain(|c| !ex.iter().any(|e| !e.is_empty() && e.iter().all(|(k, v)| c.get(k) == Some(v))));
    }
    let base_keys: BTreeSet<String> = out.first().map(|c| c.keys().cloned().collect()).unwrap_or_default();
    if let Some(inc) = map.get("include").and_then(Y::as_sequence) {
        let mut extra = Vec::new();
        for e in inc.iter().map(|e| one("", e)) {
            // Added to each combination it doesn't change; else a combination of its own.
            let mut added = false;
            if !base_keys.is_empty() {
                for c in out.iter_mut() {
                    if e.iter().all(|(k, v)| !base_keys.contains(k) || c.get(k) == Some(v)) {
                        for (k, v) in &e {
                            c.entry(k.clone()).or_insert_with(|| v.clone());
                        }
                        added = true;
                    }
                }
            }
            if !added {
                extra.push(e);
            }
        }
        if base_keys.is_empty() {
            out.clear();
        }
        out.extend(extra);
    }
    if out.is_empty() {
        return Ok(vec![Vars::new()]);
    }
    // Combinations for an OS this machine can't stand in for: Windows away from Windows, macOS
    // on Linux. Copies for other OSes merge later, by command.
    out.retain(|c| {
        !c.values().any(|v| {
            let v = v.to_lowercase();
            (v.contains("windows") && runner_os() != "Windows") || (v.contains("macos") && runner_os() == "Linux")
        })
    });
    if out.is_empty() {
        return Err("every combination runs on another OS".into());
    }
    // Combinations that differ only in versions: the newest.
    let pick = |k: &str| -> bool {
        one_keys.contains(k)
            || one_keys.iter().any(|o| k.starts_with(&format!("{o}.")))
            || k.split(['-', '_', '.']).any(|w| {
                ["os", "python", "node", "go", "rust", "toolchain", "version", "runner", "platform"]
                    .contains(&w.to_lowercase().as_str())
            })
    };
    let mut groups: BTreeMap<Vec<(String, String)>, Vars> = BTreeMap::new();
    let mut order = Vec::new();
    for c in out {
        let key: Vec<(String, String)> =
            c.iter().filter(|(k, _)| !pick(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        let rank = |c: &Vars| -> (bool, Vec<Vec<u64>>) {
            (
                c.values().any(|v| os_here(v)),
                c.iter().filter(|(k, _)| pick(k)).map(|(_, v)| version(v).unwrap_or_default()).collect(),
            )
        };
        match groups.get(&key) {
            Some(prev) if rank(prev) >= rank(&c) => {}
            _ => {
                if !groups.contains_key(&key) {
                    order.push(key.clone());
                }
                groups.insert(key, c);
            }
        }
    }
    Ok(order.into_iter().filter_map(|k| groups.remove(&k)).take(MAX_COMBOS).collect())
}

// ---- steps ----

static INSTALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(sudo\s+(-E\s+)?)?((apt(-get)?|brew|choco|yum|dnf|apk|snap|port|winget|pacman|zypper)\b|(python[0-9.]*\s+-m\s+)?pip[0-9.]*\s+install\b|uv\s+(pip\s+install|sync|venv|tool\s+install|python\s+install)\b|(pipx|poetry|pdm|hatch|rye|pipenv)\s+(install|sync|env\s+create)\b|(npm|pnpm|yarn|bun)\s+(ci|install|i|add)\b|yarn\s*$|(npm|pnpm)\s+(fetch|rebuild)\b|corepack\b|(npx|pnpm|yarn|bunx)\s+(exec\s+)?playwright\s+install|rustup\b|cargo\s+(install|binstall|fetch)\b|go\s+(install|get|mod\s+(download|tidy))\b|(gem|bundle)\s+install\b|bundle\s*$|(conda|mamba|micromamba)\s|(curl|wget)\s|nvm\s|choco\s|Install-|dotnet\s+(restore|tool\s+install)\b|composer\s+install\b|(pnpm|npm)\s+(env|runtime)\s+(use|set|add)\b|(nvm|fnm|volta|asdf|mise|pyenv|rbenv|goenv|sdk|jabba)\s+(use|install|global|local|pin|set|default)\b|corepack\s+(enable|prepare|use)\b|\S+\s+(-g|--global)\s*$|npm\s+(i|install)\s+(-g|--global)\b)",
    )
    .unwrap()
});
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(echo|printf|export|cd|pushd|popd|mkdir|ls|cat|which|type|env|set|unset|ulimit|sleep|df|du|free|nproc|uname|date|pwd|true|git\s+(config|fetch|submodule|log|status|--version)|[A-Za-z_][A-Za-z0-9_]*=\S*$|\S+\s+(--version|-V|version)$)\b").unwrap()
});
static CHECK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(ruff|flake8|pylint|mypy|dmypy|pyright|basedpyright|black|isort|bandit|codespell|typos|yamllint|shellcheck|hadolint|actionlint|markdownlint|eslint|prettier|biome|oxlint|stylelint|tsc|vue-tsc|svelte-check|clippy|rustfmt|gofmt|goimports|golangci-lint|staticcheck|govulncheck|pre-commit|prek|lint|lint:\S+|typecheck|type-check|check-types|fmt|format|vet|deny|machete|taplo|zizmor|ty\s+check)\b").unwrap()
});
static BUILD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(cargo\s+(build|check|doc|hack)|go\s+build|make|cmake|ninja|bazel|meson|npm\s+run\s+build|pnpm\s+(run\s+)?build|yarn\s+(run\s+)?build|bun\s+run\s+build|vite\s+build|python[0-9.]*\s+-m\s+build|mvn|gradle|\./gradlew|dotnet\s+build|maturin|tsc\s+(-b|--build))\b").unwrap()
});
static CI_ONLY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"((^|\s)--?publish\b|\bdeploy\b|\bgh\s|\bgit\s+(push|commit|tag)\b|\b(docker|podman|buildah)\b|\b(twine|npm|pnpm|yarn|cargo)\s+publish\b|\bcodecov\b|\bcoveralls\b|\bsentry-cli\b|\b(aws|gcloud|az|kubectl|helm|terraform|vercel|netlify|firebase|wrangler)\s|::(set-output|add-mask|save-state)|\$\{?GITHUB_(TOKEN|EVENT_PATH|REF|SHA|RUN_ID)\b)").unwrap()
});

/// A script's simple commands, by line and by `&&`: continuation lines joined, comments out.
fn lines(script: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for l in script.lines() {
        let t = l.trim();
        if let Some(c) = t.strip_suffix('\\') {
            cur.push_str(c);
            cur.push(' ');
            continue;
        }
        cur.push_str(t);
        let line = std::mem::take(&mut cur);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        out.push(line.split(" && ").map(|s| s.trim().to_string()).collect());
    }
    if !cur.trim().is_empty() {
        out.push(vec![cur.trim().to_string()]);
    }
    out
}

/// A shell script that's more than one simple command per line: dropping a line could break it.
fn compound(script: &str) -> bool {
    script.contains("<<")
        || lines(script).iter().flatten().any(|c| {
            let w = c.split_whitespace().next().unwrap_or("");
            matches!(
                w,
                "if" | "then"
                    | "else"
                    | "elif"
                    | "fi"
                    | "for"
                    | "while"
                    | "until"
                    | "do"
                    | "done"
                    | "case"
                    | "esac"
                    | "function"
                    | "{"
                    | "}"
            ) || c.ends_with('{')
                || c.ends_with("()")
        })
}

static INSTALLPKG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s--installpkg(=|\s+)(`[^`]*`|\$\([^)]*\)|\S+)").unwrap());

/// A script as it runs here: `tox --installpkg dist/…` installs what another job built and
/// uploaded; here tox builds the package itself.
fn localize(script: &str) -> String {
    INSTALLPKG.replace_all(script, "").into_owned()
}

/// What a `run:` script does, and the script without its installs (unless `setup`).
fn classify(script: &str, setup: bool) -> (&'static str, String, Vec<String>) {
    let ls = lines(script);
    let cmds: Vec<&String> = ls.iter().flatten().collect();
    let install = |c: &str| INSTALL.is_match(c);
    let env_only = !cmds.is_empty()
        && cmds.iter().all(|c| {
            (c.starts_with("echo ") || c.starts_with("printf "))
                && (c.contains("GITHUB_ENV") || c.contains("GITHUB_PATH"))
                || (NOISE.is_match(c) && !install(c))
        });
    let kind = if cmds.is_empty() {
        "setup"
    } else if env_only && cmds.iter().any(|c| c.contains("GITHUB_ENV") || c.contains("GITHUB_PATH")) {
        // It only sets variables for the steps after it: harmless, and they may need them.
        "env"
    } else if cmds.iter().any(|c| crate::context_cli::is_test_command(c)) {
        "test"
    } else if cmds.iter().all(|c| install(c) || NOISE.is_match(c)) {
        "setup"
    } else if cmds.iter().any(|c| CI_ONLY.is_match(c))
        || script.contains("GITHUB_OUTPUT") && cmds.iter().all(|c| NOISE.is_match(c) || c.contains("GITHUB_"))
    {
        "ci"
    } else if script.contains("GITHUB_OUTPUT") && !cmds.iter().any(|c| CHECK.is_match(c) || BUILD.is_match(c)) {
        // It computes outputs for other jobs.
        "ci"
    } else if cmds.iter().any(|c| CHECK.is_match(c) && !install(c)) {
        "check"
    } else if cmds.iter().any(|c| BUILD.is_match(c)) {
        "build"
    } else {
        "run"
    };
    if setup || kind == "setup" || !cmds.iter().any(|c| install(c)) {
        return (kind, script.to_string(), Vec::new());
    }
    let dropped: Vec<String> = cmds.iter().filter(|c| install(c)).map(|c| c.to_string()).collect();
    if compound(script) {
        // Can't take the installs out without breaking it: run it whole only on request.
        return (kind, script.to_string(), dropped);
    }
    let kept: Vec<String> = ls
        .iter()
        .map(|l| l.iter().filter(|c| !install(c)).cloned().collect::<Vec<_>>().join(" && "))
        .filter(|l| !l.is_empty())
        .collect();
    (kind, kept.join("\n"), dropped)
}

/// What an action does, as a command when it's a known checker.
fn action(uses: &str, with: Option<&Mapping>, c: &Ctx, changed: &[String]) -> (&'static str, Option<String>, String) {
    let name = uses.split('@').next().unwrap_or(uses).to_lowercase();
    let arg = |k: &str| {
        with.and_then(|w| w.get(k)).and_then(scalar).and_then(|v| subst(&v, c).ok()).filter(|v| !v.trim().is_empty())
    };
    let cmd = |s: String| ("check", Some(s), String::new());
    match name.as_str() {
        "astral-sh/ruff-action" | "chartboost/ruff-action" => {
            cmd(format!("ruff {} {}", arg("args").unwrap_or_else(|| "check".into()), arg("src").unwrap_or_default())
                .trim()
                .to_string())
        }
        "golangci/golangci-lint-action" => {
            cmd(format!("golangci-lint run {}", arg("args").unwrap_or_default()).trim().to_string())
        }
        "pre-commit/action" => {
            let extra = arg("extra_args").unwrap_or_else(|| "--all-files".into());
            let files: Vec<String> = changed.iter().map(|f| crate::impact::shell_quote(f)).collect();
            let narrowed = if extra.trim() == "--all-files" && !files.is_empty() {
                format!("--files {}", files.join(" "))
            } else {
                extra
            };
            cmd(format!("pre-commit run --show-diff-on-failure {narrowed}"))
        }
        "psf/black" => cmd(format!(
            "black {} {}",
            arg("options").unwrap_or_else(|| "--check --diff".into()),
            arg("src").unwrap_or_else(|| ".".into())
        )),
        "isort/isort-action" => cmd("isort --check-only --diff .".into()),
        "crate-ci/typos" => cmd("typos".into()),
        "codespell-project/actions-codespell" => cmd("codespell".into()),
        "jakebailey/pyright-action" => {
            cmd(format!("pyright {}", arg("project").map(|p| format!("-p {p}")).unwrap_or_default()).trim().to_string())
        }
        "actions-rs/cargo" => {
            let s = format!(
                "cargo {} {}",
                arg("command").unwrap_or_else(|| "build".into()),
                arg("args").unwrap_or_default()
            )
            .trim()
            .to_string();
            let (kind, s, _) = classify(&s, true);
            (kind, Some(s), String::new())
        }
        n if n.starts_with("actions/checkout")
            || n.starts_with("actions/setup-")
            || n.starts_with("actions/cache")
            || n.ends_with("rust-toolchain")
            || n.ends_with("rust-cache")
            || n.contains("install-action")
            || n.contains("setup-")
            || n.ends_with("/toolchain") =>
        {
            ("setup", None, format!("sets up the runner ({uses})"))
        }
        _ => ("ci", None, format!("runs the action {uses}")),
    }
}

// ---- narrowing ----

/// Byte spans of a command's words, quotes kept: `a "b c" d` → three.
fn words(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let (mut start, mut quote) = (None::<usize>, None::<char>);
    for (i, ch) in s.char_indices() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => {
                quote = Some(ch);
                start.get_or_insert(i);
            }
            (None, c) if c.is_whitespace() => {
                if let Some(a) = start.take() {
                    out.push((a, i));
                }
            }
            _ => {
                start.get_or_insert(i);
            }
        }
    }
    if let Some(a) = start {
        out.push((a, s.len()));
    }
    out
}

enum Narrow {
    Keep(Option<String>),
    To(String, String),
    Skip(String),
}

fn rel_to(dir: &str, f: &str) -> Option<String> {
    if dir.is_empty() {
        return Some(f.to_string());
    }
    f.strip_prefix(&format!("{dir}/")).map(|r| if r.is_empty() { ".".to_string() } else { r.to_string() })
}

fn join(dir: &str, p: &str) -> String {
    let p = p.trim_start_matches("./").trim_end_matches('/');
    match (dir.is_empty(), p.is_empty() || p == ".") {
        (_, true) => dir.to_string(),
        (true, false) => p.to_string(),
        _ => format!("{dir}/{p}"),
    }
}

fn under(f: &str, scope: &str) -> bool {
    scope.is_empty() || f == scope || f.starts_with(&format!("{scope}/"))
}

/// The command with words `drop` removed and `add` put after word `after`.
fn rewrite(seg: &str, w: &[(usize, usize)], drop: &BTreeSet<usize>, after: usize, add: &str) -> String {
    let mut out = String::new();
    let mut last = 0;
    for (i, (a, b)) in w.iter().enumerate() {
        if drop.contains(&i) {
            out.push_str(seg[last..*a].trim_end());
            last = *b;
        }
        if i == after {
            out.push_str(&seg[last..*b]);
            out.push(' ');
            out.push_str(add);
            last = *b;
        }
    }
    out.push_str(&seg[last..]);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_end(w: &str) -> bool {
    matches!(w, "|" | "||" | "&&" | ";" | "&" | "--") || w.starts_with('>') || w.starts_with("2>") || w.starts_with('<')
}

fn narrow_pytest(seg: &str, w: &[(usize, usize)], at: usize, dir: &str, sel: &Sel) -> Narrow {
    let word = |i: usize| seg[w[i].0..w[i].1].trim_matches(['"', '\'']).to_string();
    let (mut pos, mut drop) = (Vec::new(), BTreeSet::new());
    let mut i = at + 1;
    let mut last = at;
    while i < w.len() {
        let x = word(i);
        if is_end(&x) {
            break;
        }
        last = i;
        let base = x.split('=').next().unwrap_or(&x).to_string();
        match base.as_str() {
            "-k" | "-m" | "--lf" | "--last-failed" | "--deselect" | "--sw" | "--stepwise" | "--co"
            | "--collect-only" => return Narrow::Keep(Some("runs as written: it picks its tests itself".into())),
            "--pyargs" | "--doctest-modules" | "--doctest-glob" => {
                return Narrow::Keep(Some("runs as written: it runs packages or doctests".into()));
            }
            _ if base.starts_with("--cov") => {
                // A coverage floor fails on a subset of the tests.
                drop.insert(i);
                if base == "--cov"
                    && !x.contains('=')
                    && i + 1 < w.len()
                    && !word(i + 1).starts_with('-')
                    && !word(i + 1).ends_with(".py")
                    && !is_end(&word(i + 1))
                {
                    i += 1;
                    drop.insert(i);
                    last = i;
                }
            }
            "-p"
            | "-c"
            | "-o"
            | "-n"
            | "-W"
            | "-r"
            | "--rootdir"
            | "--tb"
            | "--junitxml"
            | "--junit-xml"
            | "--durations"
            | "--timeout"
            | "--basetemp"
            | "--confcutdir"
            | "--dist"
            | "--log-level"
            | "--color"
            | "--import-mode"
            | "--maxfail"
            | "--ignore"
            | "--ignore-glob"
            | "--numprocesses"
            | "--reruns"
            | "--capture"
            | "--override-ini"
            | "--benchmark-columns" => {
                if !x.contains('=') {
                    i += 1;
                    last = i;
                }
            }
            _ if x.starts_with('-') => {}
            _ if x.contains("::") || x.contains('$') => {
                return Narrow::Keep(Some("runs as written: it names its tests".into()));
            }
            _ => pos.push(i),
        }
        i += 1;
    }
    let scopes: Vec<String> =
        if pos.is_empty() { vec![dir.to_string()] } else { pos.iter().map(|&p| join(dir, &word(p))).collect() };
    let picked: Vec<String> = sel
        .files
        .iter()
        .filter(|f| f.ends_with(".py") || f.ends_with('/'))
        .map(|f| f.trim_end_matches('/').to_string())
        .filter(|f| scopes.iter().any(|s| under(f, s) || (s.ends_with(".py") && f == s)))
        .filter_map(|f| rel_to(dir, &f))
        .collect();
    if picked.is_empty() {
        return Narrow::Skip(format!(
            "no test it runs is affected ({})",
            scopes.iter().map(|s| if s.is_empty() { "." } else { s }).collect::<Vec<_>>().join(", ")
        ));
    }
    drop.extend(pos);
    let add: Vec<String> = picked.iter().map(|p| crate::impact::shell_quote(p)).collect();
    Narrow::To(rewrite(seg, w, &drop, last, &add.join(" ")), format!("{} of {} test files", picked.len(), sel.total))
}

fn narrow_go(seg: &str, w: &[(usize, usize)], at: usize, dir: &str, sel: &Sel) -> Narrow {
    let word = |i: usize| seg[w[i].0..w[i].1].trim_matches(['"', '\'']).to_string();
    let mut pos = Vec::new();
    let mut i = at + 1;
    let mut last = at;
    while i < w.len() {
        let x = word(i);
        if is_end(&x) || x == "-args" {
            break;
        }
        last = i;
        let flag = x.trim_start_matches('-').split('=').next().unwrap_or("").to_string();
        if x.starts_with('-') {
            if matches!(flag.as_str(), "run" | "skip") {
                return Narrow::Keep(Some("runs as written: it picks its tests itself".into()));
            }
            if !x.contains('=')
                && matches!(
                    flag.as_str(),
                    "timeout"
                        | "count"
                        | "p"
                        | "parallel"
                        | "tags"
                        | "coverprofile"
                        | "covermode"
                        | "coverpkg"
                        | "bench"
                        | "benchtime"
                        | "cpu"
                        | "exec"
                        | "ldflags"
                        | "gcflags"
                        | "mod"
                        | "o"
                        | "outputdir"
                        | "shuffle"
                        | "vet"
                        | "C"
                        | "json"
                )
                && flag != "json"
            {
                i += 1;
                last = i;
            }
        } else if x.contains('$') || x.contains('`') || !(x.starts_with('.') || !x.contains('.')) {
            return Narrow::Keep(Some("runs as written: its packages are computed or named by import path".into()));
        } else {
            pos.push(i);
        }
        i += 1;
    }
    // Package patterns: `./...`, `./x/...`, `./x`, `.`.
    let scopes: Vec<(String, bool)> = if pos.is_empty() {
        vec![(dir.to_string(), false)]
    } else {
        pos.iter()
            .map(|&p| {
                let x = word(p);
                match x.strip_suffix("...") {
                    Some(r) => (join(dir, r.trim_end_matches('/')), true),
                    None => (join(dir, &x), false),
                }
            })
            .collect()
    };
    let dirs: BTreeSet<String> = sel
        .files
        .iter()
        .filter(|f| f.ends_with("_test.go"))
        .map(|f| f.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default())
        .filter(|d| scopes.iter().any(|(s, deep)| if *deep { under(d, s) } else { d == s }))
        .collect();
    let picked: Vec<String> = dirs
        .iter()
        .filter_map(|d| rel_to(dir, d).or_else(|| (d == dir).then(|| ".".into())))
        .map(|r| if r == "." { r } else { format!("./{r}") })
        .collect();
    if picked.is_empty() {
        return Narrow::Skip("no package it tests is affected".into());
    }
    let drop: BTreeSet<usize> = pos.into_iter().collect();
    Narrow::To(
        rewrite(seg, w, &drop, last, &picked.join(" ")),
        format!("{} package{}", picked.len(), if picked.len() == 1 { "" } else { "s" }),
    )
}

fn narrow_cargo(seg: &str, w: &[(usize, usize)], at: usize, sel: &Sel) -> Narrow {
    let word = |i: usize| seg[w[i].0..w[i].1].trim_matches(['"', '\'']).to_string();
    if sel.crates.is_empty() {
        return Narrow::Skip("no Rust crate is affected".into());
    }
    let (mut named, mut drop, mut excluded) = (Vec::new(), BTreeSet::new(), Vec::new());
    let mut i = at + 1;
    let mut last = at;
    while i < w.len() {
        let x = word(i);
        if is_end(&x) {
            break;
        }
        last = i;
        match x.split('=').next().unwrap_or("") {
            "-p" | "--package" => {
                let v = if x.contains('=') {
                    x.split_once('=').map(|(_, v)| v.to_string()).unwrap_or_default()
                } else {
                    i += 1;
                    last = i;
                    word(i)
                };
                named.push((v, i, x.contains('=')));
            }
            "--workspace" | "--all" => {
                drop.insert(i);
            }
            "--exclude" => {
                drop.insert(i);
                if !x.contains('=') {
                    i += 1;
                    last = i;
                    drop.insert(i);
                    excluded.push(word(i));
                } else {
                    excluded.push(x.split_once('=').map(|(_, v)| v.to_string()).unwrap_or_default());
                }
            }
            _ => {}
        }
        i += 1;
    }
    if !named.is_empty() {
        let keep: Vec<&String> = named.iter().map(|(n, _, _)| n).filter(|n| sel.crates.contains(n)).collect();
        if keep.is_empty() {
            return Narrow::Skip(format!(
                "no crate it tests is affected ({})",
                named.iter().map(|(n, _, _)| n.as_str()).collect::<Vec<_>>().join(", ")
            ));
        }
        let mut drop = BTreeSet::new();
        for (n, at, eq) in &named {
            if !sel.crates.contains(n) {
                drop.insert(*at);
                if !eq {
                    drop.insert(at - 1);
                }
            }
        }
        if drop.is_empty() {
            return Narrow::Keep(Some("its crates are all affected".into()));
        }
        return Narrow::To(rewrite(seg, w, &drop, usize::MAX, ""), format!("{} of {} crates", keep.len(), named.len()));
    }
    let crates: Vec<&String> = sel.crates.iter().filter(|c| !excluded.contains(c)).collect();
    if crates.is_empty() {
        return Narrow::Skip("no crate it tests is affected".into());
    }
    let add: Vec<String> = crates.iter().map(|c| format!("-p {c}")).collect();
    // Before a `--`, after the subcommand.
    let after = if seg[w[at].0..w[at].1].ends_with("nextest") { at + 1 } else { at };
    let _ = last;
    Narrow::To(
        rewrite(seg, w, &drop, after, &add.join(" ")),
        format!(
            "{} crate{}: {}",
            crates.len(),
            if crates.len() == 1 { "" } else { "s" },
            crates.iter().map(|c| c.as_str()).collect::<Vec<_>>().join(", ")
        ),
    )
}

fn js_test(f: &str) -> bool {
    let name = f.rsplit('/').next().unwrap_or(f);
    [".test.", ".spec.", "_test.", "-test."].iter().any(|m| name.contains(m))
        && [".js", ".ts", ".jsx", ".tsx", ".mjs", ".cjs", ".mts", ".cts"].iter().any(|e| name.ends_with(e))
        || (f.contains("__tests__/") && [".js", ".ts", ".jsx", ".tsx"].iter().any(|e| name.ends_with(e)))
}

fn narrow_js(seg: &str, w: &[(usize, usize)], at: usize, dir: &str, sel: &Sel, npm: bool) -> Narrow {
    let word = |i: usize| seg[w[i].0..w[i].1].trim_matches(['"', '\'']).to_string();
    let mut pos = Vec::new();
    let mut i = at + 1;
    let mut last = at;
    while i < w.len() {
        let x = word(i);
        if is_end(&x) {
            break;
        }
        last = i;
        let flag = x.split('=').next().unwrap_or("");
        match flag {
            "-t" | "--testNamePattern" | "--grep" | "-g" | "--changed" | "--related" | "--findRelatedTests"
            | "--onlyChanged" | "-o" => return Narrow::Keep(Some("runs as written: it picks its tests itself".into())),
            "-c"
            | "--config"
            | "--project"
            | "--reporter"
            | "--shard"
            | "--testTimeout"
            | "--pool"
            | "--environment"
            | "-r"
            | "--root"
            | "--dir"
            | "--maxWorkers"
            | "-w"
            | "--workspace"
            | "--outputFile"
            | "--coverage.reporter"
            | "--mode"
            | "--selectProjects" => {
                if !x.contains('=') {
                    i += 1;
                    last = i;
                }
            }
            _ if x.starts_with('-') => {}
            "run" | "watch" if i == at + 1 => {}
            _ => pos.push(i),
        }
        i += 1;
    }
    let filters: Vec<String> = pos.iter().map(|&p| word(p)).collect();
    let picked: Vec<String> = sel
        .files
        .iter()
        .filter(|f| js_test(f))
        .filter_map(|f| rel_to(dir, f))
        .filter(|f| filters.is_empty() || filters.iter().any(|x| f.contains(x.trim_start_matches("./"))))
        .collect();
    if picked.is_empty() {
        return Narrow::Skip("no test it runs is affected".into());
    }
    let drop: BTreeSet<usize> = pos.into_iter().collect();
    let add: Vec<String> = picked.iter().map(|p| crate::impact::shell_quote(p)).collect();
    // A config whose own include matches none of them still passes.
    let add = if npm {
        format!("-- {} --passWithNoTests", add.join(" "))
    } else {
        format!("{} --passWithNoTests", add.join(" "))
    };
    Narrow::To(rewrite(seg, w, &drop, last, &add), format!("{} of {} test files", picked.len(), sel.total))
}

/// A package.json script, when it's one vitest or jest command.
fn js_script(root: &Path, dir: &str, name: &str) -> Option<String> {
    let text = std::fs::read_to_string(root.join(dir).join("package.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let s = v["scripts"][name].as_str()?.to_string();
    (!s.contains("&&") && !s.contains(';') && (s.contains("vitest") || s.contains("jest"))).then_some(s)
}

/// Whether tox or nox passes the words after `--` on to the test runner.
fn passes_posargs(root: &Path, dir: &str, runner: &str) -> bool {
    let files: &[&str] =
        if runner == "nox" { &["noxfile.py"] } else { &["tox.ini", "tox.toml", "pyproject.toml", "setup.cfg"] };
    files.iter().any(|f| std::fs::read_to_string(root.join(dir).join(f)).is_ok_and(|t| t.contains("posargs")))
}

/// `tox -e py313` and `nox -s tests`: the affected test files after `--`.
fn narrow_tox(seg: &str, w: &[(usize, usize)], dir: &str, root: &Path, sel: &Sel, runner: &str) -> Narrow {
    let word = |i: usize| seg[w[i].0..w[i].1].trim_matches(['"', '\'']).to_string();
    if (0..w.len()).any(|i| word(i) == "--") {
        return Narrow::Keep(Some("runs as written: it passes its own test arguments".into()));
    }
    if !passes_posargs(root, dir, runner) {
        return Narrow::Keep(Some(format!("runs as written: {runner} doesn't pass arguments on")));
    }
    let last = (0..w.len()).take_while(|&i| !is_end(&word(i)) || word(i) == "--").last().unwrap_or(0);
    let picked: Vec<String> = sel
        .files
        .iter()
        .filter(|f| f.ends_with(".py") || f.ends_with('/'))
        .filter_map(|f| rel_to(dir, f.trim_end_matches('/')))
        .collect();
    if picked.is_empty() {
        return Narrow::Skip("no test it runs is affected".into());
    }
    let add: Vec<String> = picked.iter().map(|p| crate::impact::shell_quote(p)).collect();
    Narrow::To(
        rewrite(seg, w, &BTreeSet::new(), last, &format!("-- {}", add.join(" "))),
        format!("{} of {} test files", picked.len(), sel.total),
    )
}

/// One simple command of a test step, narrowed.
fn narrow_one(seg: &str, dir: &str, root: &Path, sel: &Sel) -> Narrow {
    let w = words(seg);
    let word = |i: usize| -> String {
        w.get(i)
            .map(|(a, b)| seg[*a..*b].trim_matches(['"', '\'']).rsplit('/').next().unwrap_or("").to_string())
            .unwrap_or_default()
    };
    for i in 0..w.len() {
        let (a, b) = (word(i), word(i + 1));
        if a == "pytest" || a == "py.test" {
            return narrow_pytest(seg, &w, i, dir, sel);
        }
        if a == "go" && b == "test" {
            return narrow_go(seg, &w, i + 1, dir, sel);
        }
        if a == "cargo" && b == "test" {
            return narrow_cargo(seg, &w, i + 1, sel);
        }
        if a == "cargo" && b == "nextest" {
            return narrow_cargo(seg, &w, i + 1, sel);
        }
        if a == "vitest" || a == "jest" {
            return narrow_js(seg, &w, i, dir, sel, false);
        }
        if a == "tox" || a == "nox" {
            return narrow_tox(seg, &w, dir, root, sel, &a);
        }
        if matches!(a.as_str(), "npm" | "pnpm" | "yarn" | "bun") {
            // `npm test`, `npm run test:unit`, `pnpm test-unit`: a script that's one vitest or jest.
            let at = if b == "run" { i + 2 } else { i + 1 };
            let name = w.get(at).map(|(x, y)| seg[*x..*y].to_string()).unwrap_or_default();
            if !name.starts_with('-') && js_script(root, dir, &name).is_some() {
                return narrow_js(seg, &w, at, dir, sel, a == "npm");
            }
        }
    }
    if sel.nothing {
        return Narrow::Skip("no test is affected".into());
    }
    Narrow::Keep(Some("runs as written".into()))
}

/// A test step's script, narrowed: Ok(script, note), or Err(why it needn't run).
fn narrow(script: &str, dir: &str, root: &Path, sel: &Sel) -> Result<(String, Option<String>), String> {
    if sel.all {
        return Ok((script.to_string(), None));
    }
    if let Some(why) = &sel.full {
        return Ok((script.to_string(), Some(format!("the full suite: {why}"))));
    }
    if compound(script) {
        return Ok((script.to_string(), Some("runs as written: a script".into())));
    }
    let mut notes = Vec::new();
    let mut out = Vec::new();
    let mut any_test = false;
    let mut all_skipped = true;
    for line in lines(script) {
        let mut segs = Vec::new();
        for seg in line {
            if !crate::context_cli::is_test_command(&seg) {
                segs.push(seg);
                continue;
            }
            any_test = true;
            match narrow_one(&seg, dir, root, sel) {
                Narrow::Keep(note) => {
                    all_skipped = false;
                    notes.extend(note);
                    segs.push(seg);
                }
                Narrow::To(s, note) => {
                    all_skipped = false;
                    notes.push(note);
                    segs.push(s);
                }
                Narrow::Skip(why) => notes.push(why),
            }
        }
        if !segs.is_empty() {
            out.push(segs.join(" && "));
        }
    }
    if any_test && all_skipped {
        return Err(notes.join("; "));
    }
    Ok((out.join("\n"), (!notes.is_empty()).then(|| notes.join("; "))))
}

// ---- the plan ----

fn mapping_vars(v: Option<&Y>, c: &Ctx) -> (Vars, Option<String>) {
    let mut out = Vars::new();
    let mut missing = None;
    if let Some(m) = v.and_then(Y::as_mapping) {
        for (k, v) in m {
            let (Some(k), Some(v)) = (scalar(k), scalar(v)) else { continue };
            match subst(&v, c) {
                Ok(v) => {
                    out.insert(k, v);
                }
                Err(e) => {
                    missing.get_or_insert(e);
                }
            }
        }
    }
    (out, missing)
}

fn run_defaults(v: Option<&Y>) -> (Option<String>, Option<String>) {
    let r = v.and_then(|d| d.get("run"));
    (r.and_then(|r| r.get("working-directory")).and_then(scalar), r.and_then(|r| r.get("shell")).and_then(scalar))
}

fn norm_dir(d: &str) -> String {
    let d = d.trim().trim_start_matches("./").trim_end_matches('/');
    if d == "." { String::new() } else { d.to_string() }
}

struct JobCx<'a> {
    workflow: &'a str,
    job: String,
    job_id: String,
    env: Vars,
    inputs: Vars,
    matrix: Vars,
    dir: Option<String>,
    shell: Option<String>,
    /// Paths another job's upload lands on, when this job downloads one.
    artifacts: Vec<String>,
}

/// Why a step whose `${{ e }}` can't be known here doesn't run.
fn unknowable(e: &str) -> String {
    if e.contains("secrets.") && !e.contains("GITHUB_TOKEN") {
        format!("needs a secret (${{{{ {e} }}}})")
    } else {
        format!("needs CI to fill in ${{{{ {e} }}}}")
    }
}

/// The paths an artifact step names: `with.path` or `with.directory`, one per line.
fn artifact_paths(st: &Y) -> Vec<String> {
    let with = st.get("with");
    ["path", "directory"]
        .iter()
        .filter_map(|k| with.and_then(|w| w.get(*k)).and_then(scalar))
        .flat_map(|v| {
            v.lines().map(|l| l.trim().trim_start_matches("./").trim_end_matches('/').to_string()).collect::<Vec<_>>()
        })
        .filter(|p| !p.is_empty() && p != "." && !p.starts_with('!') && !p.contains("${{"))
        .collect()
}

fn uses_of(st: &Y) -> String {
    st.get("uses").and_then(scalar).unwrap_or_default().to_lowercase()
}

fn add_step(cx: &Cx, j: &JobCx, st: &Y, prefix: &str, depth: usize, plan: &mut Plan) {
    let ctx = Ctx { matrix: &j.matrix, env: &j.env, inputs: &j.inputs, root: cx.root };
    let raw_name = st.get("name").and_then(scalar).map(|n| subst(&n, &ctx).unwrap_or(n));
    let uses = st.get("uses").and_then(scalar);
    let run = st.get("run").and_then(scalar);
    let label = raw_name.clone().unwrap_or_else(|| {
        run.as_deref()
            .map(|r| r.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().chars().take(70).collect())
            .or_else(|| uses.clone())
            .unwrap_or_default()
    });
    let mut s = Step {
        workflow: j.workflow.to_string(),
        job: j.job.clone(),
        job_id: j.job_id.clone(),
        matrix: j.matrix.clone(),
        name: format!("{prefix}{label}"),
        kind: "run",
        command: None,
        dir: String::new(),
        skip: None,
        note: None,
        may_fail: st.get("continue-on-error").and_then(scalar).is_some_and(|v| v == "true"),
        env: j.env.clone(),
        shell: "bash".into(),
    };
    let (env, missing) = mapping_vars(st.get("env"), &ctx);
    s.env.extend(env);
    let step_ctx = Ctx { matrix: &j.matrix, env: &s.env, inputs: &j.inputs, root: cx.root };
    if let Some(why) = st.get("if").and_then(|c| condition(c, &step_ctx)) {
        s.skip = Some(why);
    }
    let dir = st.get("working-directory").and_then(scalar).or_else(|| j.dir.clone()).unwrap_or_default();
    s.dir = norm_dir(&subst(&dir, &step_ctx).unwrap_or(dir));
    s.shell = st.get("shell").and_then(scalar).or_else(|| j.shell.clone()).unwrap_or_else(|| "bash".into());
    if let Some(uses) = uses {
        // A local composite action: its steps, with its inputs.
        if let (Some(local), 0) = (uses.strip_prefix("./"), depth) {
            let dir = cx.root.join(local);
            let doc = ["action.yml", "action.yaml"]
                .iter()
                .find_map(|f| std::fs::read_to_string(dir.join(f)).ok())
                .and_then(|t| serde_yaml_ng::from_str::<Y>(&t).ok());
            if let Some(doc) = doc
                .filter(|d| d.get("runs").and_then(|r| r.get("using")).and_then(scalar).as_deref() == Some("composite"))
            {
                let mut inputs = Vars::new();
                if let Some(m) = doc.get("inputs").and_then(Y::as_mapping) {
                    for (k, v) in m {
                        if let (Some(k), Some(d)) = (scalar(k), v.get("default").and_then(scalar)) {
                            inputs.insert(k, d);
                        }
                    }
                }
                let (with, _) = mapping_vars(st.get("with"), &step_ctx);
                inputs.extend(with);
                let sub = JobCx {
                    workflow: j.workflow,
                    job: j.job.clone(),
                    job_id: j.job_id.clone(),
                    env: s.env.clone(),
                    inputs,
                    matrix: j.matrix.clone(),
                    dir: j.dir.clone(),
                    shell: j.shell.clone(),
                    artifacts: j.artifacts.clone(),
                };
                let skip_all = s.skip.clone();
                for st2 in doc.get("runs").and_then(|r| r.get("steps")).and_then(Y::as_sequence).into_iter().flatten() {
                    let before = plan.steps.len();
                    add_step(cx, &sub, st2, &format!("{label} › "), depth + 1, plan);
                    if let Some(why) = &skip_all {
                        for x in &mut plan.steps[before..] {
                            x.skip.get_or_insert_with(|| why.clone());
                        }
                    }
                }
                return;
            }
        }
        let (kind, command, why) = action(&uses, st.get("with").and_then(Y::as_mapping), &step_ctx, cx.changed);
        s.kind = kind;
        s.command = command;
        if s.command.is_none() {
            s.skip.get_or_insert(why);
        }
    } else if let Some(run) = run {
        let script = match subst(&run, &step_ctx) {
            Ok(x) => x,
            Err(e) => {
                s.skip.get_or_insert(unknowable(&e));
                run.clone()
            }
        };
        let (kind, script, dropped) = classify(&localize(&script), cx.opts.setup);
        s.kind = kind;
        s.command = Some(script.clone());
        match kind {
            "setup" if !cx.opts.setup => {
                s.skip.get_or_insert_with(|| "sets up the runner (--setup runs it)".into());
            }
            "ci" => {
                s.skip.get_or_insert_with(|| {
                    "needs CI (it publishes, uploads, uses containers or the CI's own variables)".into()
                });
            }
            _ => {}
        }
        if !dropped.is_empty() {
            if compound(&script) && !cx.opts.setup {
                s.skip.get_or_insert_with(|| format!("installs as it runs ({}); --setup runs it", dropped.join("; ")));
            } else if !cx.opts.setup {
                s.note = Some(format!("without {}", dropped.join("; ")));
            }
        }
        if kind == "test" && s.skip.is_none() {
            // A step that passed in the verified result this builds on runs only what changed since.
            let since = cx.opts.since.as_ref().filter(|x| x.passed.contains(&step_key(&s.workflow, &s.job, &s.name)));
            let (sel, short) = match (since, cx.inc) {
                (Some(x), Some(inc)) => (inc, Some(x.commit[..12.min(x.commit.len())].to_string())),
                _ => (cx.sel, None),
            };
            match narrow(&script, &s.dir, cx.root, sel).map(|(n, note)| {
                (
                    n,
                    match &short {
                        Some(c) => {
                            Some(format!("since the verified {c}: {}", note.unwrap_or_else(|| "as written".into())))
                        }
                        None => note,
                    },
                )
            }) {
                Err(_) if short.is_some() => {
                    s.skip =
                        Some(format!("{CARRIED} {}, and nothing it tests changed since", short.unwrap_or_default()));
                }
                Ok((n, note)) => {
                    s.command = Some(n);
                    if let Some(note) = note {
                        s.note = Some(match s.note.take() {
                            Some(prev) => format!("{note}; {prev}"),
                            None => note,
                        });
                    }
                }
                Err(why) => s.skip = Some(why),
            }
        }
    } else {
        return;
    }
    if let Some(e) = missing {
        // A secret the step is given, other than the token every run has, is one it uses.
        let token = e.contains("GITHUB_TOKEN") || e.contains("github.token");
        if (e.contains("secrets.") && !token) || s.command.as_deref().is_some_and(|c| c.contains('$')) {
            s.skip.get_or_insert(unknowable(&e));
        }
    }
    if let Some(p) = j.artifacts.iter().find(|p| s.command.as_deref().is_some_and(|c| c.contains(p.as_str()))) {
        s.skip.get_or_insert(format!("uses another job's upload ({p})"));
    }
    let names = format!("{} {}", j.job, label).to_lowercase();
    if matches!(s.kind, "run" | "build") && (names.contains("publish") || names.contains("deploy")) {
        s.kind = "ci";
        s.skip.get_or_insert_with(|| "publishes or deploys".into());
    }
    if matches!(s.shell.as_str(), "pwsh" | "powershell" | "cmd") && runner_os() != "Windows" {
        s.skip.get_or_insert_with(|| format!("a {} step", s.shell));
    }
    if !cx.opts.only.is_empty() && s.kind != "env" && !cx.opts.only.iter().any(|k| k == s.kind) {
        s.skip.get_or_insert_with(|| format!("a {} step (--only)", s.kind));
    }
    plan.steps.push(s);
}

/// A workflow whose jobs are being planned: the file's own, or one a job calls.
struct Workflow<'a> {
    doc: &'a Y,
    inputs: &'a Vars,
    env: &'a Vars,
    /// Its `defaults.run`: (working-directory, shell).
    defaults: (Option<String>, Option<String>),
    /// Put before its jobs' names: the calling job's name, for a called workflow.
    prefix: &'a str,
    /// 0 for the file's own; called workflows don't call others.
    depth: usize,
}

fn add_jobs(cx: &Cx, wf: &Workflow, plan: &mut Plan) {
    let Workflow { doc, inputs, env: wenv, defaults: ref wdef, prefix, depth } = *wf;
    let Some(jobs) = doc.get("jobs").and_then(Y::as_mapping) else { return };
    let empty = Vars::new();
    for (id, job) in jobs {
        let id = scalar(id).unwrap_or_default();
        let ctx = Ctx { matrix: &empty, env: wenv, inputs, root: cx.root };
        let label = format!(
            "{prefix}{}",
            job.get("name").and_then(scalar).filter(|n| !n.contains("${{")).unwrap_or_else(|| id.clone())
        );
        if let Some(why) = job.get("if").and_then(|c| condition(c, &ctx)) {
            plan.jobs_left_out.push((label, why));
            continue;
        }
        if let Some(uses) = job.get("uses").and_then(scalar) {
            let local = uses
                .strip_prefix("./")
                .filter(|_| depth == 0)
                .and_then(|l| std::fs::read_to_string(cx.root.join(l)).ok())
                .and_then(|t| serde_yaml_ng::from_str::<Y>(&t).ok());
            let Some(sub) = local else {
                plan.jobs_left_out.push((label, format!("calls the workflow {uses}")));
                continue;
            };
            let mut inp = Vars::new();
            let on = sub.get("on").or_else(|| sub.as_mapping().and_then(|m| m.get(Y::Bool(true))));
            if let Some(m) =
                on.and_then(|o| o.get("workflow_call")).and_then(|w| w.get("inputs")).and_then(Y::as_mapping)
            {
                for (k, v) in m {
                    if let (Some(k), Some(d)) = (scalar(k), v.get("default").and_then(scalar)) {
                        inp.insert(k, d);
                    }
                }
            }
            inp.extend(mapping_vars(job.get("with"), &ctx).0);
            let (env, _) =
                mapping_vars(sub.get("env"), &Ctx { matrix: &empty, env: &empty, inputs: &inp, root: cx.root });
            let called = Workflow {
                doc: &sub,
                inputs: &inp,
                env: &env,
                defaults: run_defaults(sub.get("defaults")),
                prefix: &format!("{label} / "),
                depth: depth + 1,
            };
            add_jobs(cx, &called, plan);
            continue;
        }
        if let Some(svc) = job.get("services").and_then(Y::as_mapping) {
            let names: Vec<String> = svc.keys().filter_map(scalar).collect();
            plan.jobs_left_out.push((label, format!("needs services ({})", names.join(", "))));
            continue;
        }
        let combos = match job.get("strategy").and_then(|s| s.get("matrix")) {
            Some(m) => match combos(m) {
                Ok(c) => c,
                Err(why) => {
                    plan.jobs_left_out.push((label, why));
                    continue;
                }
            },
            None => vec![Vars::new()],
        };
        let (jdir, jshell) = run_defaults(job.get("defaults"));
        for matrix in combos {
            let mctx = Ctx { matrix: &matrix, env: wenv, inputs, root: cx.root };
            let name = match job.get("name").and_then(scalar) {
                Some(n) => format!("{prefix}{}", subst(&n, &mctx).unwrap_or(n)),
                None if matrix.is_empty() => format!("{prefix}{id}"),
                None => {
                    // GitHub names a job by the values of the matrix's own keys, in their order.
                    let axes: Vec<String> = job
                        .get("strategy")
                        .and_then(|s| s.get("matrix"))
                        .and_then(Y::as_mapping)
                        .map(|m| m.keys().filter_map(scalar).filter(|k| k != "include" && k != "exclude").collect())
                        .unwrap_or_default();
                    let vals: Vec<String> = if axes.is_empty() {
                        matrix.values().cloned().collect()
                    } else {
                        axes.iter()
                            .flat_map(|a| {
                                matrix
                                    .iter()
                                    .filter(move |(k, _)| *k == a || k.starts_with(&format!("{a}.")))
                                    .map(|(_, v)| v.clone())
                            })
                            .collect()
                    };
                    format!("{prefix}{id} ({})", vals.join(", "))
                }
            };
            if cx.opts.job.as_deref().is_some_and(|f| !name.to_lowercase().contains(&f.to_lowercase())) {
                continue;
            }
            let runs_on = job.get("runs-on").map(|r| match r {
                Y::Mapping(m) => m
                    .get("labels")
                    .map(|l| strings(Some(l)).unwrap_or_default().join(" "))
                    .or_else(|| m.get("group").and_then(scalar))
                    .unwrap_or_default(),
                x => strings(Some(x)).unwrap_or_default().join(" "),
            });
            let runs_on = runs_on.map(|r| subst(&r, &mctx).unwrap_or(r)).unwrap_or_default().to_lowercase();
            if runs_on.contains("windows") && runner_os() != "Windows" {
                plan.jobs_left_out.push((name, "runs on Windows".into()));
                continue;
            }
            if runs_on.contains("macos") && runner_os() == "Linux" {
                plan.jobs_left_out.push((name, "runs on macOS".into()));
                continue;
            }
            let mut env = wenv.clone();
            env.extend(mapping_vars(job.get("env"), &mctx).0);
            let steps: Vec<&Y> = job.get("steps").and_then(Y::as_sequence).into_iter().flatten().collect();
            let downloads: Vec<&Y> = steps
                .iter()
                .copied()
                .filter(|st| {
                    let u = uses_of(st);
                    u.contains("download-artifact") || u.contains("artifacts/restore")
                })
                .collect();
            let artifacts: Vec<String> = if downloads.is_empty() {
                Vec::new()
            } else {
                cx.uploaded.iter().cloned().chain(downloads.iter().flat_map(|st| artifact_paths(st))).collect()
            };
            let j = JobCx {
                workflow: &cx.file,
                job: name,
                job_id: id.clone(),
                env,
                inputs: inputs.clone(),
                matrix,
                dir: jdir.clone().or_else(|| wdef.0.clone()),
                shell: jshell.clone().or_else(|| wdef.1.clone()),
                artifacts,
            };
            plan.jobs += 1;
            for st in job.get("steps").and_then(Y::as_sequence).into_iter().flatten() {
                add_step(cx, &j, st, "", 0, plan);
            }
        }
    }
}

/// What `gm verify` would run for the change against `opts.base`.
pub fn plan(root: &Path, opts: &Options) -> anyhow::Result<Plan> {
    let idx = crate::index::CodeIndex::build(root)?;
    let req = crate::impact::Request {
        base: opts.base.as_deref(),
        configured_base: None,
        rev: None,
        depth: 2,
        sources_only: false,
        mentions: true,
        exact_base: false,
    };
    let report = crate::impact::analyze(root, &idx, &req)?;
    let files = report.runnable_tests(root);
    let sel = Sel {
        all: opts.all,
        full: report.full_suite.clone(),
        nothing: files.is_empty() && report.full_suite.is_none() && report.uncovered.is_empty(),
        total: report.tests_total,
        crates: report
            .packages
            .iter()
            .filter(|p| p.kind == "cargo" && p.changed + p.impacted > 0)
            .filter_map(|p| p.name.clone())
            .collect(),
        files,
    };
    // The diff since a verified commit, for the test steps that passed there.
    let inc = match &opts.since {
        Some(x) => {
            // Against that commit itself: after a rebase it isn't an ancestor, and everything that
            // differs from it (the base's changes too) has to be reached by nothing a step tests.
            let r = crate::impact::analyze(
                root,
                &idx,
                &crate::impact::Request {
                    base: Some(&x.commit),
                    configured_base: None,
                    rev: None,
                    depth: 2,
                    sources_only: false,
                    mentions: true,
                    exact_base: true,
                },
            )?;
            let files = r.runnable_tests(root);
            Some(Sel {
                all: false,
                full: r.full_suite.clone(),
                nothing: files.is_empty() && r.full_suite.is_none() && r.uncovered.is_empty(),
                total: r.tests_total,
                crates: r
                    .packages
                    .iter()
                    .filter(|p| p.kind == "cargo" && p.changed + p.impacted > 0)
                    .filter_map(|p| p.name.clone())
                    .collect(),
                files,
            })
        }
        None => None,
    };
    let mut plan = Plan {
        since: opts.since.as_ref().map(|x| x.commit.clone()),
        base: report.base.base.clone(),
        base_sha: report.base.base_sha.clone(),
        changed: report.changed.iter().map(|c| c.path.clone()).collect(),
        selection: match (&sel.full, sel.all) {
            (_, true) => "every test (--all)".into(),
            (Some(why), _) => format!("the full suite: {why}"),
            (None, _) => format!("{} of {} test files", sel.files.len(), sel.total),
        },
        ..Default::default()
    };
    let mut wf: Vec<PathBuf> = std::fs::read_dir(root.join(".github/workflows"))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "yml" || e == "yaml"))
                .collect()
        })
        .unwrap_or_default();
    wf.sort();
    let changed = plan.changed.clone();
    // The branch pushed (a stand-in name without `/` when detached) and the branch it merges into.
    let branch = Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(root)
        .args(["symbolic-ref", "--quiet", "--short", "HEAD"])
        .stderr(Stdio::null())
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| "change".into());
    let base_name = plan
        .base
        .clone()
        .map(|b| b.rsplit('/').next().unwrap_or(&b).to_string())
        .filter(|b| !b.is_empty() && b.chars().any(|c| !c.is_ascii_hexdigit()))
        .unwrap_or_else(|| "main".into());
    for path in wf {
        let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let doc: Y = match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_yaml_ng::from_str(&t).map_err(|e| e.to_string()))
        {
            Ok(d) => d,
            Err(e) => {
                plan.not_started.push((file, format!("can't read it: {e}")));
                continue;
            }
        };
        let on = doc.get("on").or_else(|| doc.as_mapping().and_then(|m| m.get(Y::Bool(true))));
        if let Err(why) = started(on, &changed, &branch, &base_name) {
            plan.not_started.push((file, why));
            continue;
        }
        plan.workflows.push(file.clone());
        let empty = Vars::new();
        let (wenv, _) = mapping_vars(doc.get("env"), &Ctx { matrix: &empty, env: &empty, inputs: &empty, root });
        let uploaded: Vec<String> = doc
            .get("jobs")
            .and_then(Y::as_mapping)
            .into_iter()
            .flat_map(|m| m.values())
            .flat_map(|j| j.get("steps").and_then(Y::as_sequence).cloned().unwrap_or_default())
            .filter(|st| {
                let u = uses_of(st);
                u.contains("upload-artifact") || u.contains("artifacts/save")
            })
            .flat_map(|st| artifact_paths(&st))
            .collect();
        let (jobs0, left0) = (plan.jobs, plan.jobs_left_out.len());
        let cx = Cx { root, file: file.clone(), sel: &sel, inc: inc.as_ref(), opts, changed: &changed, uploaded };
        let wf = Workflow {
            doc: &doc,
            inputs: &empty,
            env: &wenv,
            defaults: run_defaults(doc.get("defaults")),
            prefix: "",
            depth: 0,
        };
        add_jobs(&cx, &wf, &mut plan);
        // Every job's `if:` is false for a pull request: GitHub shows the run as skipped.
        let left = &plan.jobs_left_out[left0..];
        if plan.jobs == jobs0
            && !left.is_empty()
            && left.iter().all(|(_, w)| w.starts_with("its condition is false") || w.starts_with("runs only"))
        {
            plan.workflows.pop();
            plan.not_started.push((
                file,
                format!(
                    "no job's condition holds for a pull request ({})",
                    left.iter().map(|(j, _)| j.as_str()).collect::<Vec<_>>().join(", ")
                ),
            ));
        }
    }
    plan.carried = plan
        .steps
        .iter()
        .filter(|s| s.skip.as_deref().is_some_and(|w| w.starts_with(CARRIED)))
        .map(|s| step_key(&s.workflow, &s.job, &s.name))
        .collect();
    // The same command in the same place runs once; copies that differ only in a Python version
    // run on one that's installed here, the newest.
    let pythons = local_pythons();
    let mut groups: BTreeMap<(String, String, String, String), Vec<usize>> = BTreeMap::new();
    for (i, s) in plan.steps.iter().enumerate().filter(|(_, s)| s.skip.is_none()) {
        let env: Vec<String> = s.env.iter().map(|(a, b)| format!("{a}={b}")).collect();
        groups
            .entry((
                s.dir.clone(),
                s.shell.clone(),
                unversioned(s.command.as_deref().unwrap_or("")),
                unversioned(&env.join(" ")),
            ))
            .or_default()
            .push(i);
    }
    for idx in groups.into_values().filter(|g| g.len() > 1) {
        let score = |i: usize| -> (bool, bool, Vec<u64>) {
            let s = &plan.steps[i];
            let text = format!(
                "{} {}",
                s.command.as_deref().unwrap_or(""),
                s.env.values().cloned().collect::<Vec<_>>().join(" ")
            );
            let v = py_versions(&text);
            (
                pythons.is_empty() || v.iter().all(|x| pythons.contains(x)),
                os_here(&s.job),
                v.iter().map(|x| x.1).collect(),
            )
        };
        let keep = *idx.iter().max_by_key(|&&i| (score(i), std::cmp::Reverse(i))).unwrap();
        let kept = plan.steps[keep].job.to_string();
        for i in idx.into_iter().filter(|&i| i != keep) {
            plan.steps[i].skip = Some(format!("the same as in {kept}"));
        }
    }
    // PyPy, when it isn't here.
    let path = std::env::var_os("PATH").unwrap_or_default();
    if !std::env::split_paths(&path).any(|d| d.join("pypy3").is_file()) {
        for s in plan
            .steps
            .iter_mut()
            .filter(|s| s.skip.is_none() && s.command.as_deref().is_some_and(|c| c.contains("pypy")))
        {
            s.skip = Some("needs PyPy, not installed here".into());
        }
    }
    // A Python the command names that isn't installed here (when any `python3.N` is).
    if !pythons.is_empty() {
        for s in plan.steps.iter_mut().filter(|s| s.skip.is_none()) {
            let named: Vec<(u64, u64)> = PYNAMED
                .captures_iter(s.command.as_deref().unwrap_or(""))
                .filter_map(|c| Some((3, c.get(1)?.as_str().parse().ok()?)))
                .collect();
            if let Some(v) = named.iter().find(|v| !pythons.contains(v)) {
                s.skip = Some(format!("needs Python {}.{}, not installed here", v.0, v.1));
            }
        }
    }
    Ok(plan)
}

static PYVER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(py|python|cp)(3)\.?(\d{1,2})\b|\b(3)\.(\d{1,2})\b").unwrap());

static PYNAMED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:py|python)3\.?(\d{1,2})\b").unwrap());

/// Python versions named in a command or its environment: `py313`, `python3.12`, `3.11`.
fn py_versions(s: &str) -> Vec<(u64, u64)> {
    PYVER
        .captures_iter(s)
        .filter_map(|c| match (c.get(2).or(c.get(4)), c.get(3).or(c.get(5))) {
            (Some(a), Some(b)) => Some((a.as_str().parse().ok()?, b.as_str().parse().ok()?)),
            _ => None,
        })
        .collect()
}

fn unversioned(s: &str) -> String {
    PYVER.replace_all(s, "py3X").into_owned()
}

/// The Pythons on PATH: each `python3.N`, and what `python3` is.
fn local_pythons() -> Vec<(u64, u64)> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut out: Vec<(u64, u64)> = (6..=20)
        .filter(|n| std::env::split_paths(&path).any(|d| d.join(format!("python3.{n}")).is_file()))
        .map(|n| (3, n))
        .collect();
    if let Ok(o) = Command::new("python3")
        .args(["-c", "import sys; print(sys.version_info[1])"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        && let Ok(n) = String::from_utf8_lossy(&o.stdout).trim().parse::<u64>()
    {
        out.push((3, n));
    }
    out.sort();
    out.dedup();
    out
}

// ---- running ----

#[derive(Debug, Clone, Serialize)]
pub struct Ran {
    /// Index into the plan's steps.
    pub step: usize,
    pub ok: bool,
    pub code: Option<i32>,
    pub secs: f64,
    pub timed_out: bool,
    pub failing_tests: Vec<String>,
    /// The failing tests and the lines that say why, as `gm ci` shows a CI failure.
    pub summary: Option<String>,
    /// A test step whose only failures were quarantined tests: it counts as passed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quarantined: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Outcome {
    pub plan: Plan,
    pub ran: Vec<Ran>,
    pub ok: bool,
    pub secs: f64,
    /// Files the steps changed here (formatters that write, generators).
    pub wrote: Vec<String>,
}

/// What earlier steps of the job wrote to `$GITHUB_ENV` and `$GITHUB_PATH`, as GitHub passes it
/// to the steps after them: `K=V` lines and `K<<EOF` blocks; directories to put first on PATH.
fn job_env(tmp: &Path, path: &str) -> Vars {
    let mut out = Vars::new();
    let text = std::fs::read_to_string(tmp.join("github_env")).unwrap_or_default();
    let mut it = text.lines();
    while let Some(l) = it.next() {
        if let Some((k, delim)) = l.split_once("<<") {
            let mut v = Vec::new();
            for x in it.by_ref() {
                if x == delim {
                    break;
                }
                v.push(x);
            }
            out.insert(k.to_string(), v.join("\n"));
        } else if let Some((k, v)) = l.split_once('=') {
            out.insert(k.to_string(), v.to_string());
        }
    }
    let dirs: Vec<String> = std::fs::read_to_string(tmp.join("github_path"))
        .unwrap_or_default()
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect();
    if !dirs.is_empty() {
        out.insert("PATH".into(), format!("{}:{path}", dirs.join(":")));
    }
    out
}

/// PATH for the steps: the project's own virtualenv first, as an activated one would be, unless
/// one is active already.
fn step_path(root: &Path) -> String {
    let path = std::env::var("PATH").unwrap_or_default();
    if std::env::var_os("VIRTUAL_ENV").is_some() {
        return path;
    }
    let venvs: Vec<String> = [".venv/bin", "venv/bin"]
        .iter()
        .map(|v| root.join(v))
        .filter(|p| p.is_dir())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    if venvs.is_empty() { path } else { format!("{}:{path}", venvs.join(":")) }
}

fn run_one(root: &Path, s: &Step, tmp: &Path, timeout: Duration) -> (Option<i32>, bool, String, f64) {
    let t = Instant::now();
    let script = clean_tree_checks(root, &s.command.clone().unwrap_or_default());
    let mut c = match s.shell.as_str() {
        "sh" => {
            let mut c = Command::new("sh");
            c.args(["-e", "-c", &format!("exec 2>&1\n{script}")]);
            c
        }
        "python" => {
            let mut c = Command::new("python3");
            c.args(["-c", &script]);
            c
        }
        _ => {
            let mut c = Command::new("bash");
            c.args(["--noprofile", "--norc", "-eo", "pipefail", "-c", &format!("exec 2>&1\n{script}")]);
            c
        }
    };
    for f in ["GITHUB_OUTPUT", "GITHUB_ENV", "GITHUB_PATH", "GITHUB_STEP_SUMMARY", "GITHUB_STATE"] {
        c.env(f, tmp.join(f.to_lowercase()));
    }
    c.current_dir(root.join(&s.dir))
        .envs(&s.env)
        .env("PATH", step_path(root))
        .envs(job_env(tmp, &step_path(root)))
        .env("CI", "true")
        .env("RUNNER_OS", runner_os())
        .env("RUNNER_TEMP", tmp)
        .env("GITHUB_WORKSPACE", root)
        .env("GITHUB_EVENT_NAME", "pull_request")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => return (None, false, format!("couldn't start {}: {e}", s.shell), 0.0),
    };
    let out = Arc::new(Mutex::new(Vec::<u8>::new()));
    let mut readers = Vec::new();
    for pipe in [
        child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
        child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let out = out.clone();
        readers.push(std::thread::spawn(move || {
            let mut pipe = pipe;
            let mut buf = [0u8; 8192];
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if let Ok(mut o) = out.lock() {
                    // Keep the first and the last 4 MiB.
                    let len = o.len();
                    if len > 8 << 20 {
                        o.drain(4 << 20..(4 << 20) + n.min(len - (4 << 20)));
                    }
                    o.extend_from_slice(&buf[..n]);
                }
            }
        }));
    }
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {}
            Err(_) => break None,
        }
        if t.elapsed() > timeout {
            timed_out = true;
            #[cfg(unix)]
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.kill();
            break child.wait().ok();
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    for r in readers {
        let _ = r.join();
    }
    let text = String::from_utf8_lossy(&out.lock().map(|o| o.clone()).unwrap_or_default()).into_owned();
    (status.and_then(|s| s.code()), timed_out, text, t.elapsed().as_secs_f64())
}

static DIFF_CHECK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bgit\s+diff((\s+--[a-z-]+)*\s+--(exit-code|quiet)\b)").unwrap());

/// `git diff --exit-code` after a formatter asks "did the step change anything?" In CI the tree
/// was clean before; here it may hold the change being verified. So it compares against a
/// snapshot of the worktree taken just before the step (`git stash create` writes the snapshot
/// as an object and changes no ref, index or file).
fn clean_tree_checks(root: &Path, script: &str) -> String {
    if !DIFF_CHECK.is_match(script) {
        return script.to_string();
    }
    let snap = Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false", "stash", "create"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "HEAD".into());
    DIFF_CHECK.replace_all(script, |c: &regex::Captures| format!("git diff{} {snap}", &c[1])).into_owned()
}

/// Changed and untracked files with their content hashes, to see what the steps wrote.
fn dirty(root: &Path) -> BTreeMap<String, String> {
    let git = crate::sysdetect::git();
    let out = Command::new(git)
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false", "status", "--porcelain=v1", "-z", "--untracked-files=all"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output();
    let Ok(out) = out else { return BTreeMap::new() };
    let mut files: Vec<String> = Vec::new();
    let text = String::from_utf8_lossy(&out.stdout);
    let mut it = text.split('\0');
    while let Some(e) = it.next() {
        if e.len() < 4 {
            continue;
        }
        files.push(e[3..].to_string());
        if e.starts_with('R') || e.starts_with('C') {
            it.next();
        }
    }
    files
        .into_iter()
        .map(|f| {
            let h = std::fs::read(root.join(&f))
                .map(|b| {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    b.hash(&mut h);
                    format!("{:x}", h.finish())
                })
                .unwrap_or_else(|_| "deleted".into());
            (f, h)
        })
        .collect()
}

/// Runs the plan's steps. `progress` gets each result as it comes.
/// With `logs`, each step's output is kept there as `<step>.log`.
pub fn run(
    root: &Path,
    plan: Plan,
    timeout: Duration,
    fail_fast: bool,
    logs: Option<&Path>,
    mut progress: impl FnMut(&Step, &Ran),
) -> Outcome {
    let t = Instant::now();
    let tmp = std::env::temp_dir().join(format!("gm-verify-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);
    let before = dirty(root);
    let mut ran = Vec::new();
    let mut ok = true;
    let mut job = String::new();
    // Flaky tests that don't block, as listed on the default branch (never the change's own list).
    let quarantine = crate::quarantine::trusted(root).0;
    for (i, s) in plan.steps.iter().enumerate().filter(|(_, s)| s.skip.is_none()) {
        // Each job starts with nothing in $GITHUB_ENV and $GITHUB_PATH.
        let this = format!("{}/{}", s.workflow, s.job);
        if this != job {
            for f in ["github_env", "github_path", "github_output", "github_state"] {
                let _ = std::fs::write(tmp.join(f), "");
            }
            job = this;
        }
        let (code, timed_out, text, secs) = run_one(root, s, &tmp, timeout);
        if let Some(d) = logs {
            let _ = std::fs::create_dir_all(d);
            let _ =
                std::fs::write(d.join(format!("{i}.log")), format!("$ {}\n{text}", s.command.as_deref().unwrap_or("")));
        }
        let passed = code == Some(0) && !timed_out;
        let mut r = Ran {
            step: i,
            ok: passed,
            code,
            secs,
            timed_out,
            failing_tests: Vec::new(),
            summary: None,
            quarantined: Vec::new(),
        };
        let cmd = s.command.clone().unwrap_or_default();
        if s.kind == "test" {
            let cwd = root.join(&s.dir);
            let rec = crate::testruns::record(root, &cwd, &cmd, &text, "gm verify");
            if let Some(run) = &rec.run {
                r.failing_tests = run.failed.clone();
            }
        }
        if !passed {
            let log = format!(
                "##[group]Run {}\n##[endgroup]\n{text}\n##[error]Process completed with exit code {}.\n",
                cmd.lines().next().unwrap_or(""),
                code.unwrap_or(-1)
            );
            let sum = crate::cifail::summarize(&log, 40);
            if r.failing_tests.is_empty() {
                r.failing_tests = sum.tests.clone();
            }
            r.summary = Some(if timed_out {
                format!("Stopped after {} s.\n{}", timeout.as_secs(), sum.text)
            } else {
                sum.text
            });
            if s.kind == "test" && !timed_out && quarantine.covers(&r.failing_tests) {
                r.ok = true;
                r.quarantined = r.failing_tests.clone();
                r.summary = Some(format!(
                    "Only quarantined tests failed, so the step counts as passed:{}",
                    quarantine.note(&r.failing_tests)
                ));
            } else if !s.may_fail {
                ok = false;
            }
        }
        progress(s, &r);
        ran.push(r);
        if !ok && fail_fast {
            break;
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    let after = dirty(root);
    let wrote: Vec<String> = after
        .iter()
        .filter(|(f, h)| before.get(*f) != Some(*h))
        .map(|(f, _)| f.clone())
        .chain(before.keys().filter(|f| !after.contains_key(*f)).cloned())
        .collect();
    Outcome { plan, ran, ok, secs: t.elapsed().as_secs_f64(), wrote }
}

// ---- output ----

fn secs(s: f64) -> String {
    if s < 60.0 { format!("{s:.1} s") } else { format!("{}m{:02}s", (s / 60.0) as u64, (s % 60.0) as u64) }
}

fn first_line(c: &str) -> String {
    let mut ls = c.lines().filter(|l| !l.trim().is_empty());
    let first: String = ls.next().unwrap_or("").trim().chars().take(110).collect();
    match ls.count() {
        0 => first,
        n => format!("{first} (+{n} line{})", if n == 1 { "" } else { "s" }),
    }
}

pub fn render_header(p: &Plan) -> String {
    let base = match (&p.base, &p.base_sha) {
        (Some(b), Some(s)) => format!("{b} ({})", &s[..s.len().min(9)]),
        (_, Some(s)) => s[..s.len().min(9)].to_string(),
        _ => "the base".into(),
    };
    format!(
        "gm verify: {} changed file{} against {base}. CI would start {} job{} in {}. Tests the change reaches: {}.\n",
        p.changed.len(),
        if p.changed.len() == 1 { "" } else { "s" },
        p.jobs,
        if p.jobs == 1 { "" } else { "s" },
        if p.workflows.is_empty() { "no workflow".to_string() } else { p.workflows.join(", ") },
        p.selection
    )
}

/// What runs, job by job, and what's left out and why.
pub fn render_plan(p: &Plan) -> String {
    let mut o = render_header(p);
    let mut job = String::new();
    for s in p.steps.iter().filter(|s| s.skip.is_none()) {
        let j = format!("{} · {}", s.workflow, s.job);
        if j != job {
            o.push_str(&format!("\n{j}\n"));
            job = j;
        }
        o.push_str(&format!(
            "  {:<5}  {}{}\n",
            s.kind,
            if s.dir.is_empty() { String::new() } else { format!("({}) ", s.dir) },
            first_line(s.command.as_deref().unwrap_or(""))
        ));
        if let Some(n) = &s.note {
            o.push_str(&format!("         {n}\n"));
        }
    }
    o.push_str(&render_left_out(p));
    o
}

pub fn render_left_out(p: &Plan) -> String {
    let mut o = String::new();
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for s in p.steps.iter() {
        if let Some(why) = &s.skip {
            let reason = why.split(" (").next().unwrap_or(why).split('@').next().unwrap_or(why).to_string();
            by.entry(reason).or_default().push(s.name.clone());
        }
    }
    if by.is_empty() && p.jobs_left_out.is_empty() && p.not_started.is_empty() {
        return o;
    }
    o.push_str("\nLeft out:\n");
    let mut by: Vec<(String, Vec<String>)> = by.into_iter().collect();
    by.sort_by_key(|a| std::cmp::Reverse(a.1.len()));
    for (why, names) in by {
        let mut uniq: Vec<String> = Vec::new();
        for n in names.iter() {
            if !uniq.contains(n) {
                uniq.push(n.clone());
            }
        }
        let shown: Vec<String> = uniq.iter().take(4).cloned().collect();
        let more = if uniq.len() > 4 { format!(", and {} more", uniq.len() - 4) } else { String::new() };
        o.push_str(&format!("  {why} ({}): {}{more}\n", names.len(), shown.join("; ")));
    }
    for (j, why) in &p.jobs_left_out {
        o.push_str(&format!("  job {j}: {why}\n"));
    }
    for (w, why) in &p.not_started {
        o.push_str(&format!("  workflow {w}: {why}\n"));
    }
    o
}

pub fn render_ran(s: &Step, r: &Ran) -> String {
    let mark = if r.ok && r.quarantined.is_empty() {
        "✓"
    } else if r.ok || s.may_fail {
        "!"
    } else {
        "✗"
    };
    let mut o = format!(
        "  {mark} {:<5}  {}{}  {}\n",
        s.kind,
        if s.dir.is_empty() { String::new() } else { format!("({}) ", s.dir) },
        first_line(s.command.as_deref().unwrap_or("")),
        secs(r.secs)
    );
    if let Some(sum) = &r.summary {
        for l in sum.lines() {
            o.push_str(&format!("      {l}\n"));
        }
        if s.may_fail {
            o.push_str("      (allowed to fail in CI: continue-on-error)\n");
        }
    }
    o
}

pub fn render_end(out: &Outcome) -> String {
    let mut o = render_left_out(&out.plan);
    if !out.wrote.is_empty() {
        o.push_str(&format!(
            "\nSteps changed {} file{} here: {}. See `git diff`.\n",
            out.wrote.len(),
            if out.wrote.len() == 1 { "" } else { "s" },
            out.wrote.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    let failed = out.ran.iter().filter(|r| !r.ok && !out.plan.steps[r.step].may_fail).count();
    let n = out.ran.len();
    o.push_str(&if n == 0 {
        "\ngm verify: nothing to run here for this change.\n".to_string()
    } else if failed == 0 {
        format!("\ngm verify: {n} step{} passed in {}.\n", if n == 1 { "" } else { "s" }, secs(out.secs))
    } else {
        format!("\ngm verify: {failed} of {n} step{} failed, in {}.\n", if n == 1 { "" } else { "s" }, secs(out.secs))
    });
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn y(s: &str) -> Y {
        serde_yaml_ng::from_str(s).unwrap()
    }

    #[test]
    fn triggers_and_paths() {
        let changed = vec!["src/a.py".to_string(), "docs/x.md".to_string()];
        let on = |s: &str| started(Some(&y(s)), &changed, "fix-1", "main");
        assert!(on("pull_request").is_ok());
        assert!(on("[push, pull_request]").is_ok());
        assert!(on("push").is_ok());
        assert!(on("{push: {branches: [main]}}").is_err());
        assert!(on("{push: {branches: ['**']}}").is_ok());
        assert!(on("{push: {tags: ['v*']}}").is_err());
        assert!(on("{pull_request: {paths: ['src/**']}}").is_ok());
        assert!(on("{pull_request: {paths: ['rust/**']}}").is_err());
        assert!(on("{pull_request: {paths: ['src/**', '!src/*.py']}}").is_err());
        assert!(on("{pull_request: {paths-ignore: ['docs/**']}}").is_ok());
        assert!(
            started(
                Some(&y("{pull_request: {paths-ignore: ['docs/**', '**.md']}}")),
                &["docs/x.md".to_string()],
                "fix-1",
                "main"
            )
            .is_err()
        );
        assert!(on("{push: {branches: [main, 'v[0-9]*']}}").is_err());
        assert!(on("{push: {branches-ignore: [main]}}").is_ok());
        assert!(on("{pull_request: {types: [labeled]}}").is_err());
        assert!(on("{pull_request: {types: [opened, synchronize, labeled]}}").is_ok());
        assert!(on("{pull_request: {branches: [release]}}").is_err());
        assert!(on("{schedule: [{cron: '0 0 * * *'}]}").is_err());
    }

    #[test]
    fn matrices_run_once_per_command_on_this_machine() {
        let c =
            combos(&y("{os: [ubuntu-latest, macos-latest, windows-latest], python-version: ['3.9', '3.13', '3.11']}"))
                .unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0]["python-version"], "3.13");
        assert!(os_here(&c[0]["os"]));
        let c = combos(&y("{features: ['', full], rust: [stable, nightly]}")).unwrap();
        assert_eq!(c.len(), 2);
        assert!(c.iter().all(|c| c["rust"] == "stable"));
        let c = combos(&y(
            "{include: [{os: ubuntu-latest, name: a}, {os: macos-latest, name: a}, {os: windows-latest, name: b}]}",
        ))
        .unwrap();
        assert_eq!(c.len(), 1, "{c:?}");
        let c = combos(&y("{name: [ubuntu-py312, macos-py313, windows-py312, plugins], include: [{name: plugins, os: ubuntu-latest}]}")).unwrap();
        assert_eq!(
            c.iter().map(|c| c["name"].as_str()).collect::<Vec<_>>(),
            if runner_os() == "Linux" {
                vec!["ubuntu-py312", "plugins"]
            } else {
                vec!["ubuntu-py312", "macos-py313", "plugins"]
            }
        );
        assert!(combos(&y("'${{ fromJson(needs.x.outputs.m) }}'")).is_err());
        let c = combos(&y("{python: ['3.12'], include: [{python: '3.12', extra: x}]}")).unwrap();
        assert_eq!(c[0]["extra"], "x");
    }

    #[test]
    fn scripts_are_sorted_by_what_they_do() {
        assert_eq!(classify("pip install -e .[test]\npip install pytest", false).0, "setup");
        let (k, s, dropped) = classify("pip install -e .\npytest -q tests", false);
        assert_eq!((k, s.as_str()), ("test", "pytest -q tests"));
        assert_eq!(dropped, vec!["pip install -e ."]);
        assert_eq!(classify("ruff check .", false).0, "check");
        assert_eq!(classify("cargo clippy --all-targets -- -D warnings", false).0, "check");
        assert_eq!(classify("cargo build --release", false).0, "build");
        assert_eq!(classify("docker build -t x .", false).0, "ci");
        assert_eq!(classify("echo \"v=1\" >> $GITHUB_OUTPUT", false).0, "setup");
        assert_eq!(classify("echo \"X=1\" >> $GITHUB_ENV", false).0, "env");
        assert_eq!(classify("python scripts/check_docs.py", false).0, "run");
        assert_eq!(classify("npm ci && npm test", false).1, "npm test");
        assert_eq!(classify("pnpm runtime set node 24 -g", false).0, "setup");
        assert_eq!(classify("corepack enable", false).0, "setup");
        assert_eq!(
            DIFF_CHECK.replace_all("pnpm format && git diff --exit-code", |c: &regex::Captures| format!(
                "git diff{} SNAP",
                &c[1]
            )),
            "pnpm format && git diff --exit-code SNAP"
        );
    }

    #[test]
    fn expressions_and_conditions() {
        let (m, e, i) = (
            Vars::from([("python-version".to_string(), "3.12".to_string()), ("os".into(), "ubuntu-latest".into())]),
            Vars::from([("FOO".to_string(), "bar".to_string())]),
            Vars::new(),
        );
        let c = Ctx { matrix: &m, env: &e, inputs: &i, root: Path::new("/r") };
        assert_eq!(
            subst("py${{ matrix.python-version }} ${{ env.FOO }} ${{ inputs.x || 'd' }}", &c).unwrap(),
            "py3.12 bar d"
        );
        assert_eq!(subst("${{ secrets.TOKEN }}", &c), Err("secrets.TOKEN".to_string()));
        assert!(condition(&y("github.event_name == 'push'"), &c).is_some());
        assert!(condition(&y("github.event_name == 'pull_request'"), &c).is_none());
        assert!(condition(&y("matrix.os == 'windows-latest'"), &c).is_some());
        assert!(condition(&y("matrix.os == 'ubuntu-latest' && needs.changes.outputs.py == 'true'"), &c).is_none());
        assert!(condition(&y("failure()"), &c).is_some());
        assert!(condition(&y("! matrix.use_coverage"), &c).is_none());
        // From prometheus, vite and pytest workflows.
        let cond = |s: &str| condition(&Y::String(s.into()), &c);
        assert!(cond("(github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v2.')) || (github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v3.'))").is_some());
        assert!(cond("!(github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v2.')) && !(github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v3.'))").is_none());
        assert!(cond("github.repository == 'vitejs/vite' && (github.event_name == 'push' || (github.event_name == 'pull_request' && contains(github.event.pull_request.labels.*.name, 'trigger: preview')))").is_some());
        assert!(cond("${{ contains(needs.*.result, 'failure') || contains(needs.*.result, 'cancelled') }}").is_some());
        assert!(
            cond("${{ !(contains(needs.*.result, 'failure')) && !(contains(needs.*.result, 'cancelled')) }}").is_none()
        );
        assert!(cond("${{ github.event.pull_request.user.login == 'dependabot[bot]' && github.repository_owner == 'prometheus' }}").is_some());
        assert!(cond("(!cancelled() && !failure())").is_none());
        assert!(cond("runner.os != 'Windows'").is_none());
        assert!(cond("secrets.TOKEN != ''").is_some());
        assert!(cond("steps.cache.outputs.cache-hit != 'true'").is_none());
        assert_eq!(eval("format('{0}-{1}', matrix.os, 'x')", &c).as_deref(), Some("ubuntu-latest-x"));
        assert!(condition(&y("matrix.use_coverage"), &c).is_some());
        assert!(condition(&y("always()"), &c).is_none());
    }

    #[test]
    fn test_commands_narrow_to_what_the_change_reaches() {
        let sel = Sel {
            all: false,
            full: None,
            files: vec!["tests/test_a.py".into(), "pkg/b/b_test.go".into(), "web/src/x.test.ts".into()],
            total: 40,
            crates: vec!["core".into()],
            nothing: false,
        };
        let root = Path::new("/nonexistent");
        let n = |s: &str, dir: &str| narrow(s, dir, root, &sel);
        assert_eq!(
            n("pytest -n auto --cov=src --cov-fail-under=90 tests", "").unwrap().0,
            "pytest -n auto tests/test_a.py"
        );
        assert_eq!(n("python -m pytest -q", "").unwrap().0, "python -m pytest -q tests/test_a.py");
        assert!(n("pytest other/", "").is_err());
        assert_eq!(n("pytest -k slow", "").unwrap().0, "pytest -k slow");
        assert_eq!(n("go test -race ./...", "").unwrap().0, "go test -race ./pkg/b");
        assert_eq!(n("go test ./...", "pkg").unwrap().0, "go test ./b");
        assert!(n("go test ./cmd/...", "").is_err());
        assert_eq!(n("cargo test --workspace --all-features", "").unwrap().0, "cargo test -p core --all-features");
        assert_eq!(n("cargo test -p core -p cli", "").unwrap().0, "cargo test -p core");
        assert!(n("cargo test -p cli", "").is_err());
        assert_eq!(n("cargo nextest run --workspace", "").unwrap().0, "cargo nextest run -p core");
        assert_eq!(n("npx vitest run", "web").unwrap().0, "npx vitest run src/x.test.ts --passWithNoTests");
        assert_eq!(n("make test", "").unwrap().0, "make test");
        assert_eq!(localize("tox run -e py313 --installpkg `find dist/*.tar.gz`"), "tox run -e py313");
        assert_eq!(py_versions("tox run -e py313-xdist; python3.10 -m x; PY=3.12"), vec![(3, 13), (3, 10), (3, 12)]);
        assert_eq!(unversioned("tox -e py313-xdist"), unversioned("tox -e py310-xdist"));
    }
}
