//! Syncing from the source (AWS Secrets Manager): where each secret goes in a stage, decided from
//! its name and tags alone, then one read per secret wanted, into the store.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::Policy;
use super::agent::in_ci;
use super::audit::audit;
use super::store::{Item, Meta, read_items, read_meta, write_items};
use crate::sysdetect::now_ms;
use anyhow::{Result, anyhow, bail};
use aws_sdk_secretsmanager::error::ProvideErrorMetadata;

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
pub(super) fn places(p: &Policy, stage: &str, name: &str, kind: &str, from: &str) -> bool {
    match kind {
        // A person's `gm secrets set`, and plain text from a policy.
        "local" | "value" => true,
        "cross" => {
            let rules = p.cross_stage.get(stage).into_iter().flatten();
            rules.into_iter().any(|c| c.alias == name && format!("{}_{}", c.from.to_uppercase(), c.name) == from)
        }
        // The sync read only the caller's own, so whoever a personal one names is them. Tags
        // aren't stored: `skip_tags` counts when syncing.
        _ => match place(p, stage, from, &BTreeMap::new(), owner(p, stage, from).as_deref(), true) {
            Place::Keep { name: n, kind: k, alias } => k == kind && (n == name || alias.as_deref() == Some(name)),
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
    /// Secrets not used, because another gives the same variable.
    pub hidden: Vec<Hidden>,
    /// Names of plain values that a rule for agents matches too.
    pub plain: Vec<String>,
    pub synced: usize,
    /// Secrets that couldn't be read, with the store's own error.
    pub failed: Vec<(String, String)>,
    /// Those of them whose value is still here from an earlier sync, with when it was read.
    pub kept: BTreeMap<String, Option<u64>>,
    /// Secrets that have no text in the store, so there is nothing to give a command.
    pub no_text: Vec<String>,
    pub skipped: BTreeMap<&'static str, usize>,
    pub ms: u128,
    pub names: Vec<String>,
}

/// What one stage takes, decided before any value is read.
#[derive(Debug, Default)]
pub(super) struct Plan {
    /// By the name a command sees.
    pub keep: BTreeMap<String, Wanted>,
    pub hidden: Vec<Hidden>,
    pub skipped: BTreeMap<&'static str, usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Wanted {
    /// The secret's name in the source.
    pub from: String,
    pub kind: &'static str,
    alias: bool,
}

/// Two secrets for the variable `name`: `used` is the one a command gets.
#[derive(Debug, Clone, PartialEq)]
pub struct Hidden {
    pub name: String,
    pub used: String,
    pub instead_of: String,
}

impl Wanted {
    /// Which of two secrets with one name is used: the more specific. A stage's own comes before
    /// one that every stage shares.
    fn strength(&self) -> u8 {
        match self.kind {
            "personal" if self.alias => 4,
            "personal" => 3,
            "stage" => 2,
            "shared" => 1,
            _ => 0,
        }
    }
}

/// Which secrets `stage` takes of the ones `listed`, whatever order they are listed in.
pub(super) fn plan(
    p: &Policy,
    stage: &str,
    listed: &[(String, BTreeMap<String, String>)],
    user: Option<&str>,
    ci: bool,
) -> Plan {
    let mut out = Plan::default();
    let mut found: Vec<(String, Wanted)> = Vec::new();
    for (n, tags) in listed {
        match place(p, stage, n, tags, user, ci) {
            Place::Keep { name, kind, alias } => {
                let named = |alias| Wanted { from: n.clone(), kind, alias };
                found.extend(alias.map(|a| (a, named(true))));
                found.push((name, named(false)));
            }
            Place::Skip(why) => *out.skipped.entry(why).or_insert(0) += 1,
        }
    }
    for c in p.cross_stage.get(stage).into_iter().flatten() {
        let from = format!("{}_{}", c.from.to_uppercase(), c.name);
        if listed.iter().any(|(n, _)| *n == from) {
            found.push((c.alias.clone(), Wanted { from, kind: "cross", alias: true }));
        }
    }
    // Strongest first, and by name between equals.
    found.sort_by(|(_, a), (_, b)| b.strength().cmp(&a.strength()).then_with(|| a.from.cmp(&b.from)));
    for (name, w) in found {
        match out.keep.get(&name) {
            Some(used) if used.from != w.from => {
                out.hidden.push(Hidden { name, used: used.from.clone(), instead_of: w.from });
            }
            Some(_) => {}
            None => drop(out.keep.insert(name, w)),
        }
    }
    out.hidden.sort_by(|a, b| (&a.name, &a.instead_of).cmp(&(&b.name, &b.instead_of)));
    out
}

/// What reading a secret gave.
pub(super) enum Read {
    Value(String),
    /// The store says there is none, or none that is text.
    NoText,
    Failed(String),
}

/// A stage's new content.
#[derive(Default)]
pub(super) struct Filled {
    pub items: BTreeMap<String, Item>,
    pub failed: BTreeMap<String, String>,
    pub kept: BTreeMap<String, Option<u64>>,
    pub no_text: BTreeSet<String>,
}

/// The values for a plan. A secret that is listed and couldn't be read keeps the value it had: a
/// dropped connection must not take a working copy away. One that isn't listed any more goes.
pub(super) fn fill(
    plan: &Plan,
    read: &BTreeMap<String, Read>,
    old: BTreeMap<String, Item>,
    last: &Meta,
    plain: Option<&BTreeMap<String, String>>,
) -> Filled {
    let mut out = Filled::default();
    for (name, w) in &plan.keep {
        let value = match read.get(&w.from) {
            Some(Read::Value(v)) => v.clone(),
            Some(Read::NoText) => {
                out.no_text.insert(w.from.clone());
                continue;
            }
            r => {
                let why = if let Some(Read::Failed(e)) = r { e.clone() } else { "it wasn't read".into() };
                out.failed.insert(w.from.clone(), why);
                let had = old.values().find(|i| i.from == w.from && !matches!(i.kind.as_str(), "local" | "value"));
                let Some(had) = had else { continue };
                let at = last.kept.get(&w.from).copied().unwrap_or(last.synced_at);
                out.kept.insert(w.from.clone(), at);
                had.value.clone()
            }
        };
        out.items.insert(name.clone(), Item { value, from: w.from.clone(), kind: w.kind.into() });
    }
    // Set by a person on this machine.
    out.items.extend(old.into_iter().filter(|(_, i)| i.kind == "local"));
    for (k, v) in plain.into_iter().flatten() {
        out.items.insert(k.clone(), Item { value: v.clone(), from: "policy".into(), kind: "value".into() });
    }
    out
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
    let plans: Vec<(&String, Plan)> = stages.iter().map(|s| (s, plan(p, s, &listed, user.as_deref(), ci))).collect();
    let report = |stage: &str, plan: &Plan, names: Vec<String>| {
        let shared: BTreeSet<&String> = plan.keep.values().filter(|w| w.kind == "shared").map(|w| &w.from).collect();
        SyncReport {
            stage: stage.into(),
            look_like_other_stage: shared.into_iter().filter(|n| names_other_stage(p, stage, n)).cloned().collect(),
            hidden: plan.hidden.clone(),
            plain: p.plain_despite_rules(stage),
            synced: names.len(),
            failed: Vec::new(),
            kept: BTreeMap::new(),
            no_text: Vec::new(),
            skipped: plan.skipped.clone(),
            ms: started.elapsed().as_millis(),
            names,
        }
    };
    if dry {
        let names = |stage: &str, plan: &Plan| {
            let plain = p.values.get(stage).into_iter().flat_map(|v| v.keys());
            plan.keep.keys().chain(plain).collect::<BTreeSet<_>>().into_iter().cloned().collect()
        };
        return Ok(plans.iter().map(|(s, plan)| report(s, plan, names(s, plan))).collect());
    }
    // One read per distinct secret. The SDK tries again after a throttled or dropped request.
    let wanted: BTreeSet<String> = plans.iter().flat_map(|(_, p)| p.keep.values().map(|w| w.from.clone())).collect();
    use futures_util::StreamExt;
    let reads = futures_util::stream::iter(wanted.into_iter().map(|n| {
        let sm = sm.clone();
        async move {
            let r = sm.get_secret_value().secret_id(&n).send().await;
            let r = match r {
                Ok(o) => o.secret_string().map_or(Read::NoText, |v| Read::Value(v.to_string())),
                Err(e) if e.as_service_error().is_some_and(|e| e.is_resource_not_found_exception()) => Read::NoText,
                Err(e) => Read::Failed(match (e.code(), e.message()) {
                    (Some(code), Some(m)) => format!("{code}: {}", m.chars().take(300).collect::<String>()),
                    _ => aws_err(&e),
                }),
            };
            (n, r)
        }
    }))
    .buffer_unordered(24)
    .collect::<Vec<_>>()
    .await;
    let read: BTreeMap<String, Read> = reads.into_iter().collect();

    let mut out = Vec::new();
    for (stage, plan) in &plans {
        let last = read_meta(root, stage).unwrap_or_default();
        let old = read_items(root, stage).unwrap_or_default();
        let new = fill(plan, &read, old, &last, p.values.get(*stage));
        let n = new.items.len();
        let any = plan.keep.values().any(|w| matches!(read.get(&w.from), Some(Read::Value(_))));
        let meta = Meta {
            stage: stage.to_string(),
            // When nothing could be read, the last sync is still the earlier one.
            synced_at: if any || new.failed.is_empty() { Some(now_ms()) } else { last.synced_at },
            source: p.source.kind.clone(),
            names: BTreeMap::new(),
            skipped: Vec::new(),
            failed: new.failed.keys().chain(&new.no_text).cloned().collect(),
            kept: new.kept.clone(),
        };
        write_items(root, stage, &new.items, meta)?;
        let unread = match new.failed.len() {
            0 => String::new(),
            f => format!(", {f} couldn't be read"),
        };
        audit(root, &who, "sync", stage, &format!("{n} from {}{unread}", p.source.kind), n, true);
        out.push(SyncReport {
            failed: new.failed.into_iter().collect(),
            kept: new.kept,
            no_text: new.no_text.into_iter().collect(),
            ..report(stage, plan, new.items.into_keys().collect())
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
