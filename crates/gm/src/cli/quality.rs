//! Commands that run the project's own tools on the code: `gm tools`, `gm diag`, `gm coverage`
//! and the affected tests of `gm test`.

use std::path::PathBuf;

use crate::{impact, index, languages_of, testruns, up};

/// `gm tools`: the project's tools, per language.
pub(crate) fn tools(repo: PathBuf, json: bool) -> anyhow::Result<()> {
    let root = repo.canonicalize()?;
    let tc = crate::toolchain::resolve(&root, &languages_of(&root));
    if json {
        println!("{}", serde_json::to_string_pretty(&tc)?);
    } else {
        for t in &tc.tools {
            let units =
                t.units.iter().map(|u| if u.is_empty() { "." } else { u.as_str() }).collect::<Vec<_>>().join(", ");
            let units = if units.len() > 60 { format!("{} folders", t.units.len()) } else { units };
            println!(
                "{:<11} {:<10} {:<13} {:<10} {:<24} {}",
                t.lang,
                t.job,
                t.tool,
                t.source,
                units,
                match &t.path {
                    Some(_) => "ok".to_string(),
                    None => format!("missing: {}", t.install),
                }
            );
        }
    }
    Ok(())
}

/// `gm diag`: the type and lint problems the change introduced.
pub(crate) fn diag(repo: PathBuf, base: Option<String>, jobs: String, json: bool) -> anyhow::Result<()> {
    let root = repo.canonicalize()?;
    let tc = crate::toolchain::resolve(&root, &languages_of(&root));
    let jobs: Vec<&str> = jobs.split(',').map(str::trim).collect();
    let r = crate::diagnostics::check(&root, &tc, base.as_deref(), &jobs)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&r)?);
    } else {
        for run in &r.runs {
            println!(
                "{} {} in {}: {} ({} ms){}",
                run.job,
                run.tool,
                if run.unit.is_empty() { "." } else { &run.unit },
                run.status,
                run.ms,
                run.detail.as_deref().map(|d| format!("\n    {}", d.replace('\n', "\n    "))).unwrap_or_default()
            );
        }
        for d in &r.new {
            println!("{}:{}:{}: {} {} {} [{}]", d.path, d.line, d.col, d.severity, d.tool, d.message, d.code);
        }
        let errors = r.new.iter().filter(|d| d.severity == "error").count();
        println!(
            "{} new problems ({errors} errors){}; {} ms",
            r.new.len(),
            if r.base.is_some() { format!(", {} already in the base", r.existing) } else { String::new() },
            r.ms
        );
    }
    if r.new.iter().any(|d| d.severity == "error") {
        std::process::exit(1);
    }
    Ok(())
}

/// `gm coverage`: the suite's coverage, the change's with --affected, or the kept runs with --history.
pub(crate) fn coverage(
    repo: PathBuf,
    affected: bool,
    base: Option<String>,
    history: bool,
    json: bool,
) -> anyhow::Result<()> {
    let root = repo.canonicalize()?;
    if history {
        let h = crate::coverage::history(&root);
        if json {
            println!("{}", serde_json::to_string_pretty(&h)?);
        } else if h.is_empty() {
            println!("No coverage kept yet: run `gm coverage`.");
        } else {
            let mut prev: Option<f64> = None;
            for p in &h {
                let d = prev.map(|x| format!("{:+.1}", p.pct - x)).unwrap_or_default();
                println!(
                    "{}  {}  {:<8} {:>6.1}% {:>6}  {} of {} lines{}",
                    crate::sysdetect::fmt_ms_date(p.at),
                    p.commit.get(..9).unwrap_or(""),
                    p.scope,
                    p.pct,
                    d,
                    p.covered,
                    p.lines,
                    if p.dirty { " (uncommitted changes)" } else { "" }
                );
                if p.scope == "full" {
                    prev = Some(p.pct);
                }
            }
        }
        return Ok(());
    }
    let tc = crate::toolchain::resolve(&root, &languages_of(&root));
    let (tests, base_commit) = if affected {
        let idx = index::CodeIndex::build(&root)?;
        let req = impact::Request {
            base: base.as_deref(),
            configured_base: None,
            rev: None,
            depth: 3,
            sources_only: false,
            mentions: true,
            exact_base: false,
            tree_index: false,
        };
        let report = impact::analyze(&root, &idx, &req)?;
        let run = crate::coverage::tests_for_patch(&root, &idx, &report);
        let sel = report.selection(&report.runnable_tests(&root));
        if sel.full_suite.is_some() {
            (None, Some(crate::diagnostics::merge_base(&root, base.as_deref())?))
        } else {
            if run.is_empty() {
                let note = report.unfollowed_note().map_or(
                    "No tests are affected by this change, so none of its lines are run by tests.".to_string(),
                    |n| format!("Found no tests for this change, but {n}."),
                );
                if json {
                    let v = serde_json::json!({ "run": null, "patch": null, "note": note });
                    println!("{}", serde_json::to_string_pretty(&v)?);
                } else {
                    println!("{note}");
                }
            }
            (Some(run), Some(crate::diagnostics::merge_base(&root, base.as_deref())?))
        }
    } else {
        (None, None)
    };
    if tests.as_ref().is_some_and(|t| t.is_empty()) {
        return Ok(());
    }
    let r = crate::coverage::run(&root, &tc, tests.as_deref());
    if !r.files.is_empty() {
        crate::coverage::store(&root, &r)?;
    }
    let patch = base_commit.as_deref().map(|b| crate::coverage::patch(&root, b, &r));
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &serde_json::json!({ "run": { "commit": r.commit, "scope": r.scope, "pct": r.pct(), "lines": r.lines, "covered": r.covered, "runs": r.runs, "ms": r.ms }, "patch": patch })
            )?
        );
        return Ok(());
    }
    for t in &r.runs {
        println!(
            "{} in {}: {} ({} ms{}){}",
            t.tool,
            if t.unit.is_empty() { "." } else { &t.unit },
            t.status,
            t.ms,
            t.exit.map(|c| format!(", exit {c}")).unwrap_or_default(),
            t.detail.as_deref().map(|d| format!("\n    {}", d.replace('\n', "\n    "))).unwrap_or_default()
        );
    }
    println!("{:.1}% of {} lines in {} files run by these tests", r.pct(), r.lines, r.files.len());
    if let Some(p) = patch {
        let pct = if p.lines == 0 { 100.0 } else { 100.0 * p.covered as f64 / p.lines as f64 };
        println!("\nYour change: {} of {} changed code lines run by tests ({pct:.0}%)", p.covered, p.lines);
        for (f, rs) in &p.uncovered {
            println!(
                "  not run: {f}:{}",
                rs.iter()
                    .map(|(a, b)| if a == b { a.to_string() } else { format!("{a}-{b}") })
                    .collect::<Vec<_>>()
                    .join(",")
            );
        }
        for f in &p.not_measured {
            println!("  no test loads {f}");
        }
        for d in p.files.iter().filter(|d| d.before.is_some()) {
            println!("  {}: {:.1}% → {:.1}%", d.path, d.before.unwrap_or(0.0), d.now);
        }
    } else if let Some(prev) = crate::coverage::history(&root).iter().rev().filter(|p| p.scope == "full").nth(1) {
        println!(
            "previous full run ({}): {:.1}% → now {:.1}% ({:+.1})",
            prev.commit.get(..9).unwrap_or(""),
            prev.pct,
            r.pct(),
            r.pct() - prev.pct
        );
    }
    Ok(())
}

/// `gm test --affected`: run the tests the change reaches, and record which failed and passed.
/// `gm deploy --affected`: the deployables the change ships in.
pub(crate) fn affected_deploys(
    repo: &std::path::Path,
    base: Option<&str>,
    rev: Option<&str>,
    depth: usize,
    json: bool,
) -> anyhow::Result<()> {
    let repo = crate::up::git_root(repo).unwrap_or(repo.to_path_buf());
    let idx = match rev.and_then(|r| impact::rev_tree(&repo, r)) {
        Some(sha) => index::CodeIndex::build_at(&repo, &sha)?,
        None => index::CodeIndex::build(&repo)?,
    };
    let req = impact::Request {
        base,
        configured_base: None,
        rev,
        depth,
        sources_only: false,
        mentions: false,
        exact_base: false,
        tree_index: true,
    };
    let report = impact::analyze(&repo, &idx, &req)?;
    let deploys = impact::deploys::of(&repo, &idx, &report);
    if json {
        println!("{}", serde_json::to_string_pretty(&deploys)?);
    } else {
        let what = match &report.rev {
            Some(r) => format!("`{r}`"),
            None => format!(
                "{} changed file(s) vs `{}`",
                report.changed.len(),
                report.base.base.as_deref().unwrap_or("the base")
            ),
        };
        println!("{what}.\n{}", impact::deploys::render(&deploys));
    }
    Ok(())
}

pub(crate) fn affected_tests(
    repo: &std::path::Path,
    base: Option<&str>,
    rev: Option<&str>,
    cmd: Option<&str>,
    depth: usize,
    plan: bool,
    json: bool,
) -> anyhow::Result<i32> {
    let t0 = std::time::Instant::now();
    // A commit that isn't what's checked out is traced through its own tree.
    let idx = match rev.and_then(|r| impact::rev_tree(repo, r)) {
        Some(sha) => index::CodeIndex::build_at(repo, &sha)?,
        None => index::CodeIndex::build(repo)?,
    };
    let index_ms = t0.elapsed().as_millis() as u64;
    let req = impact::Request {
        base,
        configured_base: None,
        rev,
        depth,
        sources_only: false,
        mentions: true,
        exact_base: false,
        tree_index: true,
    };
    let report = impact::analyze(repo, &idx, &req)?;
    let run = report.runnable_tests(repo);
    let command = report.test_command(repo, cmd);
    let sel = report.selection(&run);
    if plan && json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "selection": sel, "index_ms": index_ms, "paths": run, "command": command, "changed": report.changed.iter().map(|c| &c.path).collect::<Vec<_>>(),
                "contract_links": report.contract_links, "commands": report.commands, "plan": report.plan,
                "reasons": report.reasons, "shortlist": report.shortlist, "estimate": report.estimate,
                "infrastructure": report.infrastructure, "uncovered": report.uncovered, "unfollowed": report.unfollowed, "depth": report.depth, "further": report.further, "loaded": report.loaded, "vendored": report.vendored,
                "graph": report.graph,
            }))?
        );
        return Ok(0);
    }
    let e = &report.estimate;
    let what = match (&sel.full_suite, command.is_some()) {
        (Some(why), _) => format!("full suite: {why}"),
        (None, true) if sel.tests == 0 => {
            format!("no test files selected; {} affected package(s) run their own tests", report.plan.len())
        }
        (None, true) => format!(
            "{} of {} test files, about {} tests ({}% of the suite's){}",
            sel.tests,
            sel.tests_total,
            e.tests,
            e.percent,
            match (e.seconds, &e.seconds_from) {
                (Some(s), Some(from)) => format!(", about {} to run ({from})", crate::text::secs(s)),
                _ => String::new(),
            }
        ),
        (None, false) if !report.unfollowed.is_empty() => {
            format!("found no tests for {} changed file(s)", sel.changed_files)
        }
        (None, false) => format!("no tests affected by {} changed file(s)", sel.changed_files),
    };
    let what = if report.uncovered.is_empty() {
        what
    } else {
        format!(
            "{what}; {} changed file(s) in languages gittem doesn't select tests for (e.g. {}) need their own suite",
            report.uncovered.len(),
            report.uncovered[0]
        )
    };
    let against = match (&sel.base, &sel.base_reason) {
        (Some(b), Some(why)) => format!(" against `{b}` ({why})"),
        (Some(b), None) => format!(" against `{b}`"),
        _ => String::new(),
    };
    eprintln!("gm test: {what}{against} (index {index_ms} ms, analysis {} ms)", report.duration_ms);
    if let Some(note) = report.unfollowed_note().filter(|_| sel.full_suite.is_none()) {
        eprintln!("gm test: {note}");
    }
    if let Some(f) = report.further.as_ref().filter(|_| sel.full_suite.is_none()) {
        eprintln!("gm test: {}", f.note(report.depth));
    }
    if let Some(note) = report.loaded_note() {
        eprintln!("gm test: {note}");
    }
    if rev.is_some() {
        eprintln!("gm test: the code graph is {}", report.graph);
    }
    for p in report.plan.iter().filter(|_| sel.full_suite.is_none()) {
        let c = if p.command.len() > 100 {
            format!("{}…", &p.command[..p.command.floor_char_boundary(99)])
        } else {
            p.command.clone()
        };
        eprintln!("gm test: runs `{c}`: {}", p.why);
    }
    let sl = &report.shortlist;
    if sel.full_suite.is_none() && sl.more > 0 && !sl.commands.is_empty() {
        eprintln!("gm test: the {} most relevant, to run now (leave the other {} to CI):", sl.tests.len(), sl.more);
        for t in &sl.tests {
            eprintln!("  {}: {}", t.path, t.why);
        }
        for c in &sl.commands {
            eprintln!("  $ {c}");
        }
    }
    let Some(command) = command else { return Ok(0) };
    if plan {
        println!("{command}");
        return Ok(0);
    }
    eprintln!("gm test: {command}");
    // Shown as it runs, and kept (the last 4 MB) to record which tests failed and passed.
    let mut child = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("exec 2>&1\n{command}"))
        .current_dir(repo)
        .stdout(std::process::Stdio::piped())
        .spawn()?;
    let mut kept: Vec<u8> = Vec::new();
    if let Some(mut out) = child.stdout.take() {
        use std::io::{Read, Write};
        let mut buf = [0u8; 16384];
        let mut so = std::io::stdout();
        while let Ok(n) = out.read(&mut buf) {
            if n == 0 {
                break;
            }
            let _ = so.write_all(&buf[..n]);
            let _ = so.flush();
            kept.extend_from_slice(&buf[..n]);
            if kept.len() > 8 << 20 {
                kept.drain(..kept.len() - (4 << 20));
            }
        }
    }
    let status = child.wait()?;
    let code = status.code().unwrap_or(1);
    eprintln!("gm test: exit {code} after {:.1}s", t0.elapsed().as_secs_f64());
    if impact::found_none(&String::from_utf8_lossy(&kept)) {
        let runs: Vec<_> = report.plan.iter().filter(|p| p.command.contains("--passWithNoTests")).collect();
        let given: Vec<&str> = runs.iter().flat_map(|p| p.tests.iter().map(String::as_str)).collect();
        let which = if runs.len() > 1 { "some of these did not run" } else { "these did not run" };
        eprintln!(
            "gm test: a runner found no test in the files it was given, so {which} (its config may leave them out): {}",
            given.join(", ")
        );
    }
    let root = up::git_root(repo).unwrap_or(repo.to_path_buf());
    let r = testruns::record(&root, repo, &command, &String::from_utf8_lossy(&kept), "gm test");
    for f in &r.flaky_passed {
        eprintln!("gm test: `{}` passed, but it's flaky: {}.", f.id, f.counts());
    }
    // Whether each failure is this change's: from runs here, the base's CI (20 s at
    // most) and the flaky lists.
    if let Some(run) = r.run.as_ref().filter(|x| !x.failed.is_empty()) {
        let report = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async {
                let read =
                    crate::failures::report(&root, &root, &run.failed, &run.environment, crate::failures::Ci::Read);
                match tokio::time::timeout(std::time::Duration::from_secs(20), read).await {
                    Ok(r) => r,
                    Err(_) => crate::failures::report_now(&root, &root, &run.failed, &run.environment),
                }
            })
        });
        for l in report.render().lines() {
            eprintln!("gm test: {l}");
        }
    }
    Ok(code)
}
