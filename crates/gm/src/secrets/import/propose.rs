//! From what the inputs say to a policy: gm's naming rules where they fit, a rename or an app's
//! set where they don't, and a note where gm has no rule for it.

use std::collections::{BTreeMap, BTreeSet};

use super::text::rx;
use super::{Found, Give};

pub(super) struct Proposal {
    pub yaml: String,
    pub summary: String,
    pub notes: Vec<String>,
}

/// Which stages a secret's name is for.
#[derive(Clone, PartialEq, Debug)]
enum Bound {
    /// `{STAGE}_NAME`
    Each,
    /// `PRODUCTION_NAME`, written out
    One(String),
    Shared,
}

/// (the name without a stage, which stages it is for), or why gm can't sync it.
fn bound(secret: &str, stages: &[String]) -> Result<(String, Bound), String> {
    let plain = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if let Some(n) = secret.strip_prefix("{STAGE}_").filter(|n| plain(n)) {
        return Ok((n.to_string(), Bound::Each));
    }
    if secret.contains(['{', '}']) {
        return Err("its secret's name is built from something gm couldn't work out".into());
    }
    if !plain(secret) || !secret.contains('_') {
        return Err(format!("gm syncs names like STAGE_API_KEY or API_KEY, and `{secret}` isn't one"));
    }
    for s in stages {
        if let Some(n) = secret.to_uppercase().strip_prefix(&format!("{}_", s.to_uppercase())) {
            return Ok((n.to_string(), Bound::One(s.clone())));
        }
    }
    Ok((secret.to_uppercase(), Bound::Shared))
}

pub(super) fn propose(found: &Found, from: &str) -> Proposal {
    let mut notes = found.notes.clone();
    let mut stages = found.stages.clone();
    // Stages that only show in the secrets' names.
    for g in &found.gives {
        for s in ["development", "staging", "production"] {
            if g.secret.to_uppercase().starts_with(&format!("{}_", s.to_uppercase())) && !stages.iter().any(|x| x == s)
            {
                stages.push(s.into());
            }
        }
    }
    if stages.is_empty() {
        notes.push("the stages: development is a guess".into());
        stages.push("development".into());
    }
    let default = found.default_stage.clone().filter(|d| stages.contains(d)).unwrap_or_else(|| {
        let local = ["development", "dev"].iter().find(|d| stages.iter().any(|s| s == *d));
        local.map(|d| d.to_string()).unwrap_or_else(|| stages[0].clone())
    });

    let mut personal: Vec<(String, String)> = Vec::new();
    let mut names: Vec<(Give, String, Bound)> = Vec::new();
    let user = rx(r"^\{STAGE\}_(\w+?)_?\{(?i:\w*user\w*|\w*email\w*|\w*person\w*|whoami|me)\}$");
    let place = |g: &Give| if g.line > 0 { format!("line {}: {}", g.line, g.env) } else { g.env.clone() };
    for g in &found.gives {
        if let Some(c) = user.captures(&g.secret) {
            let rule = (format!("^{{STAGE}}_{}_(?P<user>[a-z0-9_-]+)$", &c[1]), g.env.clone());
            if !personal.contains(&rule) {
                notes.push(format!("{}: check the personal rule, which gives each person only their own", place(g)));
                personal.push(rule);
            }
            continue;
        }
        match bound(&g.secret, &stages) {
            Ok((n, b)) => names.push((g.clone(), n, b)),
            Err(why) => notes.push(format!("{}: {why}", place(g))),
        }
    }

    let mut cross: BTreeMap<String, BTreeSet<(String, String, String)>> = BTreeMap::new();
    // The secret under another name, where gm's rule wouldn't give it that one.
    let mut rename = |g: &Give, n: &str, b: &Bound, notes: &mut Vec<String>| match b {
        Bound::Each => {
            for s in &stages {
                cross.entry(s.clone()).or_default().insert((s.clone(), n.into(), g.env.clone()));
            }
            true
        }
        Bound::One(from) => {
            for s in &stages {
                cross.entry(s.clone()).or_default().insert((from.clone(), n.into(), g.env.clone()));
            }
            true
        }
        Bound::Shared => {
            notes.push(format!("{}: gm can't rename {n}, which every stage shares, so it stays {n}", place(g)));
            false
        }
    };

    let folders: BTreeSet<&str> = names.iter().map(|(g, ..)| g.folder.as_str()).filter(|f| !f.is_empty()).collect();
    let mut root: BTreeSet<String> = BTreeSet::new();
    for (g, n, b) in names.iter().filter(|(g, ..)| g.folder.is_empty()) {
        // One stage's secret that the script uses in every stage.
        let only = match b {
            Bound::One(s) => {
                names.iter().filter(|(o, m, _)| o.env == g.env && m == n).all(|(.., o)| *o == Bound::One(s.clone()))
            }
            _ => false,
        };
        if (*n != g.env || (only && stages.len() > 1)) && !rename(g, n, b, &mut notes) {
            root.insert(n.clone());
            continue;
        }
        root.insert(g.env.clone());
    }
    let mut apps = String::new();
    for f in &folders {
        let mine: Vec<&(Give, String, Bound)> = names.iter().filter(|(g, ..)| g.folder == *f).collect();
        let mut prefixes: BTreeMap<&str, usize> = BTreeMap::new();
        for (g, n, _) in &mine {
            if let Some(p) = n.strip_suffix(g.env.as_str()).filter(|p| p.ends_with('_')) {
                *prefixes.entry(p).or_default() += 1;
            }
        }
        let prefix = prefixes.into_iter().max_by_key(|(_, n)| *n).map(|(p, _)| p);
        let (mut take, mut share) = (BTreeSet::new(), BTreeSet::new());
        for (g, n, b) in &mine {
            if prefix.is_some_and(|p| *n == format!("{p}{}", g.env)) {
                take.insert(g.env.clone());
            } else if *n == g.env || rename(g, n, b, &mut notes) {
                share.insert(g.env.clone());
            } else {
                share.insert(n.clone());
            }
        }
        apps += &format!("  - path: {}\n", quoted(f));
        if let Some(p) = prefix {
            apps += &format!("    strip_prefix: {p}   # {p}X is X in {f}\n");
            if root.iter().any(|r| r.starts_with(p)) {
                apps += &list("    take", &take);
            }
        }
        if !share.is_empty() {
            apps += &list("    share", &share);
        }
        let own = values(found, f, 8);
        if !own.is_empty() {
            apps += "    values:\n";
            for s in &stages {
                apps += &format!("      {s}:\n{own}");
            }
        }
    }

    let mut y = format!(
        "# Proposed by `gm secrets import` from {}. It holds no values. Check it before you commit it.\n",
        from.replace('\n', " ")
    );
    y += "# What each setting does: https://gittem.com/docs/guide/secrets/\nsource:\n  kind: aws-secrets-manager\n";
    y += &found.region.as_ref().map_or("  # region: us-east-1\n".into(), |r| format!("  region: {}\n", quoted(r)));
    y += &found.profile.as_ref().map_or("  # profile: myteam\n".into(), |p| format!("  profile: {}\n", quoted(p)));
    y += &format!("stages: [{}]\ndefault_stage: {default}\nnaming:\n", stages.join(", "));
    let each = names.iter().any(|(.., b)| *b != Bound::Shared);
    let shared: BTreeSet<&str> =
        names.iter().filter(|(.., b)| *b == Bound::Shared).map(|(_, n, _)| n.as_str()).collect();
    y += &format!("  stage_prefix: true   # {}_API_KEY is API_KEY in {default}\n", default.to_uppercase());
    y += &format!("  shared: {}\n", !shared.is_empty() || !each);
    if !personal.is_empty() {
        y += "personal:\n";
        for (m, e) in &personal {
            y += &format!("  - match: '{m}'\n    as: {e}\n");
        }
    }
    if !cross.is_empty() {
        y += "cross_stage:   # secrets given under another name\n";
        for (s, all) in &cross {
            y += &format!("  {s}:\n");
            for (from, n, e) in all {
                y += &format!("    - {{ from: {from}, name: {n}, as: {e} }}\n");
            }
        }
    }
    let plain = values(found, "", 4);
    if !plain.is_empty() {
        y += "values:\n";
        for s in &stages {
            y += &format!("  {s}:\n{plain}");
        }
    }
    if !apps.is_empty() {
        y += &format!("apps:\n{apps}");
    }
    y += &format!("agents:\n  stages: [{default}]\n");
    let all: BTreeSet<&str> = names.iter().map(|(g, ..)| g.env.as_str()).collect();
    if all.contains("DATABASE_URL") {
        y += "  # So that agents use the database without its password:\n  # databases:\n  #   - { url: DATABASE_URL }\n";
    }
    y += "  # Names agents never get, and API keys they use without having them: see the guide.\n  deny: []\n";
    if !root.is_empty() {
        y += "# The script gave the root these. gm syncs every secret the rules above match:\n";
        for chunk in root.iter().collect::<Vec<_>>().chunks(4) {
            y += &format!("#   {}\n", chunk.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" "));
        }
    }
    let secrets: BTreeSet<&str> = names.iter().map(|(g, ..)| g.secret.as_str()).collect();
    let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    let mut summary = format!(
        "{} from {}, {}",
        count(all.len(), "variable"),
        count(secrets.len(), "secret"),
        count(stages.len(), "stage")
    );
    if !folders.is_empty() {
        summary += &format!(", {} with a set of its own", count(folders.len(), "folder"));
    }
    let mut seen = BTreeSet::new();
    notes.retain(|n| seen.insert(n.clone()));
    Proposal { yaml: y, summary, notes }
}

fn values(found: &Found, folder: &str, indent: usize) -> String {
    let mine: BTreeMap<&str, &str> =
        found.values.iter().filter(|v| v.0 == folder).map(|(_, k, v)| (k.as_str(), v.as_str())).collect();
    mine.iter().map(|(k, v)| format!("{}{k}: \"{v}\"\n", " ".repeat(indent))).collect()
}

fn list(key: &str, names: &BTreeSet<String>) -> String {
    format!("{key}: [{}]\n", names.iter().cloned().collect::<Vec<_>>().join(", "))
}

/// A YAML scalar that stays one, whatever is in it.
fn quoted(s: &str) -> String {
    if rx(r"^[A-Za-z][\w./@-]*$").is_match(s) { s.into() } else { serde_json::to_string(s).unwrap_or_default() }
}
