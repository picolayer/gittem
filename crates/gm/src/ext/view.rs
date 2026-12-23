//! Extensions as data: what `gm ext list --json`, the hub's API and the GUI show.

use anyhow::Result;
use serde_json::{Value, json};

use super::manifest::{Approval, warnings};
use super::pool::Pool;
use super::trust::{self, Found};
use super::{Place, permissions, tools};
use crate::text::visible;

/// Every extension of a checkout. `pool`: the processes, in the gm that runs them.
pub fn view(place: &Place, pool: Option<&Pool>) -> Result<Value> {
    let all = trust::all(place)?;
    let list: Vec<Value> = all.iter().map(|f| one(place, f, pool)).collect();
    Ok(json!({ "extensions": list, "note": permissions::NO_SANDBOX }))
}

fn one(place: &Place, f: &Found, pool: Option<&Pool>) -> Value {
    let v = f.version();
    let m = v.and_then(|v| v.manifest.as_ref().ok());
    let runs = f.usable(place).ok();
    let known = runs.as_ref().and_then(tools::known);
    let tools: Option<Vec<Value>> = known.as_ref().map(|k| {
        let approval = runs.as_ref().map(|r| &r.manifest.agent.approval);
        let ask = |t: &str| approval.is_some_and(|a| a.get(t) == Some(&Approval::Required));
        k.iter()
            .map(|t| {
                let name = t["name"].as_str().unwrap_or("");
                json!({ "name": name, "description": t["description"], "approval": ask(name) })
            })
            .collect()
    });
    json!({
        "id": f.id,
        "state": f.state(),
        "version": m.map(|m| &m.version),
        "description": m.map(|m| visible(&m.description)),
        "hash": v.map(|v| &v.hash),
        "in_checkout": f.here.is_some(),
        "problems": v.and_then(|v| v.manifest.as_ref().err()),
        "warnings": m.map(warnings),
        "command": m.map(|m| trust::shown(&m.runtime.command)),
        "build": m.map(|m| m.runtime.build.iter().map(|b| trust::shown(b)).collect::<Vec<_>>()),
        "files": v.map(|v| v.files.len()),
        "permissions": m.map(permissions::describe),
        "hooks": m.map(|m| &m.surfaces.hooks),
        "approval": m.map(|m| m.agent.approval.keys().collect::<Vec<_>>()),
        "changes": v.and_then(|v| f.changes(v)),
        "trusted_at": f.trusted.last().map(|t| t.at),
        // The version that runs, which can be the merged one while the checkout's waits for trust.
        "runs": runs.as_ref().map(|r| json!({ "version": r.manifest.version, "hash": r.hash, "from": r.from })),
        "process": pool.zip(runs.as_ref()).map(|(p, r)| p.process(place, &f.id, &r.hash)),
        "tools": tools,
    })
}
