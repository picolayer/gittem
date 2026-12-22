//! "Ready to merge" as the repository defines it (AS16): CI passed on the pull request's last
//! commit, the reviews the team requires arrived, and every review thread is answered.
//!
//! The definition is the `ready:` section of `.gittem/project.yaml` on the pull request's base
//! branch, so a branch can't loosen it for itself. Each reviewer it names (a bot or a person)
//! says when it reviews at all (base branches, paths, drafts) and how long it takes at most:
//! a review that won't come, or didn't come in time, isn't waited for.

mod github;

use std::path::Path;

use globset::{Glob, GlobSetBuilder};
use serde::{Deserialize, Serialize};

use crate::checks::together::Touched;

pub use github::facts;

/// The `ready:` section of `.gittem/project.yaml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Definition {
    /// Reviewers whose review must arrive, when it will come at all.
    pub reviewers: Vec<Reviewer>,
    /// `answered` (default): a review thread counts once it's resolved, outdated, or someone
    /// other than whoever opened it replied last. `resolved`: only once it's resolved.
    pub threads: Threads,
    /// Whether the approval GitHub requires (branch protection) must be given (default yes).
    pub approval: bool,
    /// `required` (default): the checks branch protection requires, or every check when it
    /// requires none. `all`: every check.
    pub checks: Checks,
}

impl Default for Definition {
    fn default() -> Self {
        Definition { reviewers: Vec::new(), threads: Threads::Answered, approval: true, checks: Checks::Required }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Checks {
    #[default]
    Required,
    All,
}

/// One check on the last commit.
#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub name: String,
    pub outcome: Outcome,
    /// Branch protection requires it.
    pub required: bool,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Passed,
    Failed,
    Cancelled,
    Running,
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Threads {
    #[default]
    Answered,
    Resolved,
}

/// A reviewer the team waits for.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reviewer {
    /// Its login: `claude[bot]`, `claude` and `Claude` are the same reviewer.
    pub login: String,
    /// The base branches it reviews pull requests into (default: all).
    #[serde(default)]
    pub base: Vec<String>,
    /// It reviews only changes touching one of these paths (globs; default: any change).
    #[serde(default)]
    pub paths: Vec<String>,
    /// Whether it reviews drafts (default no).
    #[serde(default)]
    pub drafts: bool,
    /// How long after the pull request is ready for review it reviews at most: `15m`, `1h`
    /// (default `30m`). After that it isn't waited for.
    #[serde(default)]
    pub within: Option<String>,
    /// It reviews every new commit, not once per pull request: its review must be of the last
    /// commit, and `within` counts from that commit.
    #[serde(default)]
    pub every_push: bool,
}

/// What GitHub says about a pull request, as far as readiness goes. Times are seconds since 1970.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Facts {
    pub number: u64,
    pub url: String,
    pub title: String,
    pub author: String,
    /// open, draft, merged or closed.
    pub state: String,
    pub base: String,
    pub branch: String,
    pub head: String,
    /// When the last commit was made.
    pub head_at: Option<i64>,
    /// When it was last marked ready for review, else when it was opened.
    pub ready_at: Option<i64>,
    pub conflicting: bool,
    /// GitHub's merge state: CLEAN, UNSTABLE, BLOCKED, BEHIND, DIRTY, HAS_HOOKS, DRAFT or UNKNOWN.
    pub merge_state: String,
    /// APPROVED, CHANGES_REQUESTED, REVIEW_REQUIRED, or empty when GitHub requires none.
    pub review_decision: String,
    /// The last commit's checks.
    pub checks: Vec<Check>,
    /// GitHub's summary of all of them (SUCCESS, FAILURE, ERROR, PENDING, EXPECTED)…
    pub checks_rollup: String,
    /// …which says what `checks` can't when there were more than were read.
    pub checks_complete: bool,
    pub files: Vec<String>,
    /// False when the pull request changes more files than were read.
    pub files_complete: bool,
    pub reviews: Vec<Review>,
    /// Comments on the pull request itself (not on code): who and when.
    pub comments: Vec<(String, i64)>,
    pub threads: Vec<Thread>,
    /// The pull request's description.
    #[serde(skip)]
    pub body: String,
    /// `files`, with what happened to each.
    #[serde(skip)]
    pub changes: Vec<Touched>,
    /// What the base branch's `error` rules still ask of this change (see [`obligations`]).
    pub owed: Vec<String>,
    /// Worth reading before merging, without holding it up.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Review {
    pub login: String,
    /// APPROVED, CHANGES_REQUESTED, COMMENTED or DISMISSED.
    pub state: String,
    pub at: i64,
    pub commit: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Thread {
    pub resolved: bool,
    pub outdated: bool,
    pub path: String,
    pub line: Option<u64>,
    pub comments: Vec<Comment>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Comment {
    pub login: String,
    pub body: String,
    pub at: i64,
    pub url: String,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Everything the definition asks for holds.
    Ready,
    /// Something is still coming: CI running, a review due.
    Waiting,
    /// Something needs the author: CI failed, changes requested, a conflict, unanswered threads.
    Blocked,
    Merged,
    Closed,
}

/// A review thread still to answer.
#[derive(Debug, Clone, Serialize)]
pub struct OpenThread {
    pub path: String,
    pub line: Option<u64>,
    pub author: String,
    pub text: String,
    pub url: String,
}

/// What GitHub itself says about merging the pull request, next to the verdict: its merge
/// button can allow what the repository's definition of ready doesn't, and the other way round.
#[derive(Debug, Clone, Serialize)]
pub struct GitHubSays {
    /// GitHub's merge state: CLEAN, UNSTABLE, BLOCKED, BEHIND, DIRTY, HAS_HOOKS, DRAFT or UNKNOWN.
    pub merge_state: String,
    /// Whether GitHub's merge button would merge it now.
    pub can_merge: bool,
    /// What the state means for this pull request.
    pub meaning: String,
}

/// Whether a pull request is ready, and what's left.
#[derive(Debug, Clone, Serialize)]
pub struct Verdict {
    pub state: State,
    pub pr: u64,
    pub url: String,
    pub branch: String,
    pub head: String,
    /// What holds.
    pub done: Vec<String>,
    /// What's still coming.
    pub waiting: Vec<String>,
    /// What needs the author.
    pub blockers: Vec<String>,
    pub threads: Vec<OpenThread>,
    /// Reviews not waited for, and why.
    pub skipped: Vec<String>,
    /// Worth reading before merging, without holding it up.
    pub notes: Vec<String>,
    /// When to look again even if nothing else changes: the next review's deadline.
    pub recheck_at: Option<i64>,
    /// Where the definition came from.
    pub definition: String,
    /// GitHub's own merge state, and what it means here.
    pub github: Option<GitHubSays>,
}

impl Verdict {
    /// One line: the state and the first thing that explains it.
    pub fn title(&self) -> String {
        let first = |v: &[String]| v.first().cloned().unwrap_or_default();
        match self.state {
            State::Ready => format!("#{} is ready to merge", self.pr),
            State::Blocked => format!("#{} isn't ready: {}", self.pr, first(&self.blockers)),
            State::Waiting => format!("#{} isn't ready yet: waiting for {}", self.pr, self.waiting.join(", ")),
            State::Merged => format!("#{} is already merged", self.pr),
            State::Closed => format!("#{} is closed", self.pr),
        }
    }

    /// Everything after the title.
    pub fn detail(&self) -> String {
        let mut o = Vec::new();
        for b in self.blockers.iter().skip(usize::from(self.state == State::Blocked)) {
            o.push(format!("- {b}"));
        }
        for t in &self.threads {
            let at = t.line.map(|l| format!("{}:{l}", t.path)).unwrap_or_else(|| t.path.clone());
            o.push(format!("  - `{at}` ({}): {} {}", t.author, t.text, t.url));
        }
        if self.state != State::Waiting {
            for w in &self.waiting {
                o.push(format!("- still coming: {w}"));
            }
        }
        for d in &self.done {
            o.push(format!("- {d}"));
        }
        for n in &self.notes {
            o.push(format!("- look at: {n}"));
        }
        for s in &self.skipped {
            o.push(format!("- not waited for: {s}"));
        }
        if let Some(g) = &self.github {
            o.push(format!("- GitHub says `{}`: {}", g.merge_state, g.meaning));
        }
        o.push(format!("Ready means {}.", self.definition));
        o.join("\n")
    }
}

/// A login as either GitHub API writes it: `claude[bot]` in REST is `claude` in GraphQL.
pub fn same_login(a: &str, b: &str) -> bool {
    let n = |s: &str| s.trim().trim_end_matches("[bot]").to_ascii_lowercase();
    n(a) == n(b)
}

/// `15m`, `1h`, `90s`, `1h30m` in seconds.
pub fn seconds(s: &str) -> Option<i64> {
    let (mut total, mut n) = (0i64, String::new());
    for c in s.trim().chars() {
        if c.is_ascii_digit() {
            n.push(c);
            continue;
        }
        let v: i64 = n.parse().ok()?;
        n.clear();
        total += v * match c {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86_400,
            _ => return None,
        };
    }
    if !n.is_empty() {
        // A bare number is minutes.
        total += n.parse::<i64>().ok()? * 60;
    }
    (total > 0).then_some(total)
}

/// The default time a reviewer takes at most.
const WITHIN: i64 = 30 * 60;
/// CI that hasn't shown up this long after the last commit isn't coming.
const CI_SHOWS_UP: i64 = 120;

/// The copy of `base` to read rules from: the remote's first, then the local branch.
fn base_ref(root: &Path, base: &str) -> Option<String> {
    let remote = crate::branches::remote(root);
    remote.iter().map(|r| format!("{r}/{base}")).chain([base.to_string()]).find(|r| {
        crate::git::read_trimmed(root, &["rev-parse", "--verify", "--quiet", &format!("{r}^{{commit}}")]).is_some()
    })
}

/// Fill in what the rules of the base branch ask of the change and it doesn't have yet (`kind:
/// change_together` in `.gittem/checks.yaml`). An `error` rule holds the merge up; a `warn` rule,
/// or one that can't be told for sure from here, is a note.
pub fn obligations(root: &Path, f: &mut Facts) {
    let Some(r) = base_ref(root, &f.base) else { return };
    if let Some(d) = crate::dropped::cached(root, &r, &f.head) {
        f.notes.extend(d.lines());
        f.notes.extend(d.not_checked.iter().map(|why| format!("not checked whether it drops changes of `{r}`: {why}")));
    }
    let Some(yaml) = crate::git::read(root, &["show", &format!("{r}:{}", crate::checks::CONFIG_PATH)]) else { return };
    let here = crate::git::read(root, &["cat-file", "-e", &format!("{}^{{commit}}", f.head)]).is_some();
    let text = |p: &str| crate::git::read(root, &["show", &format!("{}:{p}", f.head)]);
    for (severity, what) in crate::checks::together::owed(&yaml, &f.changes, &f.body, text) {
        if severity == "error" && here && f.files_complete {
            f.owed.push(what);
        } else if !here {
            f.notes.push(format!("{what} (the last commit isn't fetched here, so an exception in it can't be seen)"));
        } else if !f.files_complete {
            f.notes.push(format!("{what} (judged on the first {} files)", f.files.len()));
        } else {
            f.notes.push(what);
        }
    }
}

/// The repository's definition, from `.gittem/project.yaml` on the base branch (the remote's copy
/// first), and a sentence saying what it asks for. A definition that doesn't parse gives the
/// default, and the sentence says why.
pub fn definition(root: &Path, base: &str) -> (Definition, String) {
    let remote = crate::branches::remote(root);
    let refs: Vec<String> = remote.iter().map(|r| format!("{r}/{base}")).chain([base.to_string()]).collect();
    for r in &refs {
        if crate::git::read_trimmed(root, &["rev-parse", "--verify", "--quiet", &format!("{r}^{{commit}}")]).is_none() {
            continue;
        }
        let Some(y) = crate::git::read(root, &["show", &format!("{r}:.gittem/project.yaml")]) else {
            return (
                Definition::default(),
                describe(&Definition::default(), &format!("the default (`{r}` has no `.gittem/project.yaml`)")),
            );
        };
        return match parse(&y) {
            Ok(Some(d)) => {
                let s = describe(&d, &format!("`ready:` in `.gittem/project.yaml` on `{r}`"));
                (d, s)
            }
            Ok(None) => (
                Definition::default(),
                describe(
                    &Definition::default(),
                    &format!("the default (no `ready:` in `.gittem/project.yaml` on `{r}`)"),
                ),
            ),
            Err(e) => (
                Definition::default(),
                describe(&Definition::default(), &format!("the default: `ready:` on `{r}` doesn't parse ({e})")),
            ),
        };
    }
    (Definition::default(), describe(&Definition::default(), &format!("the default (`{base}` isn't fetched here)")))
}

/// The `ready:` section of a project file, if it has one.
pub fn parse(yaml: &str) -> Result<Option<Definition>, String> {
    let v: serde_yaml_ng::Value = serde_yaml_ng::from_str(yaml).map_err(|e| e.to_string())?;
    let Some(r) = v.get("ready").filter(|r| !r.is_null()) else { return Ok(None) };
    let d: Definition = serde_yaml_ng::from_value(r.clone()).map_err(|e| e.to_string())?;
    for r in &d.reviewers {
        if let Some(w) = &r.within
            && seconds(w).is_none()
        {
            return Err(format!("`within: {w}` for {} isn't a duration like 15m or 1h", r.login));
        }
        for p in &r.paths {
            Glob::new(p).map_err(|e| format!("`{p}` for {}: {e}", r.login))?;
        }
    }
    Ok(Some(d))
}

fn describe(d: &Definition, from: &str) -> String {
    let mut parts = vec!["CI passed on the last commit".to_string()];
    if d.approval {
        parts.push("the approval GitHub requires".into());
    }
    for r in &d.reviewers {
        parts.push(format!("{}'s review", r.login));
    }
    parts.push(match d.threads {
        Threads::Answered => "every review thread answered".into(),
        Threads::Resolved => "every review thread resolved".into(),
    });
    format!("{}: {from}", list(&parts))
}

fn list(v: &[String]) -> String {
    match v {
        [] => String::new(),
        [a] => a.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Names in order, each once and quoted (a check can be named like a sentence: "all required
/// checks passed"), with how often it came: `` `wake` ×3, `lint` ``.
fn names<'a>(it: impl Iterator<Item = &'a str>) -> String {
    let mut seen: Vec<(&str, usize)> = Vec::new();
    for n in it {
        match seen.iter_mut().find(|(x, _)| *x == n) {
            Some((_, c)) => *c += 1,
            None => seen.push((n, 1)),
        }
    }
    seen.iter()
        .map(|(n, c)| if *c > 1 { format!("`{n}` ×{c}") } else { format!("`{n}`") })
        .collect::<Vec<_>>()
        .join(", ")
}

fn clock(secs: i64) -> String {
    let t = crate::cireport::timestamp(secs);
    format!("{} UTC", &t[11..16])
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

/// Whether the pull request is ready by `d`, at `now`.
pub fn judge(d: &Definition, f: &Facts, definition: &str, now: i64) -> Verdict {
    let mut v = Verdict {
        state: State::Waiting,
        pr: f.number,
        url: f.url.clone(),
        branch: f.branch.clone(),
        head: short(&f.head).to_string(),
        done: Vec::new(),
        waiting: Vec::new(),
        blockers: Vec::new(),
        threads: Vec::new(),
        skipped: Vec::new(),
        notes: Vec::new(),
        recheck_at: None,
        definition: definition.to_string(),
        github: None,
    };
    match f.state.as_str() {
        "merged" => {
            v.state = State::Merged;
            return v;
        }
        "closed" => {
            v.state = State::Closed;
            return v;
        }
        _ => {}
    }
    let draft = f.state == "draft";

    // CI on the last commit: the checks that count, and a word on the others.
    let any_required = f.checks.iter().any(|c| c.required);
    let every_check = d.checks == Checks::All || !any_required;
    let counts = |c: &Check| every_check || c.required;
    let named = |o: Outcome, counted: bool| {
        names(f.checks.iter().filter(|c| c.outcome == o && counts(c) == counted).map(|c| c.name.as_str()))
    };
    let (failed, running) = (named(Outcome::Failed, true), named(Outcome::Running, true));
    let counted = f.checks.iter().filter(|c| counts(c)).count();
    let which = if any_required && d.checks == Checks::Required { "required checks" } else { "checks" };
    // A cancelled check blocks only when branch protection requires it: others were usually
    // replaced by a newer run.
    let cancelled = names(
        f.checks
            .iter()
            .filter(|c| c.outcome == Outcome::Cancelled && counts(c))
            .filter(|c| !f.checks.iter().any(|o| o.name == c.name && o.outcome != Outcome::Cancelled))
            .map(|c| c.name.as_str()),
    );
    if !failed.is_empty() {
        // GitHub would merge it anyway when branch protection requires no checks: say so, and
        // why the verdict still counts them.
        let why = if f.merge_state == "UNSTABLE" && !any_required {
            format!(
                ". GitHub would still merge it (`UNSTABLE`): `{}` requires no checks, so ready counts every check{}",
                f.base,
                if d.checks == Checks::All { " (`checks: all`)" } else { "" }
            )
        } else {
            String::new()
        };
        v.blockers.push(format!("CI failed on `{}`: {failed}{why}", v.head));
    }
    if any_required && !cancelled.is_empty() && d.checks == Checks::Required {
        v.blockers.push(format!("required checks were cancelled on `{}`: {cancelled}: run them again", v.head));
    } else if !cancelled.is_empty() {
        v.skipped.push(format!("cancelled checks: {cancelled}"));
    }
    for (o, word) in [(Outcome::Failed, "failed"), (Outcome::Running, "still running")] {
        let other = named(o, false);
        if !other.is_empty() {
            v.skipped.push(format!("checks branch protection doesn't require: {other} {word}"));
        }
    }
    // Past the checks read, only GitHub's summary of all of them is known.
    let past = !f.checks_complete && failed.is_empty() && running.is_empty();
    let failed_past = past && matches!(f.checks_rollup.as_str(), "FAILURE" | "ERROR");
    if failed_past {
        let what = format!("GitHub says a check past the {} read failed on `{}`", f.checks.len(), v.head);
        if every_check {
            v.blockers.push(what);
        } else {
            v.skipped.push(format!("{what}; it may not be a required one"));
        }
    }
    if failed.is_empty() {
        if past && matches!(f.checks_rollup.as_str(), "PENDING" | "EXPECTED") {
            v.waiting.push(format!("CI (checks past the {} read still running)", f.checks.len()));
        } else if !running.is_empty() {
            v.waiting.push(format!("CI ({running} running, of {counted} {which})"));
        } else if counted > 0 && !failed_past {
            v.done.push(format!("CI passed on `{}` ({counted} {which})", v.head));
        } else if f.head_at.is_some_and(|t| now - t < CI_SHOWS_UP) {
            v.waiting.push(format!("CI to start on `{}`", v.head));
            v.recheck_at = f.head_at.map(|t| t + CI_SHOWS_UP);
        } else {
            v.done.push(format!("no CI checks on `{}`", v.head));
        }
    }

    if f.conflicting {
        v.blockers.push(format!("it conflicts with `{}`: rebase or merge it", f.base));
    } else if f.merge_state == "BEHIND" {
        v.blockers.push(format!(
            "it's behind `{}`, and branch protection requires it up to date: merge or rebase `{}` into it",
            f.base, f.base
        ));
    }
    v.github = github_says(f, any_required);
    match f.review_decision.as_str() {
        "CHANGES_REQUESTED" => v.blockers.push("changes were requested".into()),
        "REVIEW_REQUIRED" if d.approval => v.waiting.push("the approving review GitHub requires".into()),
        "APPROVED" => v.done.push("approved".into()),
        _ => {}
    }
    if draft {
        v.blockers.push(format!("it's a draft: mark it ready for review (`gh pr ready {}`)", f.number));
    }

    // Each reviewer the team waits for: due, arrived, or not coming.
    for r in &d.reviewers {
        if let Some(why) = not_coming(r, f, draft) {
            v.skipped.push(format!("{}: {why}", r.login));
            continue;
        }
        let from = if r.every_push { f.head_at.or(f.ready_at) } else { f.ready_at };
        let reviewed = f
            .reviews
            .iter()
            .filter(|x| same_login(&x.login, &r.login))
            .filter(|x| {
                if r.every_push {
                    x.commit == f.head || from.is_some_and(|t| x.at >= t)
                } else {
                    from.is_none_or(|t| x.at >= t)
                }
            })
            .max_by_key(|x| x.at);
        let commented = f.comments.iter().any(|(l, at)| same_login(l, &r.login) && from.is_none_or(|t| *at >= t));
        match reviewed {
            Some(x) if x.state == "CHANGES_REQUESTED" => {
                v.blockers.push(format!("{} requested changes at {}", r.login, clock(x.at)))
            }
            Some(x) => v.done.push(format!("{} reviewed at {}", r.login, clock(x.at))),
            None if commented => v.done.push(format!("{} commented", r.login)),
            None => {
                let within = r.within.as_deref().and_then(seconds).unwrap_or(WITHIN);
                match from.map(|t| t + within) {
                    Some(due) if now < due => {
                        v.waiting.push(format!("{}'s review (due by {})", r.login, clock(due)));
                        v.recheck_at = Some(v.recheck_at.map_or(due, |x| x.min(due)));
                    }
                    _ => v.skipped.push(format!(
                        "{}: no review in the {} after {}",
                        r.login,
                        r.within.as_deref().unwrap_or("30m"),
                        if r.every_push { "the last commit" } else { "it was ready for review" }
                    )),
                }
            }
        }
    }

    v.blockers.extend(f.owed.iter().cloned());
    v.notes = f.notes.clone();

    // Review threads.
    for t in &f.threads {
        let Some(first) = t.comments.first() else { continue };
        if t.resolved || same_login(&first.login, &f.author) {
            continue;
        }
        let answered = t.comments.last().is_some_and(|l| !same_login(&l.login, &first.login));
        if d.threads == Threads::Answered && (answered || t.outdated) {
            continue;
        }
        let text = first.body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
        let text = if text.chars().count() > 160 {
            format!("{}…", text.chars().take(159).collect::<String>())
        } else {
            text.to_string()
        };
        v.threads.push(OpenThread {
            path: t.path.clone(),
            line: t.line,
            author: first.login.clone(),
            text,
            url: first.url.clone(),
        });
    }
    if !v.threads.is_empty() {
        let n = v.threads.len();
        v.blockers.push(match d.threads {
            Threads::Answered => format!("{n} review thread{} to answer or resolve", if n == 1 { "" } else { "s" }),
            Threads::Resolved => format!("{n} review thread{} to resolve", if n == 1 { "" } else { "s" }),
        });
    }

    v.state = if !v.blockers.is_empty() {
        State::Blocked
    } else if !v.waiting.is_empty() {
        State::Waiting
    } else {
        State::Ready
    };
    v
}

/// GitHub's merge state in words, with the checks that make it what it is.
fn github_says(f: &Facts, any_required: bool) -> Option<GitHubSays> {
    let not_passing = |required: bool| {
        names(
            f.checks
                .iter()
                .filter(|c| c.required == required && matches!(c.outcome, Outcome::Failed | Outcome::Running))
                .map(|c| c.name.as_str()),
        )
    };
    let base = &f.base;
    let (can_merge, meaning) = match f.merge_state.as_str() {
        "" => return None,
        "CLEAN" => (true, "it would merge it: everything branch protection asks for holds".to_string()),
        "HAS_HOOKS" => (true, "it would merge it, once the repository's merge hooks pass".to_string()),
        "UNSTABLE" => {
            let others = not_passing(false);
            let others = if others.is_empty() { "some checks".to_string() } else { others };
            (
                true,
                if any_required {
                    format!(
                        "it would merge it: the required checks passed, and {others} failing or running aren't required"
                    )
                } else {
                    format!(
                        "it would merge it with {others} failing or running, because branch protection on `{base}` requires no checks"
                    )
                },
            )
        }
        "BLOCKED" => {
            let req = not_passing(true);
            (
                false,
                if !req.is_empty() {
                    format!("it won't merge it yet: required checks {req} haven't passed")
                } else if f.review_decision == "REVIEW_REQUIRED" {
                    "it won't merge it yet: branch protection requires an approving review".to_string()
                } else if f.review_decision == "CHANGES_REQUESTED" {
                    "it won't merge it yet: changes were requested".to_string()
                } else {
                    "it won't merge it yet: branch protection is missing something, such as a required check that hasn't reported or signed commits".to_string()
                },
            )
        }
        "BEHIND" => {
            (false, format!("it won't merge it: it's behind `{base}`, and branch protection requires it up to date"))
        }
        "DIRTY" => (false, format!("it won't merge it: it conflicts with `{base}`")),
        "DRAFT" => (false, "it won't merge a draft".to_string()),
        "UNKNOWN" => (
            false,
            "it hasn't worked out yet whether it can merge it, as after a push: ask again in a moment".to_string(),
        ),
        other => (false, format!("`{other}`")),
    };
    Some(GitHubSays { merge_state: f.merge_state.clone(), can_merge, meaning })
}

/// Why a reviewer won't review this pull request, if it won't.
fn not_coming(r: &Reviewer, f: &Facts, draft: bool) -> Option<String> {
    if draft && !r.drafts {
        return Some("it doesn't review drafts".into());
    }
    if !r.base.is_empty() && !r.base.contains(&f.base) {
        return Some(format!(
            "it reviews pull requests into {}, not `{}`",
            list(&r.base.iter().map(|b| format!("`{b}`")).collect::<Vec<_>>()),
            f.base
        ));
    }
    if !r.paths.is_empty() && f.files_complete {
        let mut b = GlobSetBuilder::new();
        for p in &r.paths {
            if let Ok(g) = Glob::new(p) {
                b.add(g);
            }
        }
        let set = b.build().ok()?;
        if !f.files.iter().any(|x| set.is_match(x)) {
            return Some(format!("the change touches none of {}", r.paths.join(", ")));
        }
    }
    None
}

#[cfg(test)]
mod tests;
