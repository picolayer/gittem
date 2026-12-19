//! The plan, the steps as they run, and the outcome, as text.

use std::collections::BTreeMap;

use crate::text::secs;

use super::{Outcome, Plan, Ran, Step};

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
    let base = match &p.base_reason {
        Some(why) => format!("{base}, {why}"),
        None => base,
    };
    let undecided = match p.undecided.len() {
        0 => String::new(),
        n => format!(" ({n} of them only if what CI works out says so; they run here)"),
    };
    format!(
        "gm verify: {} changed file{} against {base}. CI would start {} job{} in {}{undecided}. Tests the change reaches: {}.\n",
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
            // A matrix copy is named `job (values)`; a called workflow's jobs `caller / job`.
            if let Some((_, what)) =
                p.undecided.iter().find(|(u, _)| s.job == *u || s.job.starts_with(&format!("{u} ")))
            {
                o.push_str(&format!("  CI may skip it: it runs only if {what} says so\n"));
            }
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
