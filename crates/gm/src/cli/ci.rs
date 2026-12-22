//! `gm ci`: why CI failed, the reports on where CI time goes, and the steps a CI job runs
//! through gittem (verified results, quarantined tests).

use super::CiWhat;
use crate::{mcp, quarantine, sysdetect, verified, verify};

/// `gm ci` and its subcommands.
pub(crate) async fn ci(
    what: Option<CiWhat>,
    hub: String,
    token: Option<String>,
    run: Option<u64>,
    pr: Option<u64>,
    branch: Option<String>,
    project: Option<String>,
) -> anyhow::Result<()> {
    let token = token
        .or_else(|| {
            std::fs::read_to_string(sysdetect::gittem_dir().join("hub.token")).ok().map(|t| t.trim().to_string())
        })
        .unwrap_or_default();
    match what {
        Some(CiWhat::Report { days, json }) => {
            std::process::exit(mcp::ci_report_cli(&hub, &token, "report", project, days, json).await?)
        }
        Some(CiWhat::Verified { job, matrix, workflow, commit, base, remote, repo }) => {
            let o = verified::CiCheck {
                job,
                matrix: matrix
                    .as_deref()
                    .and_then(|m| serde_json::from_str(m).ok())
                    .map(|v| verified::strmap(&v))
                    .unwrap_or_default(),
                workflow,
                commit,
                base,
                remote,
            };
            let (ok, why) = verified::ci_check(&repo, &o);
            let line = why.replace(['\n', '\r'], " ");
            if let Ok(p) = std::env::var("GITHUB_OUTPUT") {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(p) {
                    let _ = writeln!(f, "verified={ok}\nreason={line}");
                }
            }
            if let Ok(p) = std::env::var("GITHUB_STEP_SUMMARY") {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(p) {
                    let _ = writeln!(
                        f,
                        "{} **gittem**: {}\n",
                        if ok { "✅ Skipped, verified." } else { "Runs as usual." },
                        line
                    );
                }
            }
            println!("{}: {line}", if ok { "verified, skipping" } else { "not verified, running" });
            Ok(())
        }
        Some(CiWhat::Flaky { days, json }) => {
            std::process::exit(mcp::ci_report_cli(&hub, &token, "flaky", project, days, json).await?)
        }
        Some(CiWhat::Quarantined { log, base }) => {
            let root = std::env::current_dir()?;
            let (ok, why) = quarantine::ci_quarantined(&root, &log, base);
            if let Ok(p) = std::env::var("GITHUB_STEP_SUMMARY") {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(p) {
                    let _ = writeln!(
                        f,
                        "{} **gittem**: {}\n",
                        if ok { "⚠️ Passed with quarantined failures." } else { "❌" },
                        why.replace('\n', " ")
                    );
                }
            }
            println!("{why}");
            std::process::exit(if ok { 0 } else { 1 });
        }
        Some(CiWhat::Quarantine { write, days, min }) => std::process::exit(
            quarantine::propose_cli(&hub, &token, &std::env::current_dir()?, days, min, write).await?,
        ),
        Some(CiWhat::Check { json, repo }) => {
            let root = crate::git::read_trimmed(&repo, &["rev-parse", "--show-toplevel"]).map_or(repo, Into::into);
            let a = verify::audit::audit(&root);
            if json {
                println!("{}", serde_json::to_string_pretty(&a)?);
            } else {
                print!("{}", a.render());
            }
            std::process::exit(a.exit())
        }
        Some(CiWhat::Escapes { days, json }) => {
            std::process::exit(mcp::ci_report_cli(&hub, &token, "escapes", project, days, json).await?)
        }
        Some(CiWhat::Times { run, days, json }) => std::process::exit(
            mcp::ci_report_cli(
                &hub,
                &token,
                &match run {
                    Some(r) => format!("times?run={r}&"),
                    None => "times?".into(),
                },
                project,
                days,
                json,
            )
            .await?,
        ),
        None => std::process::exit(mcp::ci_cli(&hub, &token, run, pr, branch, project).await?),
    }
}
