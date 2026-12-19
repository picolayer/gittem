//! `gm failures`: whether failing tests are the change's (AS12), and running them on the base.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::failures::{self, Base, Ci, Label};

pub(crate) async fn run(
    tests: Vec<String>,
    repo: PathBuf,
    baseline: bool,
    timeout: u64,
    offline: bool,
    json: bool,
) -> anyhow::Result<i32> {
    let root = crate::up::git_root(&repo).unwrap_or(repo);
    let ci = if offline { Ci::Skip } else { Ci::Read };
    let last = failures::last_failing_run(&root);
    let (failing, environment): (Vec<String>, BTreeMap<String, String>) = match (&last, tests.is_empty()) {
        (Some(r), true) => (r.failed.clone(), r.environment.clone()),
        (None, true) => {
            let none = "No failing tests recorded on this code. Pass test ids, or run the tests first: `gm test --affected`, or your own test command through the context hooks.";
            if json {
                println!("{}", serde_json::json!({ "failures": [], "notes": [none] }));
            } else {
                println!("{none}");
            }
            return Ok(0);
        }
        (_, false) => {
            let env = last
                .as_ref()
                .map(|r| {
                    r.environment
                        .iter()
                        .filter(|(t, _)| tests.contains(t))
                        .map(|(t, w)| (t.clone(), w.clone()))
                        .collect()
                })
                .unwrap_or_default();
            (tests, env)
        }
    };
    let mut report = failures::report(&root, &root, &failing, &environment, ci).await;
    if baseline {
        // What nothing labels yet, or only CI does: CI may not run the test, and may run it
        // elsewhere than this machine.
        let todo: Vec<String> = report
            .failures
            .iter()
            .filter(|f| f.label == Label::Unknown || f.url.is_some() && f.label == Label::Introduced)
            .map(|f| f.test.clone())
            .collect();
        if todo.is_empty() {
            eprintln!(
                "gm failures: every failing test already has a label from runs or CI; nothing to run on the base"
            );
        } else {
            let base = Base::of(&root).ok_or_else(|| anyhow::anyhow!("no base to run them on"))?;
            // The newest run that failed them: its command runs them again.
            let from = crate::testruns::runs(&root)
                .into_iter()
                .rev()
                .find(|r| todo.iter().any(|t| r.failed.contains(t)) && r.source != failures::BASELINE)
                .ok_or_else(|| {
                    anyhow::anyhow!("no recorded run failed these tests, so there's no command to run them with")
                })?;
            eprintln!(
                "gm failures: running {} on the base commit `{}` of `{}`, in a snapshot outside this checkout",
                if todo.len() == 1 { format!("`{}`", todo[0]) } else { format!("{} tests", todo.len()) },
                &base.commit[..base.commit.len().min(7)],
                base.name
            );
            let (b, f, t) = (base.clone(), from.clone(), todo.clone());
            let r2 = root.clone();
            let ran = tokio::task::spawn_blocking(move || {
                failures::run_on_base(&r2, &b, &f, &t, Duration::from_secs(timeout))
            })
            .await??;
            eprintln!(
                "gm failures: `{}` in {} {} after {:.1}s{}",
                ran.command,
                ran.dir.display(),
                match ran.exit {
                    Some(c) => format!("exited {c}"),
                    None => format!("was stopped at the {timeout}s limit"),
                },
                ran.secs,
                if ran.narrowed { "" } else { " (the command ran whole: its runner isn't one gittem narrows)" }
            );
            if !ran.recorded {
                eprintln!("gm failures: its output named no test, so nothing was learned from it");
            }
            report = failures::report(&root, &root, &failing, &environment, ci).await;
        }
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("{}", report.render());
    }
    Ok(0)
}
