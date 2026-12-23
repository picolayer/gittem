//! Syncing from the source (AWS Secrets Manager): where each secret goes in a stage, decided from
//! its name and tags alone, then one read per secret wanted, into the store.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::Policy;
use super::agent::in_ci;
use super::audit::audit;
use super::store::{Item, Meta, read_items, write_items};
use crate::sysdetect::now_ms;
use anyhow::{Result, anyhow, bail};

// ---------------------------------------------------------------- mapping

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Place {
    /// Synced under this name, of this kind; and also as `alias` when set.
    Keep {
        name: String,
        kind: &'static str,
        alias: Option<String>,
    },
    Skip(&'static str),
}

pub fn sanitize_user(email: &str) -> String {
    email.trim().to_lowercase().replace(['@', '.', '-'], "_")
}

/// Where a source secret goes in `stage`, decided from its name and tags alone (before any
/// value is read, so other people's secrets are never fetched).
pub(super) fn place(
    p: &Policy,
    stage: &str,
    name: &str,
    tags: &BTreeMap<String, String>,
    user: Option<&str>,
    ci: bool,
) -> Place {
    if name.contains('/') || !name.contains('_') {
        return Place::Skip("name");
    }
    if !ci && p.skip_tags.iter().any(|(k, v)| tags.get(k) == Some(v)) {
        return Place::Skip("ci-only");
    }
    let up = name.to_uppercase();
    let st = stage.to_uppercase();
    let prefix = format!("{st}_");
    let ours = up.starts_with(&prefix);
    let other_stage = p.stages.iter().any(|s| up.starts_with(&format!("{}_", s.to_uppercase())));
    if !ours && (other_stage || !p.naming.shared) {
        return Place::Skip("other stage");
    }
    let mut alias = None;
    let mut kind = if ours { "stage" } else { "shared" };
    for rule in &p.personal {
        // load_policy refuses a rule that isn't a regex.
        let Ok(re) = rule.regex(stage) else { return Place::Skip("someone else's") };
        if let Some(c) = re.captures(name) {
            let owner = c.name("user").map(|m| user_of(m.as_str()));
            if owner.is_none() || owner.as_deref() != user {
                return Place::Skip("someone else's");
            }
            kind = "personal";
            alias = rule.alias.as_ref().map(|a| {
                let mut a = a.clone();
                for g in re.capture_names().flatten() {
                    if let Some(m) = c.name(g) {
                        a = a.replace(&format!("{{{g}}}"), m.as_str());
                    }
                }
                a
            });
            break;
        }
    }
    let env = if ours && p.naming.stage_prefix { up[prefix.len()..].to_string() } else { up };
    Place::Keep { name: env, kind, alias }
}

/// Whether `p` itself puts the stored item under `name` in `stage`. A store filled under another
/// policy (one in a worktree nobody reviewed, or an earlier one) can hold a secret under a name
/// that says nothing of what it is, which `agents.deny` and the like then don't match.
pub(super) fn places(p: &Policy, stage: &str, name: &str, i: &Item) -> bool {
    match i.kind.as_str() {
        // A person's `gm secrets set`, and plain text from a policy.
        "local" | "value" => true,
        "cross" => {
            let rules = p.cross_stage.get(stage).into_iter().flatten();
            rules.into_iter().any(|c| c.alias == name && format!("{}_{}", c.from.to_uppercase(), c.name) == i.from)
        }
        // The sync read only the caller's own, so whoever a personal one names is them. Tags
        // aren't stored: `skip_tags` counts when syncing.
        _ => match place(p, stage, &i.from, &BTreeMap::new(), owner(p, stage, &i.from).as_deref(), true) {
            Place::Keep { name: n, kind, alias } => kind == i.kind && (n == name || alias.as_deref() == Some(name)),
            Place::Skip(_) => false,
        },
    }
}

/// Whose a personal secret is.
fn owner(p: &Policy, stage: &str, name: &str) -> Option<String> {
    let rules = p.personal.iter().filter_map(|r| r.regex(stage).ok());
    let found = rules.into_iter().find_map(|re| re.captures(name).map(|c| c.name("user").map(|m| user_of(m.as_str()))));
    found.flatten()
}

fn user_of(m: &str) -> String {
    m.to_lowercase().replace('-', "_")
}

/// Whether a shared name has another stage's name inside it, as `STRIPE_TEST_KEY` has `test`'s:
/// it goes to every stage, which is worth a look when it isn't meant to.
pub(super) fn names_other_stage(p: &Policy, stage: &str, name: &str) -> bool {
    let up = name.to_uppercase();
    p.stages.iter().filter(|s| *s != stage).any(|s| {
        let s = s.to_uppercase();
        up.contains(&format!("_{s}_")) || up.ends_with(&format!("_{s}"))
    })
}

// ---------------------------------------------------------------- sync

pub struct SyncReport {
    pub stage: String,
    /// Shared names with another stage's name inside them.
    pub look_like_other_stage: Vec<String>,
    pub synced: usize,
    pub failed: Vec<String>,
    pub skipped: BTreeMap<&'static str, usize>,
    pub ms: u128,
    pub names: Vec<String>,
}

async fn aws_conf(p: &Policy) -> aws_config::SdkConfig {
    let mut l = aws_config::defaults(aws_config::BehaviorVersion::latest());
    if std::env::var_os("AWS_PROFILE").is_none()
        && let Some(pr) = &p.source.profile
    {
        l = l.profile_name(pr);
    }
    if let Some(r) = &p.source.region {
        l = l.region(aws_config::Region::new(r.clone()));
    }
    l.load().await
}

fn aws_hint(p: &Policy, e: &str) -> String {
    let profile = std::env::var("AWS_PROFILE").ok().or_else(|| p.source.profile.clone());
    let login = match &profile {
        Some(pr) => format!("aws sso login --profile {pr}"),
        None => "aws sso login (or aws configure)".into(),
    };
    let low = e.to_lowercase();
    let why =
        if low.contains("no credentials") || low.contains("could not find profile") || low.contains("profile file") {
            "not signed in to AWS".to_string()
        } else if low.contains("expired") || (low.contains("sso") && low.contains("token")) {
            "your AWS sign-in has expired".to_string()
        } else if low.contains("accessdenied") || low.contains("not authorized") {
            return format!(
                "AWS refused access ({}); ask whoever manages AWS for read access to Secrets Manager",
                e.chars().take(160).collect::<String>()
            );
        } else {
            format!("couldn't reach AWS Secrets Manager: {}", e.chars().take(160).collect::<String>())
        };
    format!("{why}. Sign in with: {login}")
}

/// `who`: the agent asking, or None for a person.
pub async fn sync(root: &Path, p: &Policy, stages: &[String], who: Option<String>) -> Result<Vec<SyncReport>> {
    sync_opts(root, p, stages, who, false).await
}

/// `dry`: list and place names only; read no value and write nothing.
pub async fn sync_opts(
    root: &Path,
    p: &Policy,
    stages: &[String],
    who: Option<String>,
    dry: bool,
) -> Result<Vec<SyncReport>> {
    if p.source.kind != "aws-secrets-manager" {
        bail!("source {:?} isn't supported yet (aws-secrets-manager is)", p.source.kind);
    }
    let started = std::time::Instant::now();
    let conf = aws_conf(p).await;
    let ci = in_ci();
    let user = if p.personal.is_empty() {
        None
    } else {
        let id = aws_sdk_sts::Client::new(&conf)
            .get_caller_identity()
            .send()
            .await
            .map_err(|e| anyhow!(aws_hint(p, &aws_err(&e))))?;
        // IAM Identity Center: UserId is "<id>:<email>"; anything else isn't a person.
        id.user_id().and_then(|u| u.split_once(':')).map(|(_, t)| t).filter(|t| t.contains('@')).map(sanitize_user)
    };
    let sm = aws_sdk_secretsmanager::Client::new(&conf);
    let mut listed: Vec<(String, BTreeMap<String, String>)> = Vec::new();
    let mut pages = sm.list_secrets().max_results(100).into_paginator().send();
    while let Some(page) = pages.next().await {
        let page = page.map_err(|e| anyhow!(aws_hint(p, &aws_err(&e))))?;
        for s in page.secret_list() {
            let Some(n) = s.name() else { continue };
            let tags = s.tags().iter().filter_map(|t| Some((t.key()?.to_string(), t.value()?.to_string()))).collect();
            listed.push((n.to_string(), tags));
        }
    }
    // What each stage takes, then one read per distinct secret.
    /// What one stage takes: (secret, name in the stage, kind, also named) per secret, and the
    /// secrets left out with why.
    struct Plan {
        stage: String,
        keep: Vec<(String, String, &'static str, Option<String>)>,
        skipped: BTreeMap<&'static str, usize>,
    }
    let mut plans: Vec<Plan> = Vec::new();
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    for stage in stages {
        let mut keep = Vec::new();
        let mut skipped = BTreeMap::new();
        for (n, tags) in &listed {
            match place(p, stage, n, tags, user.as_deref(), ci) {
                Place::Keep { name, kind, alias } => {
                    wanted.insert(n.clone());
                    keep.push((n.clone(), name, kind, alias));
                }
                Place::Skip(why) => *skipped.entry(why).or_insert(0) += 1,
            }
        }
        for c in p.cross_stage.get(stage).into_iter().flatten() {
            let src = format!("{}_{}", c.from.to_uppercase(), c.name);
            if listed.iter().any(|(n, _)| *n == src) {
                wanted.insert(src.clone());
                keep.push((src, c.alias.clone(), "cross", None));
            }
        }
        plans.push(Plan { stage: stage.clone(), keep, skipped });
    }
    let look_alikes = |stage: &str, keep: &[(String, String, &'static str, Option<String>)]| -> Vec<String> {
        let shared = keep.iter().filter(|k| k.2 == "shared").map(|k| k.0.clone());
        shared.filter(|n| names_other_stage(p, stage, n)).collect()
    };
    if dry {
        return Ok(plans
            .into_iter()
            .map(|Plan { stage, keep, skipped }| {
                let mut names: Vec<String> =
                    keep.iter().flat_map(|(_, n, _, a)| std::iter::once(n.clone()).chain(a.clone())).collect();
                names.extend(p.values.get(&stage).into_iter().flatten().map(|(k, _)| k.clone()));
                names.sort();
                names.dedup();
                SyncReport {
                    look_like_other_stage: look_alikes(&stage, &keep),
                    stage,
                    synced: names.len(),
                    failed: Vec::new(),
                    skipped,
                    ms: started.elapsed().as_millis(),
                    names,
                }
            })
            .collect());
    }
    use futures_util::StreamExt;
    let reads = futures_util::stream::iter(wanted.into_iter().map(|n| {
        let sm = sm.clone();
        async move {
            let r = sm.get_secret_value().secret_id(&n).send().await;
            (n, r.ok().and_then(|o| o.secret_string().map(str::to_string)))
        }
    }))
    .buffer_unordered(24)
    .collect::<Vec<_>>()
    .await;
    let values: BTreeMap<String, Option<String>> = reads.into_iter().collect();

    let mut out = Vec::new();
    for Plan { stage, keep, skipped } in plans {
        let old = read_items(root, &stage).unwrap_or_default();
        let mut items: BTreeMap<String, Item> = old.into_iter().filter(|(_, i)| i.kind == "local").collect();
        let mut failed = Vec::new();
        let look_like_other_stage = look_alikes(&stage, &keep);
        for (src, name, kind, alias) in keep {
            match values.get(&src).cloned().flatten() {
                Some(v) => {
                    if let Some(a) = alias {
                        items.insert(a, Item { value: v.clone(), from: src.clone(), kind: kind.into() });
                    }
                    items.entry(name).or_insert(Item { value: v, from: src, kind: kind.into() });
                }
                None => failed.push(src),
            }
        }
        for (k, v) in p.values.get(&stage).into_iter().flatten() {
            items.insert(k.clone(), Item { value: v.clone(), from: "policy".into(), kind: "value".into() });
        }
        let n = items.len();
        let meta = Meta {
            stage: stage.clone(),
            synced_at: Some(now_ms()),
            source: p.source.kind.clone(),
            names: BTreeMap::new(),
            skipped: Vec::new(),
            failed: failed.clone(),
        };
        write_items(root, &stage, &items, meta)?;
        audit(root, &who, "sync", &stage, &format!("{} from {}", n, p.source.kind), n, true);
        out.push(SyncReport {
            stage,
            look_like_other_stage,
            synced: n,
            failed,
            skipped,
            ms: started.elapsed().as_millis(),
            names: items.keys().cloned().collect(),
        });
    }
    Ok(out)
}

fn aws_err<E: std::error::Error>(e: &E) -> String {
    let mut s = e.to_string();
    let mut src = e.source();
    while let Some(x) = src {
        s = format!("{s}: {x}");
        src = x.source();
    }
    s.chars().take(300).collect()
}
