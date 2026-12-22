//! GitHub Actions expressions (`${{ … }}`), answered as far as they can be on this machine: `if:`
//! conditions, and the values filled into names, scripts and inputs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{LazyLock, Mutex};

use regex::Regex;
use serde_yaml_ng::Value as Y;

use super::Vars;

static EXPR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$\{\{\s*(.*?)\s*\}\}").unwrap());

pub(super) fn runner_os() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(windows) {
        "Windows"
    } else {
        "Linux"
    }
}

pub(super) fn scalar(v: &Y) -> Option<String> {
    match v {
        Y::String(s) => Some(s.clone()),
        Y::Number(n) => Some(n.to_string()),
        Y::Bool(b) => Some(b.to_string()),
        Y::Null => Some(String::new()),
        _ => None,
    }
}

/// What the expressions gittem can answer here refer to.
pub(super) struct Ctx<'a> {
    pub(super) matrix: &'a Vars,
    pub(super) env: &'a Vars,
    pub(super) inputs: &'a Vars,
    pub(super) root: &'a Path,
    /// Values worked out here, by lowercase context path: `needs.<job>.result` and
    /// `.outputs.<name>`, `steps.<id>.outcome` and `.outputs.<name>`, the pull request's branches.
    /// `<…>.outputs.*` stands for every output not named: empty for a job or step that doesn't
    /// run, or a paths filter whose outputs are all known.
    pub(super) known: &'a Vars,
}

/// In `Ctx::known`: nothing is assumed about the run beyond what `known` holds.
pub(super) const ONLY_KNOWN: &str = "*only-known*";
/// With [`ONLY_KNOWN`]: whether the pull request was merged.
pub(super) const MERGED: &str = "*merged*";

/// Keys of a `pull_request` event's payload when a branch is pushed to (`synchronize`). Every
/// other `github.event.<key>` (`schedule`, `inputs`, `workflow_run`, `release`, …) is null.
const PR_EVENT_KEYS: &[&str] = &[
    "action",
    "number",
    "pull_request",
    "repository",
    "sender",
    "organization",
    "installation",
    "enterprise",
    "before",
    "after",
];

/// A value worked out for this run (`Ctx::known`).
fn known(id: &str, c: &Ctx) -> Option<V> {
    if c.known.is_empty() {
        return None;
    }
    let id = id.to_lowercase();
    if let Some(v) = c.known.get(&id) {
        return Some(V::S(v.clone()));
    }
    if id == "needs.*.result" {
        let rs: Vec<V> = c
            .known
            .iter()
            .filter(|(k, _)| k.starts_with("needs.") && k.ends_with(".result") && k.matches('.').count() == 2)
            .map(|(_, v)| V::S(v.clone()))
            .collect();
        return (!rs.is_empty()).then_some(V::Arr(rs));
    }
    let at = id.find(".outputs.")?;
    c.known.get(&format!("{}.outputs.*", &id[..at])).map(|v| V::S(v.clone()))
}

// GitHub's expression language, as far as it can be answered on this machine. The run is a
// push to an open pull request with no labels, from a branch of the repository (from a fork when
// this clone has an `upstream` other than `origin`). CI's secrets aren't here, and steps that need
// them don't run. Other events' payloads (a schedule, a dispatch's inputs) are null. Jobs a job
// needs passed, unless they don't run; their outputs, and those of earlier steps, are known when
// a path filter computes them. What can't be known here is Unknown, and so is everything computed
// from it, except where `&&`, `||` or a comparison settles it.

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

/// `owner/name` of the repository's GitHub remote (`upstream`, else `origin`), and whether this
/// clone works from a fork of it (an `upstream` other than `origin`).
fn repo_slug(root: &Path) -> (Option<String>, bool) {
    type Slugs = BTreeMap<PathBuf, (Option<String>, bool)>;
    static SLUGS: LazyLock<Mutex<Slugs>> = LazyLock::new(Default::default);
    if let Some(s) = SLUGS.lock().ok().and_then(|m| m.get(root).cloned()) {
        return s;
    }
    let of = |r: &str| {
        let o = crate::git::read_command(root).args(["remote", "get-url", r]).stderr(Stdio::null()).output().ok()?;
        let url = String::from_utf8_lossy(&o.stdout).trim().trim_end_matches(".git").to_string();
        let rest = url.split("github.com").nth(1)?.trim_start_matches([':', '/']).to_string();
        (rest.matches('/').count() == 1).then_some(rest)
    };
    let (upstream, origin) = (of("upstream"), of("origin"));
    let fork = matches!((&upstream, &origin), (Some(u), Some(o)) if u != o);
    let s = (upstream.or(origin), fork);
    if let Ok(mut m) = SLUGS.lock() {
        m.insert(root.to_path_buf(), s.clone());
    }
    s
}

/// What a context path is here.
fn lookup(id: &str, c: &Ctx) -> V {
    if let Some(v) = known(id, c) {
        return v;
    }
    let (head, rest) = id.split_once('.').unwrap_or((id, ""));
    if c.known.contains_key(ONLY_KNOWN) && !matches!(head, "true" | "false" | "null") {
        return match (id, c.known.get(MERGED)) {
            ("github.event.pull_request.merged", Some(m)) => V::B(m == "true"),
            _ => V::Unknown,
        };
    }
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
            let (slug, fork) = repo_slug(c.root);
            match rest {
                "event_name" => s("pull_request"),
                "ref" => s("refs/pull/1/merge"),
                "ref_type" => s("branch"),
                "server_url" => s("https://github.com"),
                "api_url" => s("https://api.github.com"),
                "graphql_url" => s("https://api.github.com/graphql"),
                "workspace" => s(&c.root.to_string_lossy()),
                "repository" => slug.clone().map(|x| s(&x)).unwrap_or(V::Unknown),
                "repository_owner" => slug.and_then(|x| x.split('/').next().map(s)).unwrap_or(V::Unknown),
                "event.action" => s("synchronize"),
                "event.pull_request.draft" | "event.pull_request.merged" => V::B(false),
                "event.pull_request.state" => s("open"),
                // A pull request from a branch of the repository itself, or from a fork when this
                // clone works from one.
                "event.pull_request.head.repo.fork" => V::B(fork),
                "event.pull_request.head.repo.full_name" if fork => s("a-fork/of-this"),
                "event.pull_request.head.repo.full_name" => slug.map(|x| s(&x)).unwrap_or(V::Unknown),
                "actor" | "triggering_actor" | "event.pull_request.user.login" | "event.sender.login" => {
                    s("a-contributor")
                }
                r if r.ends_with("labels.*.name") || r.ends_with("labels") => V::Arr(Vec::new()),
                // Another event's payload (a schedule's cron, a dispatch's inputs): not this one's.
                r if r
                    .strip_prefix("event.")
                    .is_some_and(|k| !PR_EVENT_KEYS.contains(&k.split('.').next().unwrap_or(k))) =>
                {
                    V::Null
                }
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
    /// The context paths that couldn't be known here.
    unknown: Vec<String>,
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
            Tok::Id(id) => {
                let v = lookup(&id, self.c);
                if v == V::Unknown && !self.unknown.contains(&id) {
                    self.unknown.push(id);
                }
                Some(v)
            }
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
        "fromjson" => {
            match a.first().and_then(V::text).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
                Some(j) => from_json(&j),
                None => V::Unknown,
            }
        }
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

fn from_json(j: &serde_json::Value) -> V {
    use serde_json::Value as J;
    match j {
        J::Null => V::Null,
        J::Bool(b) => V::B(*b),
        J::Number(n) => n.as_f64().map(V::N).unwrap_or(V::Unknown),
        J::String(s) => V::S(s.clone()),
        J::Array(a) => V::Arr(a.iter().map(from_json).collect()),
        J::Object(_) => V::Unknown,
    }
}

/// An expression's value here; Unknown when it can't be answered outside CI.
fn evaluate(e: &str, c: &Ctx) -> V {
    evaluate_why(e, c).0
}

/// An expression's value here, and the context paths it read that can't be known here.
fn evaluate_why(e: &str, c: &Ctx) -> (V, Vec<String>) {
    let Some(t) = tokens(e) else { return (V::Unknown, Vec::new()) };
    let mut p = Parser { t, i: 0, c, unknown: Vec::new() };
    match p.or() {
        Some(v) if p.i == p.t.len() => (v, p.unknown),
        _ => (V::Unknown, p.unknown),
    }
}

/// One expression's value as text, when it can be known outside CI.
fn eval(e: &str, c: &Ctx) -> Option<String> {
    evaluate(e, c).text()
}

/// `s` with its `${{ … }}` filled in; Err with the first that can't be known here.
pub(super) fn subst(s: &str, c: &Ctx) -> Result<String, String> {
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

/// What an `if:` means for a pull request's run.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Decision {
    Runs,
    /// False for a pull request: CI skips it too.
    Skipped(String),
    /// It needs CI's secrets: CI runs it, but not here.
    LeftOut(String),
    /// It depends on what only CI works out (these context paths).
    Undecided(Vec<String>),
}

fn cond_text(cond: &Y) -> Option<String> {
    let raw = scalar(cond)?;
    let e = raw.trim();
    Some(e.strip_prefix("${{").and_then(|x| x.strip_suffix("}}")).unwrap_or(e).trim().replace('"', "'"))
}

/// Whether an `if:` calls `always()`, `failure()` or `cancelled()`: such a job runs (or is
/// decided) even when a job it needs was skipped.
pub(super) fn uses_status(cond: Option<&Y>) -> bool {
    cond.and_then(cond_text).is_some_and(|e| {
        let e = e.to_lowercase().replace(' ', "");
        ["always()", "failure()", "cancelled()"].iter().any(|f| e.contains(f))
    })
}

/// What an `if:` means for a pull request's run, here.
pub(super) fn decide(cond: &Y, c: &Ctx) -> Decision {
    let Some(e) = cond_text(cond) else { return Decision::Runs };
    let short: String = e.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
    let (v, unknown) = evaluate_why(&e, c);
    match v.truthy() {
        Some(true) => Decision::Runs,
        Some(false) if e.contains("failure()") || e.contains("cancelled()") => {
            Decision::Skipped("runs only after a failure".into())
        }
        Some(false) if e.contains("labels") => Decision::Skipped(format!("runs only with a label ({short})")),
        Some(false) if e.contains("refs/tags") => Decision::Skipped(format!("runs only on tags ({short})")),
        Some(false) => Decision::Skipped(format!("its condition is false here ({short})")),
        // Can't tell here: it runs, unless it's about secrets, which aren't here.
        None if e.contains("secrets.") => Decision::LeftOut(format!("needs CI's secrets ({short})")),
        None => Decision::Undecided(unknown),
    }
}

/// Why an `if:` keeps this out of a pull request's run here, when it does.
pub(super) fn condition(cond: &Y, c: &Ctx) -> Option<String> {
    match decide(cond, c) {
        Decision::Skipped(why) | Decision::LeftOut(why) => Some(why),
        Decision::Runs | Decision::Undecided(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::verify::yaml as y;

    #[test]
    fn expressions_and_conditions() {
        let (m, e, i) = (
            Vars::from([("python-version".to_string(), "3.12".to_string()), ("os".into(), "ubuntu-latest".into())]),
            Vars::from([("FOO".to_string(), "bar".to_string())]),
            Vars::new(),
        );
        let k = Vars::new();
        let c = Ctx { matrix: &m, env: &e, inputs: &i, root: Path::new("/r"), known: &k };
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
}
