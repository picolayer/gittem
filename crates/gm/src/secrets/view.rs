//! What the Secrets page shows of a checkout: names and rules, never values. What agents may use is
//! read from the policy they work under, not from the checkout's own copy, which can differ.

use std::path::Path;

use serde_json::{Value, json};

use super::store::Meta;
use super::{
    Policy, PolicyFrom, dir, keystore, load_policy, missing_apps, policy_warnings, read_audit, read_meta, sync,
};
use crate::text::visible_lines;

pub fn view(root: &Path) -> Value {
    let agents = load_policy(root, true);
    let error = |e: &anyhow::Error| visible_lines(&format!("{e:#}"));
    let used = agents.as_ref().ok().map(|(p, _)| p);
    let mut out = json!({
        "keystore": keystore(),
        "agent_policy": agents.as_ref().ok().map(|(_, from)| from),
        "agent_policy_error": agents.as_ref().err().map(error),
    });
    let more = match load_policy(root, false) {
        Ok((policy, from)) => configured(root, &policy, from, used),
        // Show what another checkout of the same repository synced: the store is keyed by
        // repository, not folder.
        Err(e) => json!({
            "configured": false,
            "policy_error": crate::config::has(root, crate::config::Section::Secrets).then(|| error(&e)),
            "stored": stored(root, used),
        }),
    };
    if let (Value::Object(out), Value::Object(more)) = (&mut out, more) {
        out.extend(more);
    }
    out
}

fn configured(root: &Path, policy: &Policy, from: PolicyFrom, agents: Option<&Policy>) -> Value {
    let mut stages = if policy.stages.is_empty() { vec![policy.default_stage()] } else { policy.stages.clone() };
    // One only the reviewed policy has: agents can use it all the same.
    for s in agents.map(Policy::agent_stages).unwrap_or_default() {
        if !stages.contains(&s) {
            stages.push(s);
        }
    }
    let mut audit = read_audit(root, 200);
    audit.reverse();
    json!({
        "configured": true,
        "policy": from,
        "policy_warnings": policy_warnings(root),
        "missing_apps": missing_apps(root),
        "differs": agents.map(|a| differs(policy, a)).unwrap_or_default(),
        "source": policy.source,
        "default_stage": policy.default_stage(),
        "stages": stages.iter().map(|s| stage(s, read_meta(root, s).as_ref(), agents)).collect::<Vec<_>>(),
        "agents": agents.map(|a| {
            let mut rules = json!(a.agents);
            rules["stages"] = json!(a.agent_stages());
            rules
        }),
        "apps": policy.apps.iter().map(|a| a.path.clone()).collect::<Vec<_>>(),
        "audit": audit,
    })
}

/// The sections in which the checkout's policy says something else than the one agents use.
pub(super) fn differs(here: &Policy, used: &Policy) -> Vec<String> {
    let (Value::Object(a), Value::Object(b)) = (json!(here), json!(used)) else { return Vec::new() };
    a.into_iter().filter(|(k, v)| b.get(k) != Some(v)).map(|(k, _)| k).collect()
}

/// A stage's names, with what agents get of each under `agents`, the policy they use.
pub(super) fn stage(stage: &str, m: Option<&Meta>, agents: Option<&Policy>) -> Value {
    let agents = agents.filter(|p| p.agent_stages().iter().any(|s| s == stage));
    let names = m.into_iter().flat_map(|m| &m.names).map(|(n, x)| {
        let p = agents.filter(|p| !p.withheld(n) && sync::places(p, stage, n, &x.kind, &x.from));
        let ruled = p.filter(|_| x.is_secret());
        json!({
            "name": n, "kind": x.kind, "from": x.from,
            "agents": p.is_some(),
            "proxy": ruled.map(|p| p.proxy_hosts(n)).unwrap_or_default(),
            "database": ruled.is_some_and(|p| p.is_database(n)),
            "approval": ruled.and_then(|p| p.approval(n)),
        })
    });
    json!({
        "stage": stage,
        "synced_at": m.and_then(|m| m.synced_at),
        "names": names.collect::<Vec<_>>(),
        "failed": m.map(|m| m.failed.clone()).unwrap_or_default(),
        "agents": agents.is_some(),
    })
}

fn stored(root: &Path, agents: Option<&Policy>) -> Vec<Value> {
    let files = std::fs::read_dir(dir(root)).into_iter().flatten().flatten();
    let mut stages: Vec<Value> = files
        .filter_map(|e| {
            let name = e.file_name().to_str()?.strip_suffix(".json")?.to_string();
            Some(stage(&name, Some(&read_meta(root, &name)?), agents))
        })
        .collect();
    stages.sort_by_key(|v| std::cmp::Reverse(v["synced_at"].as_u64()));
    stages
}
