//! A shell command that failed: the one thing that helps, when there is one. The session's
//! failures are followed until the same command passes, to know what fixed them.

use std::path::{Path, PathBuf};

use super::{Hub, Item, Request};
use crate::cmdfail::{self, Hint, seen};

/// What helps with the request's command, if it failed; what ended a failure is kept.
pub(super) fn command(hub: &Hub, req: &Request, root: &Path) -> Option<Hint> {
    if !matches!(req.moment.as_str(), "did" | "tested" | "failed") {
        return None;
    }
    let cmd = req.command.as_deref().filter(|c| !c.trim().is_empty())?;
    let out = req.output.as_deref().unwrap_or("");
    let failed = if req.moment == "failed" { Some(true) } else { req.failed };
    let session = req.session.as_deref().filter(|s| !s.is_empty());
    if let Some(s) = session {
        let mut sessions = hub.context.sessions.lock().unwrap();
        let open = &mut sessions.entry(s.to_string()).or_default().failing;
        let fixed = match failed {
            Some(true) => {
                seen::failed(open, cmd, out);
                None
            }
            Some(false) => seen::passed(open, cmd),
            None => None,
        };
        drop(sessions);
        if let Some(f) = fixed
            && let Err(e) = seen::keep(root, f)
        {
            tracing::warn!("couldn't keep what fixed a failed command: {e}");
        }
    }
    if failed == Some(false) || out.is_empty() {
        return None;
    }
    // Tests that ran and failed are told apart one by one (`tested`); this is for a run that
    // didn't get to them, or that lacked something.
    if req.moment == "tested" {
        let failing = crate::testruns::parse(out).failed;
        if !failing.is_empty() && only_the_code(root, cmd, out, &failing) {
            return None;
        }
    }
    let cwd = req.cwd.as_deref().map(PathBuf::from).unwrap_or_else(|| root.to_path_buf());
    let before = || (failed == Some(true)).then(|| seen::before(root, cmd, out)).flatten();
    before().or_else(|| cmdfail::hint(root, &cwd, cmd, out))
}

/// Whether no failing test's output says the machine lacks something.
fn only_the_code(root: &Path, cmd: &str, out: &str, failing: &[String]) -> bool {
    crate::failures::environment(root, cmd, out, failing).is_empty()
}

pub(super) fn add(hint: Option<Hint>, items: &mut Vec<Item>) {
    items.extend(hint.map(|h| Item { key: h.key, kind: "failed", text: h.text, reason: h.reason }));
}

#[cfg(test)]
mod tests {
    use super::super::answer;
    use super::*;

    #[test]
    fn says_what_helps_once_a_session() {
        let t = std::env::temp_dir().join(format!("gm-failed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(t.join("web")).unwrap();
        std::fs::write(t.join("web/package.json"), r#"{"scripts":{"build":"vite build"}}"#).unwrap();
        std::fs::write(t.join("a.py"), "x = 1\n").unwrap();
        crate::git::run(&t, &["init", "-q", "-b", "main"]).unwrap();
        crate::git::run(&t, &["add", "-A"]).unwrap();
        crate::git::run(&t, &["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-qm", "init"]).unwrap();
        let hub = Hub::new("t".into(), "tok".into(), None);
        let p = hub.add_project(t.to_str().unwrap(), None, true).unwrap();
        hub.reindex_project(&p).unwrap();
        let ask = |moment: &str, reset: bool, output: &str| {
            let req = Request {
                moment: moment.into(),
                session: Some("s".into()),
                cwd: Some(t.to_string_lossy().into()),
                command: (moment != "session_start").then(|| "npm run build".into()),
                output: Some(output.into()),
                failed: Some(moment == "failed"),
                reset,
                ..Default::default()
            };
            answer(&hub, &req).text
        };
        let out = "npm error Missing script: \"build\"";
        assert_eq!(ask("failed", false, "npm error something else"), "");
        let said = ask("failed", false, out);
        assert!(said.contains("`cd web && npm run build`"), "{said}");
        assert_eq!(ask("failed", false, out), "");
        ask("session_start", true, "");
        assert_eq!(ask("failed", false, out), "", "not again after a compaction either");
        let kinds: Vec<_> = hub.context.ledger(Some("s"), 20).iter().map(|e| e["items"][0]["kind"].clone()).collect();
        assert!(kinds.contains(&"failed".into()), "in the ledger: {kinds:?}");
        std::fs::remove_dir_all(&t).unwrap();
    }
}
