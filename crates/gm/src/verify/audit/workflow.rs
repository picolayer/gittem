//! Mistakes inside one workflow file: untrusted text in scripts, jobs that never run, gates that
//! pass when a job failed, and tools used before they're installed.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_yaml_ng::Value as Y;

use super::super::Vars;
use super::super::classify::lines;
use super::super::expr::{Ctx, Decision, MERGED, ONLY_KNOWN, decide, scalar, uses_status};
use super::super::jobs::uses_of;
use super::super::triggers::strings;
use super::{File, Finding, steps};

static EXPR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)\$\{\{(.*?)\}\}").unwrap());
/// Text that whoever opens the pull request or issue, or writes the comment, chooses.
static UNTRUSTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)\bgithub\.(
            head_ref
          | event\.(issue|pull_request|discussion)\.(title|body)
          | event\.pull_request\.head\.(ref|label|repo\.default_branch)
          | event\.(comment|review|review_comment)\.body
          | event\.pages\.\*?\S*\.page_name
          | event\.(commits\.\S+|head_commit|workflow_run\.head_commit)\.(message|author\.(email|name))
          | event\.workflow_run\.(head_branch|display_title|head_repository\.description)
        )\b",
    )
    .unwrap()
});
/// Parts of an expression that give true or false, whatever the text in them is.
static TESTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(contains|startsWith|endsWith|hashFiles)\([^()]*\)|[\w.*'-]+\s*[!=]=\s*[\w.*'/-]+").unwrap()
});

/// Variables set from untrusted text, with what it is.
type Tainted = Vec<(String, String)>;

/// The untrusted path an expression puts into the text around it, when it does.
fn untrusted(expr: &str, tainted: &[(String, String)]) -> Option<String> {
    let e = TESTS.replace_all(expr, " ");
    if let Some(m) = UNTRUSTED.find(&e) {
        return Some(m.as_str().to_string());
    }
    let from = |(k, _): &&(String, String)| {
        e.split(|c: char| !(c.is_alphanumeric() || "._-".contains(c))).any(|w| w == format!("env.{k}"))
    };
    tainted.iter().find(from).map(|(k, v)| format!("env.{k}, which is {v}"))
}

/// Whether a finding of another linter about `what`, for the script at `line`, holds: it also
/// names comparisons, which give true or false.
pub(super) fn goes_into_script(text: &str, line: usize, what: &str) -> bool {
    let near: Vec<&str> = text.lines().skip(line.saturating_sub(1)).take(40).collect();
    !UNTRUSTED.is_match(what)
        || EXPR.captures_iter(&near.join("\n")).any(|c| untrusted(&c[1], &[]).is_some_and(|u| u == what))
}

/// A pull request's or an issue's own text as `${{ … }}` in a script: whoever writes it runs
/// commands in the job.
pub(super) fn injection(f: &File, found: &mut Vec<Finding>) {
    let env_of = |v: Option<&Y>, out: &mut Tainted| {
        for (k, v) in v.and_then(Y::as_mapping).into_iter().flatten() {
            let (Some(k), Some(v)) = (scalar(k), scalar(v)) else { continue };
            out.retain(|(n, _)| *n != k);
            if let Some(what) = EXPR.captures_iter(&v).find_map(|c| untrusted(&c[1], &[])) {
                out.push((k, what));
            }
        }
    };
    let mut top = Vec::new();
    env_of(f.doc.get("env"), &mut top);
    let composite = f.doc.get("runs").and_then(|r| r.get("steps")).and_then(Y::as_sequence);
    let mut groups: Vec<(Tainted, &[Y])> = vec![(top.clone(), composite.map(Vec::as_slice).unwrap_or_default())];
    for (_, job) in f.jobs() {
        let mut env = top.clone();
        env_of(job.get("env"), &mut env);
        groups.push((env, steps(job)));
    }
    let mut seen = HashSet::new();
    for (env, steps) in groups {
        for st in steps {
            let mut env = env.clone();
            env_of(st.get("env"), &mut env);
            let github_script = uses_of(st).starts_with("actions/github-script");
            let script = match st.get("run").and_then(scalar) {
                Some(r) => r,
                None if github_script => {
                    st.get("with").and_then(|w| w.get("script")).and_then(scalar).unwrap_or_default()
                }
                None => continue,
            };
            for c in EXPR.captures_iter(&script) {
                let Some(what) = untrusted(&c[1], &env) else { continue };
                // The same expression in a script further down is found on its own line.
                let whole = &c[0];
                for (i, l) in f.text.lines().enumerate() {
                    if !l.contains(whole.lines().next().unwrap_or(whole))
                        || !in_script(&f.text, i, &script)
                        || !seen.insert((i, whole.to_string()))
                    {
                        continue;
                    }
                    let via = if github_script { "process.env.TEXT" } else { "\"$TEXT\"" };
                    found.push(f.finding(
                        "injection",
                        i + 1,
                        &what,
                        format!("`{}` goes into the script as code: whoever writes it can run commands in this job. Pass it through `env:` (`TEXT: {whole}`) and use `{via}`.", whole.trim()),
                    ));
                }
            }
        }
    }
}

/// Whether line `i` of a file is part of `script`: its text is a line of it, or the `run:` itself.
fn in_script(text: &str, i: usize, script: &str) -> bool {
    let l = text.lines().nth(i).unwrap_or("").trim();
    let l = l.trim_start_matches("- ").trim_start_matches("run:").trim_start_matches("script:").trim();
    let bare = l.trim_matches(['"', '\'']);
    script.lines().any(|s| s.trim() == l || s.trim() == bare)
}

/// One way a workflow starts, as conditions see it.
fn scenarios(f: &File) -> Vec<Vars> {
    let mut out = Vec::new();
    for ev in f.events() {
        // The caller's event, which this file doesn't name.
        if ev == "workflow_call" {
            return Vec::new();
        }
        let base = Vars::from([(ONLY_KNOWN.to_string(), String::new()), ("github.event_name".into(), ev.clone())]);
        let types = strings(f.on().and_then(|o| o.get(ev.as_str())).and_then(|c| c.get("types")));
        let pr = ev.starts_with("pull_request") && !ev.starts_with("pull_request_review");
        let types = match types {
            Some(t) => t,
            None if pr => ["opened", "synchronize", "reopened"].map(String::from).to_vec(),
            None => {
                out.push(base);
                continue;
            }
        };
        for t in types {
            let mut s = base.clone();
            s.insert("github.event.action".into(), t.clone());
            if pr {
                for merged in if t == "closed" { &["true", "false"][..] } else { &["false"][..] } {
                    s.insert(MERGED.into(), merged.to_string());
                    out.push(s.clone());
                }
            } else {
                out.push(s);
            }
        }
    }
    out
}

/// Jobs that need a job which is skipped every time their own condition holds: they're skipped
/// too, and the run is green.
pub(super) fn never_runs(f: &File, root: &Path, found: &mut Vec<Finding>) {
    let (jobs, ways) = (f.jobs(), scenarios(f));
    if ways.is_empty() {
        return;
    }
    let empty = Vars::new();
    // By scenario: the jobs whose own condition is false, and all that are skipped because of it.
    let mut own_false: Vec<HashSet<&str>> = Vec::new();
    let mut skipped: Vec<HashSet<&str>> = Vec::new();
    for known in &ways {
        let ctx = Ctx { matrix: &empty, env: &empty, inputs: &empty, root, known };
        let no: HashSet<&str> = jobs
            .iter()
            .filter(|(_, j)| {
                !uses_status(j.get("if"))
                    && j.get("if").is_some_and(|c| matches!(decide(c, &ctx), Decision::Skipped(_)))
            })
            .map(|(id, _)| id.as_str())
            .collect();
        let mut out = no.clone();
        loop {
            let more: Vec<&str> = jobs
                .iter()
                .filter(|(id, j)| !out.contains(id.as_str()) && !uses_status(j.get("if")))
                .filter(|(_, j)| strings(j.get("needs")).unwrap_or_default().iter().any(|n| out.contains(n.as_str())))
                .map(|(id, _)| id.as_str())
                .collect();
            if more.is_empty() {
                break;
            }
            out.extend(more);
        }
        own_false.push(no);
        skipped.push(out);
    }
    let never: Vec<&str> = jobs
        .iter()
        .map(|(id, _)| id.as_str())
        .filter(|id| skipped.iter().all(|s| s.contains(id)) && own_false.iter().any(|s| !s.contains(id)))
        .collect();
    for (id, job) in jobs.iter().filter(|(id, _)| never.contains(&id.as_str())) {
        let needs = strings(job.get("needs")).unwrap_or_default();
        // Named once, at the first job of a chain.
        if needs.iter().any(|n| never.contains(&n.as_str())) {
            continue;
        }
        let at = own_false.iter().position(|s| !s.contains(id.as_str())).unwrap_or(0);
        let Some(need) = needs.iter().find(|n| skipped[at].contains(n.as_str())) else { continue };
        found.push(f.finding(
            "never-runs",
            f.job_line(id),
            id,
            format!("the job `{id}` never runs: it needs `{need}`, which is skipped whenever `{id}`'s own condition holds, and a job whose need is skipped is skipped too. Drop the need, or start its condition with `!cancelled() &&` (`always()` runs it even after a cancel)."),
        ));
    }
}

static FAILS_ON_SKIPPED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"contains\([^)]*['\x22]skipped['\x22]\s*\)|==\s*['\x22]skipped['\x22]\s*(\]\]?|\))?\s*(;\s*then|&&)\s*(echo[^;]*;\s*)?exit 1").unwrap()
});

/// The jobs a gate lets pass when they were skipped; None when it fails on them.
fn lets_skipped(job: &Y, needs: &[String]) -> Option<Vec<String>> {
    if let Some(st) = steps(job).iter().find(|s| uses_of(s).contains("alls-green")) {
        let ok = st.get("with").and_then(|w| w.get("allowed-skips")).and_then(scalar).unwrap_or_default();
        let named = |n: &&String| {
            ok.contains("toJSON(needs)")
                || ok.split(|c: char| !(c.is_alphanumeric() || "-_".contains(c))).any(|w| w == n.as_str())
        };
        let of: Vec<String> = needs.iter().filter(named).cloned().collect();
        return (!of.is_empty()).then_some(of);
    }
    let mut text = job.get("if").and_then(scalar).unwrap_or_default();
    for st in steps(job) {
        for k in ["run", "if"] {
            text.push('\n');
            text.push_str(&st.get(k).and_then(scalar).unwrap_or_default());
        }
        for v in st.get("env").and_then(Y::as_mapping).into_iter().flat_map(|m| m.values()) {
            text.push('\n');
            text.push_str(&scalar(v).unwrap_or_default());
        }
    }
    let reads = text.contains(".result") || text.contains("toJSON(needs)") || text.contains("toJson(needs)");
    let quiet = text.contains("skipped") && !FAILS_ON_SKIPPED.is_match(&text);
    let only_failure = text.contains("failure") && !text.contains("success") && !text.contains("skipped");
    (reads && (quiet || only_failure)).then(|| needs.to_vec())
}

/// Gates that pass although a job failed: one that takes a skipped job for a success without
/// needing the job whose failure skipped it, and one that is itself skipped.
pub(super) fn weak_gates(f: &File, found: &mut Vec<Finding>) {
    let jobs = f.jobs();
    let get = |id: &str| jobs.iter().find(|(i, _)| i == id).map(|(_, j)| *j);
    let needs_of = |j: &Y| strings(j.get("needs")).unwrap_or_default();
    if !f.events().iter().any(|e| e.starts_with("pull_request") || e == "merge_group") {
        return;
    }
    for (id, job) in &jobs {
        let needs = needs_of(job);
        if needs.is_empty() || jobs.iter().any(|(_, j)| needs_of(j).contains(id)) {
            continue;
        }
        let line = f.job_line(id);
        if !uses_status(job.get("if")) {
            let says_only = !steps(job).is_empty()
                && steps(job).iter().all(|s| {
                    s.get("run").and_then(scalar).is_some_and(|r| {
                        lines(&r)
                            .iter()
                            .flatten()
                            .all(|c| matches!(c.split_whitespace().next(), Some("echo" | "true" | "exit" | ":")))
                    })
                });
            if needs.len() > 1 && says_only && job.get("if").is_none() {
                found.push(f.finding(
                    "weak-gate",
                    line,
                    id,
                    format!("the job `{id}` only says that the jobs it needs passed. When one fails, `{id}` is skipped, and a required check that was skipped counts as passed. Run it with `if: always()` and fail unless every result is `success`."),
                ));
            }
            continue;
        }
        let Some(passes) = lets_skipped(job, &needs) else { continue };
        // Jobs whose failure skips one of those, and that the gate doesn't look at.
        let mut unseen: BTreeSet<String> = BTreeSet::new();
        let mut through: BTreeSet<String> = BTreeSet::new();
        for start in &passes {
            let mut todo = vec![start.clone()];
            let mut seen = HashSet::new();
            while let Some(n) = todo.pop() {
                let Some(j) = get(&n).filter(|j| !uses_status(j.get("if"))) else { continue };
                for up in needs_of(j) {
                    if !needs.contains(&up) {
                        through.insert(start.clone());
                        unseen.insert(up.clone());
                    }
                    if seen.insert(up.clone()) {
                        todo.push(up);
                    }
                }
            }
        }
        if !unseen.is_empty() {
            let names = |s: &BTreeSet<String>| s.iter().map(|x| format!("`{x}`")).collect::<Vec<_>>().join(", ");
            found.push(f.finding(
                "weak-gate",
                line,
                id,
                format!("the gate `{id}` can pass when {} fails: {} {} skipped then, `{id}` takes skipped for passed, and it doesn't need {0} itself. Add {0} to its `needs:`.", names(&unseen), names(&through), if through.len() == 1 { "is" } else { "are" }),
            ));
        }
    }
}

/// Tools that GitHub's runners don't come with.
const NOT_THERE: &[&str] = &[
    "uv",
    "uvx",
    "pnpm",
    "poetry",
    "bun",
    "bunx",
    "deno",
    "just",
    "golangci-lint",
    "pdm",
    "goreleaser",
    "cosign",
    "flyctl",
    "wrangler",
];

/// A step that uses a tool nothing before it installs, in a job that no pull request or push
/// exercises: it fails the first time the schedule comes round.
pub(super) fn missing_tools(f: &File, found: &mut Vec<Finding>) {
    let events = f.events();
    if events
        .iter()
        .any(|e| e.starts_with("pull_request") || matches!(e.as_str(), "push" | "merge_group" | "workflow_call"))
    {
        return;
    }
    for (id, job) in f.jobs() {
        let on = scalar(job.get("runs-on").unwrap_or(&Y::Null)).unwrap_or_default();
        let github = ["ubuntu-", "macos-", "windows-"].iter().any(|p| on.starts_with(p));
        if !github || job.get("container").is_some() {
            continue;
        }
        let mut before = String::new();
        for st in steps(job) {
            let uses = uses_of(st);
            // Any action of the repository's own, or one that installs whatever is asked of it.
            if uses.starts_with("./")
                || ["mise", "devbox", "nix", "hermit", "asdf", "devcontainer", "pixi"].iter().any(|t| uses.contains(t))
            {
                break;
            }
            let run = st.get("run").and_then(scalar).unwrap_or_default();
            let with = st.get("with").map(|w| serde_yaml_ng::to_string(w).unwrap_or_default()).unwrap_or_default();
            let caches = st
                .get("with")
                .and_then(|w| w.get("cache"))
                .and_then(scalar)
                .filter(|_| uses.starts_with("actions/setup-"));
            let mut missing = caches.filter(|c| {
                matches!(c.as_str(), "pnpm" | "poetry") && !before.contains(c.as_str()) && !before.contains("corepack")
            });
            for cmd in lines(&run).iter().flatten() {
                let mut words = cmd
                    .split_whitespace()
                    .skip_while(|w| w.contains('=') || matches!(*w, "sudo" | "time" | "if" | "!"));
                let Some(tool) = words.next().filter(|t| NOT_THERE.contains(t)) else {
                    before.push_str(&cmd.to_lowercase());
                    before.push('\n');
                    continue;
                };
                let family = tool.trim_end_matches('x');
                let there = before.contains(family) || (tool == "pnpm" && before.contains("corepack"));
                if missing.is_none() && !there {
                    missing = Some(tool.to_string());
                }
            }
            if let Some(tool) = missing {
                let line = f.line(run.lines().find(|l| l.contains(&tool)).unwrap_or(&format!("cache: {tool}")));
                found.push(f.finding(
                    "missing-tool",
                    line,
                    &tool,
                    format!("the job `{id}` uses `{tool}` before anything installs it, and GitHub's runners don't come with it. No pull request runs this workflow, so it fails when it's next started. Install it in a step before this one."),
                ));
                break;
            }
            before.push_str(&format!("{uses}\n{}\n", with.to_lowercase()));
        }
    }
}
