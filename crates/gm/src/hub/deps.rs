//! Dependencies on the hub: a per-project inventory that answers at once from the lockfiles
//! (offline scan, well under a second on a large monorepo), while registry facts (release dates,
//! latest versions, vulnerabilities) are looked up in the background, cached on disk under
//! ~/.gittem/cache/deps, and announced with a `deps` event when they arrive.
//!
//! Set GITTEM_OFFLINE=1 to never look anything up. Only public-registry packages are looked up.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::state::SharedHub;
use crate::deps::{self, FactsFile, Inventory, offline};
use crate::licenses;
use crate::sysdetect::now_ms;

/// A scan is reused for this long before the lockfiles are read again.
const RESCAN: Duration = Duration::from_secs(20);
/// Registry facts are refreshed after this long.
const REFRESH_MS: u64 = 12 * 3600 * 1000;
/// A lookup that left packages out (it failed, or they are new since) is tried again after this
/// long, when somebody asks.
const RETRY_MS: u64 = 10 * 60 * 1000;

#[derive(Default)]
pub struct DepsCache {
    entries: Mutex<HashMap<String, Entry>>,
    versions: Mutex<HashMap<(String, String), (Instant, Value)>>,
}

struct Entry {
    scanned: Instant,
    inv: Arc<Inventory>,
    facts: Option<Arc<FactsFile>>,
    enriching: bool,
}

impl DepsCache {
    /// The last inventory for a project, however old (no rescan).
    pub fn last(&self, project: &str) -> Option<Arc<Inventory>> {
        self.entries.lock().unwrap().get(project).map(|e| e.inv.clone())
    }

    /// What the registry lookup is doing: `offline`, `running`, or how the last one ended
    /// (`none` before the first).
    pub fn status(&self, project: &str, inv: &Inventory) -> String {
        if offline() {
            return "offline".into();
        }
        if self.entries.lock().unwrap().get(project).is_some_and(|e| e.enriching) {
            return "running".into();
        }
        inv.enrichment.status.clone()
    }
}

fn facts_path(project: &str) -> PathBuf {
    crate::sysdetect::gittem_dir().join("cache/deps").join(format!("{project}.json"))
}

/// The project's inventory, scanning if the cached one is stale, and starting a background
/// registry lookup when the facts are missing or old. `enrichment.status` is `running` then.
pub async fn inventory(
    hub: &SharedHub,
    project: &crate::hub::projects::Project,
    rescan: bool,
) -> anyhow::Result<Arc<Inventory>> {
    let id = project.id.clone();
    let (cached, facts) = {
        let m = hub.deps.entries.lock().unwrap();
        match m.get(&id) {
            Some(e) => ((!rescan && e.scanned.elapsed() < RESCAN).then(|| e.inv.clone()), e.facts.clone()),
            None => (None, None),
        }
    };
    let inv = match cached {
        Some(inv) => inv,
        None => {
            let root = project.path.clone();
            let id2 = id.clone();
            let inv = tokio::task::spawn_blocking(move || -> anyhow::Result<Inventory> {
                let mut inv = deps::inventory(&root, None)?;
                let facts = facts.or_else(|| {
                    std::fs::read_to_string(facts_path(&id2))
                        .ok()
                        .and_then(|t| serde_json::from_str::<FactsFile>(&t).ok())
                        .map(Arc::new)
                });
                if let Some(f) = &facts {
                    inv.apply_facts(f, &licenses::load_policy(&root).unwrap_or_default());
                }
                Ok(inv)
            })
            .await??;
            let inv = Arc::new(inv);
            let mut m = hub.deps.entries.lock().unwrap();
            let e = m.entry(id.clone()).or_insert_with(|| Entry {
                scanned: Instant::now(),
                inv: inv.clone(),
                facts: None,
                enriching: false,
            });
            e.scanned = Instant::now();
            e.inv = inv.clone();
            inv
        }
    };
    let missing = inv.summary.advisories_unchecked + inv.summary.registry_unchecked > 0;
    let keep = if missing { RETRY_MS } else { REFRESH_MS };
    let stale = inv.enrichment.at.is_none_or(|at| now_ms().saturating_sub(at) > keep);
    if stale && !offline() {
        let start = {
            let mut m = hub.deps.entries.lock().unwrap();
            let e = m.get_mut(&id).expect("entry just stored");
            !std::mem::replace(&mut e.enriching, true)
        };
        if start {
            spawn_enrich(hub.clone(), id.clone(), project.path.clone(), (*inv).clone());
        }
    }
    let status = hub.deps.status(&id, &inv);
    if status != inv.enrichment.status {
        let mut v = (*inv).clone();
        v.enrichment.status = status;
        return Ok(Arc::new(v));
    }
    Ok(inv)
}

fn spawn_enrich(hub: SharedHub, id: String, root: PathBuf, mut inv: Inventory) {
    tokio::spawn(async move {
        let r = deps::enrich(&mut inv, &root).await;
        let facts = Arc::new(inv.facts());
        if r.is_ok()
            && let Ok(t) = serde_json::to_string(&*facts)
        {
            crate::files::save(&facts_path(&id), t);
        }
        {
            let mut m = hub.deps.entries.lock().unwrap();
            if let Some(e) = m.get_mut(&id) {
                e.enriching = false;
                if r.is_ok() {
                    e.inv = Arc::new(inv.clone());
                    e.facts = Some(facts);
                }
            }
        }
        match r {
            Ok(()) => hub.emit(
                "deps",
                &json!({ "project": id, "status": inv.enrichment.status, "vulnerable": inv.summary.vulnerable }),
            ),
            Err(e) => {
                tracing::warn!("dependency lookup for {id} failed: {e}");
                hub.emit("deps", &json!({ "project": id, "status": "failed", "error": e.to_string() }))
            }
        }
    });
}

/// Release history of one package (deps.dev), cached for an hour.
pub async fn versions(hub: &SharedHub, ecosystem: &str, name: &str) -> Value {
    let sys = deps::system(ecosystem);
    if sys.is_empty() || offline() {
        return Value::Null;
    }
    let key = (sys.to_string(), name.to_string());
    if let Some((at, v)) = hub.deps.versions.lock().unwrap().get(&key)
        && at.elapsed() < Duration::from_secs(3600)
    {
        return v.clone();
    }
    let url = format!("https://api.deps.dev/v3/systems/{sys}/packages/{}", deps::urlenc(name));
    let client =
        reqwest::Client::builder().timeout(Duration::from_secs(15)).user_agent("gittem (https://gittem.com)").build();
    let Ok(client) = client else { return Value::Null };
    let Ok(resp) = client.get(url).send().await else { return Value::Null };
    let Ok(body) = resp.json::<Value>().await else { return Value::Null };
    let mut vs: Vec<Value> = body["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| json!({ "version": v["versionKey"]["version"], "published_at": v["publishedAt"], "latest": v["isDefault"], "deprecated": v["isDeprecated"] }))
        .collect();
    vs.sort_by(|a, b| b["published_at"].as_str().unwrap_or("").cmp(a["published_at"].as_str().unwrap_or("")));
    let total = vs.len();
    vs.truncate(60);
    let v = json!({ "total": total, "versions": vs });
    hub.deps.versions.lock().unwrap().insert(key, (Instant::now(), v.clone()));
    v
}
