//! Watches for `ready` (AS16). Each is judged on its pull request when it's set up, when the
//! pull request changes (a push, checks, a review, a comment), at the next review's deadline, and
//! every 90 s at least. `ready` fires when everything the repository asks for holds; `not_ready`
//! when something needs the author (CI failed, changes requested, a conflict, threads to answer),
//! once for each new set of such things.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{SharedHub, Watch, event, fire_to};
use crate::ready::{State, Verdict};

/// Looked at this often at least, while nothing else says to.
const EVERY: Duration = Duration::from_secs(90);

/// When each ready watch is due, by watch id.
#[derive(Default)]
pub struct Due {
    per: Mutex<HashMap<String, Next>>,
}

struct Next {
    at: Instant,
    /// The pull request as the forge view last showed it when it was judged.
    seen: String,
    /// What was last fired for it, so the same thing isn't said twice.
    said: String,
    busy: bool,
}

pub fn wants(w: &Watch) -> bool {
    w.events.iter().any(|e| e == "ready" || e == "not_ready")
}

/// The verdict on the pull request `pr`, or the one for `branch`; None when the branch has none.
pub async fn verdict(path: &Path, pr: Option<u64>, branch: Option<&str>) -> Result<Option<Verdict>, String> {
    let number = match (pr, branch) {
        (Some(n), _) => n,
        (None, Some(b)) => {
            let found = crate::forge::pulls_for_branches(path, &[b.to_string()]).await?;
            match found.get(b) {
                Some(p) => p.number,
                None => return Ok(None),
            }
        }
        (None, None) => return Err("say which pull request: pr or branch".into()),
    };
    let mut f = crate::ready::facts(path, number).await?;
    let p = path.to_path_buf();
    let (f, (d, said)) = tokio::task::spawn_blocking(move || {
        crate::ready::obligations(&p, &mut f);
        let d = crate::ready::definition(&p, &f.base);
        (f, d)
    })
    .await
    .map_err(|e| e.to_string())?;
    let now = (crate::sysdetect::now_ms() / 1000) as i64;
    Ok(Some(crate::ready::judge(&d, &f, &said, now)))
}

/// From the checker's tick: judge each ready watch that's due.
pub(super) fn tick(hub: &SharedHub, rt: &tokio::runtime::Handle) {
    let watches: Vec<Watch> = hub.watches.list(None).into_iter().filter(wants).collect();
    let views: HashMap<String, Option<crate::forge::ForgeView>> =
        watches.iter().map(|w| (w.project.clone(), hub.forge.peek(&w.project))).collect();
    let mut g = hub.watches.ready.per.lock().unwrap();
    g.retain(|id, _| watches.iter().any(|w| w.id == *id));
    for w in watches {
        let seen = views
            .get(&w.project)
            .and_then(|v| v.as_ref())
            .and_then(|v| {
                v.open_pulls
                    .iter()
                    .find(|p| w.pr == Some(p.number) || (w.pr.is_none() && w.branch.as_ref() == Some(&p.branch)))
            })
            .map(|p| format!("{}|{}|{}|{}", p.updated_at, p.head_sha, p.checks, p.review))
            .unwrap_or_default();
        let n = g.entry(w.id.clone()).or_insert(Next {
            at: Instant::now(),
            seen: String::new(),
            said: String::new(),
            busy: false,
        });
        if n.busy || (Instant::now() < n.at && (seen.is_empty() || seen == n.seen)) {
            continue;
        }
        n.busy = true;
        n.seen = seen;
        rt.spawn(check(hub.clone(), w));
    }
}

/// Judge one watch's pull request, fire what's new, and say when it's due again.
pub async fn check(hub: SharedHub, w: Watch) {
    let Some(path) = hub.projects().into_iter().find(|p| p.id == w.project).map(|p| p.path.clone()) else { return };
    let r = verdict(&path, w.pr, w.branch.as_deref()).await;
    if let Ok(Some(v)) = &r {
        hub.inbox.judged(&w.project, v);
    }
    let said = hub.watches.ready.per.lock().unwrap().get(&w.id).map(|n| n.said.clone()).unwrap_or_default();
    let mut now_said = said.clone();
    let mut recheck = None;
    match &r {
        Ok(Some(v)) => {
            recheck = v.recheck_at;
            let (kind, key) = match v.state {
                State::Ready => ("ready", format!("ready:{}", v.head)),
                State::Blocked => (
                    "not_ready",
                    format!(
                        "{}|{}",
                        v.blockers.join("|"),
                        v.threads.iter().map(|t| t.url.as_str()).collect::<Vec<_>>().join("|")
                    ),
                ),
                // Merged and closed fire as their own events; what's still coming fires nothing.
                _ => ("", String::new()),
            };
            if !kind.is_empty() && key != said && w.events.iter().any(|e| e == kind) {
                let mut e = event(&w.project, kind, v.title(), v.detail());
                e.pr = Some(v.pr);
                e.branch = Some(v.branch.clone());
                e.url = Some(v.url.clone());
                e.involves.push(v.branch.clone());
                fire_to(&hub, e, &w.id);
                now_said = key;
            }
        }
        Ok(None) => {}
        Err(e) => tracing::debug!("ready check for watch {}: {e}", w.id),
    }
    let mut g = hub.watches.ready.per.lock().unwrap();
    if let Some(n) = g.get_mut(&w.id) {
        n.busy = false;
        n.said = now_said;
        let now = (crate::sysdetect::now_ms() / 1000) as i64;
        let until = recheck.map(|t| Duration::from_secs((t - now).max(5) as u64)).unwrap_or(EVERY).min(EVERY);
        n.at = Instant::now() + until;
    }
}
