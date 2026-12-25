//! Secrets: synced from the team's secret manager into an encrypted store on this machine, and
//! handed to commands at run time (`gm run`) instead of being written to .env files.
//!
//! What it guarantees, and what it doesn't:
//! - No plaintext secret files: values live encrypted (XChaCha20-Poly1305); the key is in the
//!   macOS keychain (readable by gm without a prompt, by other programs only with one), on Linux
//!   in the Secret Service when one is running, or else in a 0600 key file.
//! - Agents get secrets only as the reviewed policy allows: the policy is read from the default
//!   branch as merged (or a copy a human trusted with `gm secrets trust`), so an agent can't grant
//!   itself more by editing gittem.toml. Denied names are left out of its environment,
//!   commands can be limited to a list, and every use is in the audit log.
//! - Agents don't see values in command output: it is scanned and each value replaced with
//!   [secret:NAME]. This is best-effort, not a boundary: a program an agent wrote can still
//!   encode a value it was given.
//! - A secret under `agents.proxy` never enters the agent's command: it gets a placeholder, and
//!   gm puts the value into requests to the hosts the policy lists (proxy.rs). The same goes for
//!   the passwords of `agents.databases`, which gm logs in to for the command (database.rs).
//!
//! Nothing here prints a value, except `gm secrets get` for a person at a terminal.

mod agent;
mod approval;
mod audit;
mod cli;
mod command;
mod copies;
mod database;
mod env;
mod envfile;
mod harness;
mod import;
#[cfg(any(target_os = "linux", test))]
mod keyring;
mod protect;
mod proxy;
mod redact;
mod store;
mod sync;
mod view;

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

pub use agent::{clear_stale_agent_marks, detect_agent, mark_agent_process};
pub use approval::{ask_call, decide, requests};
pub use audit::read_audit;
pub use cli::{Cmd, cli};
pub use command::exit_code;
pub use env::{KEPT_OUTPUT, RunArgs, run, stored_values, without_values};
pub use harness::{protect_from_agents, protects, stop_protecting};
pub use redact::Redactor;
pub use store::{dir, keystore, read_meta};
pub use sync::sync;
pub use view::view;

/// How messages name the policy.
pub const POLICY: &str = "`secrets` in gittem.toml";

// ---------------------------------------------------------------- policy

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Policy {
    pub source: Source,
    /// Stages (environments) the source holds, e.g. development, test, production.
    pub stages: Vec<String>,
    pub default_stage: Option<String>,
    pub naming: Naming,
    /// Secrets with any of these tags are synced only in CI (CI=true), never to laptops.
    pub skip_tags: BTreeMap<String, String>,
    /// Secrets that belong to one person. Only the caller's own are synced.
    pub personal: Vec<Personal>,
    /// Per stage: another stage's secret exposed under a name of its own.
    pub cross_stage: BTreeMap<String, Vec<Cross>>,
    /// Per stage: plain values (placeholders, local URLs) that win over synced ones.
    pub values: BTreeMap<String, BTreeMap<String, String>>,
    /// Folders that get their own set (e.g. a web app), when a command runs inside them.
    pub apps: Vec<App>,
    pub agents: Agents,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(default)]
pub struct Source {
    /// aws-secrets-manager (more to come: 1Password, Vault, Infisical, Doppler).
    pub kind: String,
    pub region: Option<String>,
    /// AWS profile; AWS_PROFILE wins when set.
    pub profile: Option<String>,
}

impl Default for Source {
    fn default() -> Self {
        Source { kind: "aws-secrets-manager".into(), region: None, profile: None }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(default)]
pub struct Naming {
    /// STAGE_NAME belongs to that stage and is used as NAME.
    pub stage_prefix: bool,
    /// Names without any stage's prefix are shared by every stage.
    pub shared: bool,
}

impl Default for Naming {
    fn default() -> Self {
        Naming { stage_prefix: true, shared: true }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Personal {
    /// Regex over the secret name; `{STAGE}` is the stage in capitals; group `user` is whose it is.
    #[serde(rename = "match")]
    pub pattern: String,
    /// Also expose the caller's own under this name; `{group}` fills from the match.
    #[serde(rename = "as", default)]
    pub alias: Option<String>,
}

impl Personal {
    fn regex(&self, stage: &str) -> Result<regex::Regex, regex::Error> {
        regex::Regex::new(&self.pattern.replace("{STAGE}", &stage.to_uppercase()))
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Cross {
    pub from: String,
    pub name: String,
    #[serde(rename = "as")]
    pub alias: String,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
#[serde(default)]
pub struct App {
    pub path: String,
    /// Synced names with this prefix move to the app, without it (DASHBOARD_X -> X).
    pub strip_prefix: Option<String>,
    /// Only these names (after the prefix is stripped) move; empty: all with the prefix.
    pub take: Vec<String>,
    /// Names the app shares with the root set.
    pub share: Vec<String>,
    pub values: BTreeMap<String, BTreeMap<String, String>>,
}

/// A key gm doesn't know is an error: a misspelt `deny` would otherwise look as if it applied.
#[derive(Deserialize, Serialize, Clone, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Agents {
    /// Stages agents may run with (default: only the default stage).
    pub stages: Vec<String>,
    /// Names (globs) never given to agents.
    pub deny: Vec<String>,
    /// If set, agents may run only commands matching one of these globs.
    pub commands: Vec<String>,
    /// Secrets agents use without getting them: their commands get a placeholder, and gm puts
    /// the value into requests to the hosts listed.
    pub proxy: Vec<ProxyRule>,
    /// Postgres databases agents use without getting the password: gm logs in for them.
    pub databases: Vec<DatabaseRule>,
    /// Secrets agents get only after a person said yes (`gm run --ask`).
    pub approve: Vec<ApproveRule>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct ApproveRule {
    /// The secret's name (a glob).
    pub name: String,
    #[serde(default)]
    pub every: Every,
}

/// What one approval is good for.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Every {
    #[default]
    Session,
    Run,
}

/// The variables that say how to reach a database: a URL, or its parts. gm points them at itself.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(untagged)]
pub enum DatabaseRule {
    Url(UrlRule),
    Parts(PartsRule),
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct UrlRule {
    /// The variable with a `postgres://` URL (a glob).
    pub url: String,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct PartsRule {
    pub password: String,
    pub host: String,
    /// gm sets this one even where the database has the usual port, 5432.
    pub port: String,
    pub user: String,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct ProxyRule {
    /// The secret's name (a glob).
    pub name: String,
    /// `api.example.com`, `*.example.com` or `api.example.com:8443`.
    pub hosts: Vec<String>,
    /// Also replace the placeholder in the URL, for APIs that take the key there.
    #[serde(default)]
    pub url: bool,
}

impl Policy {
    /// Read a policy, and refuse one with a pattern that can't match anything: a rule that is
    /// there and does nothing gives agents what it was meant to keep from them.
    pub fn parse(text: &str) -> Result<Policy> {
        let mut p: Policy = crate::config::yaml(text).map_err(|e| anyhow!("{POLICY}: {e}"))?;
        for a in &mut p.apps {
            a.path = plain_path(&a.path);
        }
        let a = &p.agents;
        let globs = (a.deny.iter().map(|g| ("deny", g)))
            .chain(a.commands.iter().map(|g| ("commands", g)))
            .chain(a.proxy.iter().map(|r| ("proxy", &r.name)))
            .chain(a.approve.iter().map(|r| ("approve", &r.name)))
            .chain(a.databases.iter().filter_map(|r| match r {
                DatabaseRule::Url(r) => Some(("databases", &r.url)),
                DatabaseRule::Parts(_) => None,
            }));
        for (key, g) in globs {
            env::glob(g).with_context(|| format!("{POLICY}, agents.{key}: `{g}` isn't a pattern"))?;
        }
        for r in &p.personal {
            r.regex("stage")
                .with_context(|| format!("{POLICY}, personal: `{}` isn't a regular expression", r.pattern))?;
        }
        Ok(p)
    }
    /// As agents use it: a key gm doesn't know is refused too, since it can be a rule for them
    /// with a typo, such as `agent:`.
    fn parse_for_agents(text: &str) -> Result<Policy> {
        let p = Policy::parse(text)?;
        let unknown = Policy::unknown_keys(text);
        if !unknown.is_empty() {
            bail!("agents get no secrets until it is fixed: {}", unknown.join("; "));
        }
        Ok(p)
    }
    /// The top-level keys gm doesn't know, each with the nearest one it does.
    pub fn unknown_keys(text: &str) -> Vec<String> {
        use serde_yaml_ng::Value;
        let Ok(Value::Mapping(here)) = serde_yaml_ng::from_str(text) else { return Vec::new() };
        let Ok(Value::Mapping(all)) = serde_yaml_ng::to_value(Policy::default()) else { return Vec::new() };
        let known: Vec<&str> = all.keys().filter_map(Value::as_str).collect();
        let strange = here.keys().filter(|k| !k.as_str().is_some_and(|k| known.contains(&k)));
        strange
            .map(|k| {
                let k = k.as_str().map(crate::text::visible).unwrap_or_else(|| "(not a name)".into());
                let hint = crate::text::nearest(&k, &known).map(|n| format!(", did you mean `{n}`?"));
                format!("{POLICY} has the key `{k}`, which gm doesn't know{}", hint.unwrap_or_default())
            })
            .collect()
    }
    pub fn default_stage(&self) -> String {
        self.default_stage.clone().or_else(|| self.stages.first().cloned()).unwrap_or_else(|| "development".into())
    }
    /// Whether agents don't get the synced secret `name`: `agents.deny` matches it, or the name
    /// it has inside an app that strips its prefix.
    pub fn withheld(&self, name: &str) -> bool {
        self.names_of(name).iter().any(|n| self.agents.deny.iter().any(|g| env::glob_match(g, n)))
    }
    /// The rules under which agents get only a placeholder for the synced secret `name`.
    pub fn proxied(&self, name: &str) -> Vec<&ProxyRule> {
        let names = self.names_of(name);
        self.agents.proxy.iter().filter(|r| names.iter().any(|n| env::glob_match(&r.name, n))).collect()
    }
    /// Whether agents need a person's yes for the synced secret `name`, and how often.
    pub fn approval(&self, name: &str) -> Option<Every> {
        let names = self.names_of(name);
        let rules = self.agents.approve.iter().filter(|r| names.iter().any(|n| env::glob_match(&r.name, n)));
        rules.map(|r| r.every).max()
    }
    /// Whether the synced secret `name` holds the password of a database gm logs in to for agents.
    pub fn is_database(&self, name: &str) -> bool {
        let names = self.names_of(name);
        self.agents.databases.iter().any(|r| match r {
            DatabaseRule::Url(r) => names.iter().any(|n| env::glob_match(&r.url, n)),
            DatabaseRule::Parts(r) => names.contains(&r.password.as_str()),
        })
    }
    /// The plain values of `stage` that agents get although a rule for them matches the name. The
    /// rule isn't for these: the policy itself shows them to everyone.
    pub fn plain_despite_rules(&self, stage: &str) -> Vec<String> {
        let ruled = |n: &&String| self.approval(n).is_some() || !self.proxied(n).is_empty() || self.is_database(n);
        let plain = self.values.get(stage).into_iter().flat_map(|v| v.keys());
        plain.filter(|n| !self.withheld(n)).filter(ruled).cloned().collect()
    }
    /// The hosts gm puts the synced secret `name` into requests to, when agents get a placeholder.
    pub fn proxy_hosts(&self, name: &str) -> Vec<&str> {
        let mut h: Vec<&str> = self.proxied(name).iter().flat_map(|r| r.hosts.iter().map(String::as_str)).collect();
        h.sort_unstable();
        h.dedup();
        h
    }
    /// `name`, and the names it has inside apps that strip its prefix.
    fn names_of<'a>(&self, name: &'a str) -> Vec<&'a str> {
        let short = self.apps.iter().filter_map(|a| {
            let s = a.strip_prefix.as_deref().and_then(|p| name.strip_prefix(p))?;
            (a.take.is_empty() || a.take.iter().any(|t| t == s)).then_some(s)
        });
        std::iter::once(name).chain(short).collect()
    }
    fn agent_stages(&self) -> Vec<String> {
        if self.agents.stages.is_empty() { vec![self.default_stage()] } else { self.agents.stages.clone() }
    }
}

/// Where the policy in force came from.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum PolicyFrom {
    /// As merged on the default branch.
    Reviewed(String),
    /// The working copy, trusted by a person with `gm secrets trust`.
    Trusted,
    /// The working copy, unreviewed (fine for people, not for agents).
    Working,
}

/// The policy in the checkout, as text. An error when the file it is in can't be read.
fn working_policy(root: &Path) -> Result<Option<String>> {
    crate::config::section(root, None, crate::config::Section::Secrets).map_err(|e| anyhow!("{e}"))
}

fn reviewed_policy(root: &Path) -> Result<Option<(String, String)>> {
    // Only what the remote has: a local branch is something an agent can commit to itself.
    let Some((r, shown)) = crate::branches::reviewed_ref(root) else { return Ok(None) };
    let text = crate::config::section(root, Some(&r), crate::config::Section::Secrets);
    Ok(text.map_err(|e| anyhow!("on {shown}: {e}"))?.map(|text| (text, shown)))
}

/// Whether a person trusted this text for agents (`gm secrets trust`).
pub fn is_trusted(root: &Path, text: &str) -> bool {
    trusted_hash(root).as_deref() == Some(&hash(text))
}

pub fn load_policy(root: &Path, agent: bool) -> Result<(Policy, PolicyFrom)> {
    let working = working_policy(root);
    if agent {
        let parse = Policy::parse_for_agents;
        if let Ok(Some(w)) = &working
            && is_trusted(root, w)
        {
            return Ok((parse(w)?, PolicyFrom::Trusted));
        }
        let (text, r) = reviewed_policy(root)?.ok_or_else(|| {
            anyhow!("agents use secrets only under a reviewed policy: merge `[secrets]` in gittem.toml into the default branch on origin, or ask a person to run `gm secrets trust`")
        })?;
        return Ok((parse(&text)?, PolicyFrom::Reviewed(r)));
    }
    match working? {
        Some(w) => {
            let from = if is_trusted(root, &w) {
                PolicyFrom::Trusted
            } else if reviewed_policy(root).ok().flatten().is_some_and(|(t, _)| t == w) {
                PolicyFrom::Reviewed("default branch".into())
            } else {
                PolicyFrom::Working
            };
            Ok((Policy::parse(&w)?, from))
        }
        None => bail!("no `[secrets]` in gittem.toml here: see https://gittem.com/docs/guide/secrets/"),
    }
}

/// What a person should know about the checkout's policy. It keeps working for them, without what
/// the key was for; agents are refused.
pub fn policy_warnings(root: &Path) -> Vec<String> {
    let text = working_policy(root).ok().flatten().unwrap_or_default();
    Policy::unknown_keys(&text)
}

/// Apps in the checkout's policy whose folder isn't there, so no command gets their secrets.
pub fn missing_apps(root: &Path) -> Vec<String> {
    let text = working_policy(root).ok().flatten().unwrap_or_default();
    let apps = Policy::parse(&text).map(|p| p.apps).unwrap_or_default();
    let missing = apps.iter().filter(|a| a.path.is_empty() || !root.join(&a.path).is_dir());
    missing
        .map(|a| {
            let path = if a.path.is_empty() { "." } else { &a.path };
            let but = a.strip_prefix.as_ref().map(|p| format!(", and the other commands don't get `{p}*` either"));
            format!(
                "{POLICY}, apps: `{}` isn't a folder inside this checkout, so no command gets that app's secrets{}.",
                crate::text::visible(path),
                crate::text::visible(&but.unwrap_or_default())
            )
        })
        .collect()
}

/// `./web/` and `web` name the same folder.
fn plain_path(p: &str) -> String {
    p.trim().replace('\\', "/").split('/').filter(|c| !matches!(*c, "" | ".")).collect::<Vec<_>>().join("/")
}

/// Say it at a terminal.
pub fn warn_about_policy(root: &Path) {
    for w in policy_warnings(root) {
        eprintln!("warning: {w} It is ignored, and agents get no secrets from this copy.");
    }
    for w in missing_apps(root) {
        eprintln!("warning: {w}");
    }
}

fn hash(s: &str) -> String {
    blake3::hash(s.as_bytes()).to_hex()[..32].to_string()
}

fn trusted_hash(root: &Path) -> Option<String> {
    std::fs::read_to_string(dir(root).join("trusted-policy")).ok().map(|s| s.trim().to_string())
}

#[cfg(test)]
mod tests;
