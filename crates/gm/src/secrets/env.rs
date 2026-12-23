//! The environment a command gets: the stage's set (or an app's), and `gm run`, which hands it
//! to a command with what agents may not have left out and its output redacted.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::approval::{self, Ask};
use super::audit::audit;
use super::database::{self, Database, Databases};
use super::envfile::{EnvFile, ambiguous};
use super::protect::{Protected, protect};
use super::proxy::Proxy;
use super::store::{Item, read_items};
use super::{Every, POLICY_FILE, Policy, PolicyFrom, detect_agent, load_policy, read_meta};
use anyhow::{Context, Result, anyhow, bail};

/// What a command gets: its variables, the app whose set they are, and how many were left out
/// because agents may not have them.
pub(super) struct Given {
    pub items: BTreeMap<String, Item>,
    pub app: Option<String>,
    pub withheld: usize,
    /// Secrets the variables hold only a placeholder for.
    pub protected: Vec<Protected>,
    /// Databases gm logs in to for the command.
    pub databases: Vec<Database>,
    /// Secrets left out until a person approves them.
    pub waiting: BTreeMap<String, Every>,
    /// Why a variable was left out, for the person or agent to fix.
    pub notes: Vec<String>,
}

/// The variables a command run from `cwd` gets in `stage`: the root set, or an app's set when
/// `cwd` is inside that app's folder.
pub(super) fn env_for(
    root: &Path,
    p: &Policy,
    stage: &str,
    cwd: &Path,
    agent: Option<&BTreeSet<String>>,
) -> Result<Given> {
    let rel = cwd.strip_prefix(root).ok().map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    Ok(given(read_items(root, stage)?, p, stage, &rel, agent))
}

/// The variables of a command run in the folder `rel`, by a person or by an agent with the names
/// approved for it: [`scope`], less
/// what the policy withholds from agents, by the name a secret is stored under and the one the
/// command would see.
pub(super) fn given(
    items: BTreeMap<String, Item>,
    p: &Policy,
    stage: &str,
    rel: &str,
    agent: Option<&BTreeSet<String>>,
) -> Given {
    let (all, app) = scope(items.clone(), p, stage, rel);
    let Some(approved) = agent else {
        return Given {
            items: all,
            app,
            withheld: 0,
            protected: Vec::new(),
            databases: Vec::new(),
            waiting: BTreeMap::new(),
            notes: Vec::new(),
        };
    };
    let allowed: BTreeMap<String, Item> = items.into_iter().filter(|(k, _)| !p.withheld(k)).collect();
    let (mut kept, app) = scope(allowed.clone(), p, stage, rel);
    kept.retain(|k, _| !p.withheld(k));
    let withheld = all.len() - kept.len();
    let waiting = hold_back(p, &allowed, &mut kept, approved);
    let (databases, notes) = database::plan(p, &allowed, &mut kept);
    let protected = protect(p, &allowed, &mut kept);
    Given { withheld, items: kept, app, protected, databases, waiting, notes }
}

/// Take out what needs a person's yes and has none. A copy under another name, or a value with
/// the secret inside, needs it as well.
fn hold_back(
    p: &Policy,
    all: &BTreeMap<String, Item>,
    kept: &mut BTreeMap<String, Item>,
    approved: &BTreeSet<String>,
) -> BTreeMap<String, Every> {
    let asked: Vec<(String, Every)> = kept
        .iter()
        .chain(all)
        .filter(|(_, i)| i.kind != "value" && !i.value.is_empty())
        .filter_map(|(n, i)| Some((i.value.clone(), p.approval(n)?)))
        .collect();
    let needs = |i: &Item| {
        let hits = asked.iter().filter(|(v, _)| i.value == *v || (v.len() >= 8 && i.value.contains(v)));
        hits.map(|(_, e)| *e).max()
    };
    let waiting: BTreeMap<String, Every> =
        kept.iter().filter(|(n, _)| !approved.contains(*n)).filter_map(|(n, i)| Some((n.clone(), needs(i)?))).collect();
    kept.retain(|n, _| !waiting.contains_key(n));
    waiting
}

/// The root set, or the set of the app whose folder `rel` is in.
pub(super) fn scope(
    mut items: BTreeMap<String, Item>,
    p: &Policy,
    stage: &str,
    rel: &str,
) -> (BTreeMap<String, Item>, Option<String>) {
    let mut app_out = None;
    for app in &p.apps {
        let mut moved = BTreeMap::new();
        if let Some(pre) = &app.strip_prefix {
            let names: Vec<String> = items.keys().filter(|k| k.starts_with(pre.as_str())).cloned().collect();
            for k in names {
                let short = k[pre.len()..].to_string();
                if app.take.is_empty() || app.take.contains(&short) {
                    moved.insert(short, items.remove(&k).unwrap());
                }
            }
        }
        let inside = !app.path.is_empty() && (rel == app.path || rel.starts_with(&format!("{}/", app.path)));
        if inside && app_out.is_none() {
            for s in &app.share {
                if let Some(i) = items.get(s) {
                    moved.insert(s.clone(), i.clone());
                }
            }
            for (k, v) in app.values.get(stage).into_iter().flatten() {
                moved.insert(k.clone(), Item { value: v.clone(), from: "policy".into(), kind: "value".into() });
            }
            app_out = Some((moved, app.path.clone()));
        }
    }
    match app_out {
        Some((m, path)) => (m, Some(path)),
        None => (items, None),
    }
}

pub(super) fn glob_match(pat: &str, s: &str) -> bool {
    globset::GlobBuilder::new(pat)
        .literal_separator(false)
        .build()
        .map(|g| g.compile_matcher().is_match(s))
        .unwrap_or(false)
}

#[derive(clap::Args)]
pub struct RunArgs {
    /// Stage (default: the policy's default_stage).
    #[arg(long)]
    stage: Option<String>,
    /// Replace secret values in the output (always on for agents).
    #[arg(long)]
    redact: bool,
    /// Agents: a secret that needs a person's approval; waits for the answer.
    #[arg(long, value_name = "NAME", value_delimiter = ',')]
    ask: Vec<String>,
    /// Also put the variables in a file, for programs that only read .env files: $GITTEM_ENV_FILE,
    /// and a link to it at PATH. It is outside the repository and removed when the command ends.
    /// E.g. gm run --env-file .env.local -- pnpm dev
    #[arg(long, value_name = "PATH", num_args = 0..=1)]
    env_file: Option<Option<PathBuf>>,
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
    command: Vec<String>,
}

/// Run a command with the stage's secrets in its environment. Agents: only stages and commands
/// the reviewed policy allows, denied names left out, output redacted.
pub fn run(root: &Path, args: &RunArgs) -> Result<i32> {
    let RunArgs { stage, redact, ask: wanted, env_file, command: cmd } = args;
    let agent = detect_agent();
    let (p, from) = match load_policy(root, agent.is_some()) {
        Ok(x) => x,
        Err(e) => {
            audit(root, &agent, "run", "", &cmd.join(" "), 0, false);
            return Err(e);
        }
    };
    let stage = stage.clone().unwrap_or_else(|| p.default_stage());
    let line = cmd.join(" ");
    if agent.is_some() {
        let deny = |why: String| -> Result<i32> {
            audit(root, &agent, "run", &stage, &line, 0, false);
            bail!("{why}")
        };
        if !p.agent_stages().contains(&stage) {
            return deny(format!(
                "agents may not use {stage} secrets here ({POLICY_FILE}, agents.stages: {})",
                p.agent_stages().join(", ")
            ));
        }
        if !p.agents.commands.is_empty() && !p.agents.commands.iter().any(|g| glob_match(g, &line)) {
            return deny(format!(
                "this command isn't one agents may run with secrets (agents.commands in {POLICY_FILE}): ask a person to add it, through review"
            ));
        }
    }
    let cwd = std::env::current_dir()?;
    let mut approved = if agent.is_some() { approval::approved(root, &stage) } else { BTreeSet::new() };
    let mut set = env_for(root, &p, &stage, &cwd, agent.as_ref().map(|_| &approved))?;
    if let Some(who) = &agent {
        let known = |n: &String| set.items.contains_key(n) || set.waiting.contains_key(n);
        if let Some(n) = wanted.iter().find(|n| !known(n)) {
            bail!("--ask {n}: agents have no {stage} secret of that name here (see `gm secrets list`)");
        }
        let names: BTreeSet<String> = wanted.iter().filter(|n| set.waiting.contains_key(*n)).cloned().collect();
        if let Some(every) = names.iter().filter_map(|n| set.waiting.get(n)).max().copied() {
            approval::ask(root, Ask { who, stage: &stage, names: names.clone(), every, command: &line, folder: &cwd })?;
            approved.extend(names);
            set = env_for(root, &p, &stage, &cwd, Some(&approved))?;
        }
    }
    let Given { mut items, app, withheld, protected, databases, waiting, notes } = set;
    if items.is_empty() && withheld == 0 && waiting.is_empty() {
        let m = read_meta(root, &stage);
        if m.is_none() {
            bail!("no {stage} secrets on this machine yet: run gm secrets sync --stage {stage}");
        }
    }
    let redact = *redact || agent.is_some();
    // Before anything runs: a proxy that can't start must not leave the command with less.
    let proxy = if protected.is_empty() { None } else { Some(Proxy::start(root, &agent, &stage, &protected)?) };
    let serving = if databases.is_empty() { None } else { Some(Databases::start(root, &agent, &stage, &databases)?) };
    if let Some(s) = &serving {
        items.extend(s.variables(&databases)?);
    }
    // The same variables, so a file holds nothing an agent's environment doesn't.
    let file = match env_file {
        Some(link) => Some(EnvFile::new(&items, link.as_ref().map(|l| cwd.join(l)).as_deref())?),
        None => None,
    };
    if let (Some(_), odd @ [_, ..]) = (&file, ambiguous(&items).as_slice()) {
        eprintln!("gm: programs may read {} from the file differently: it has quotes, $ or \\ mixed", odd.join(", "));
    }
    audit(
        root,
        &agent,
        "run",
        &stage,
        &format!("{line}{}", app.as_ref().map(|a| format!(" (in {a})")).unwrap_or_default()),
        items.len(),
        true,
    );
    if agent.is_some() {
        let src = match &from {
            PolicyFrom::Reviewed(r) => format!("reviewed policy on {r}"),
            PolicyFrom::Trusted => "trusted local policy".into(),
            PolicyFrom::Working => "local policy".into(),
        };
        eprintln!(
            "gm: {} {stage} secrets{} ({src}){}; values in output are replaced with [secret:NAME]",
            items.len(),
            app.as_ref().map(|a| format!(" for {a}")).unwrap_or_default(),
            if withheld > 0 { format!(", {withheld} withheld from agents") } else { String::new() }
        );
        if let Some(first) = waiting.keys().next() {
            let names = waiting.keys().cloned().collect::<Vec<_>>().join(", ");
            eprintln!(
                "gm: left out until a person approves: {names}. If the command needs one: gm run --ask {first} -- <command>"
            );
        }
        for d in &databases {
            eprintln!("gm: {} goes through gm, which logs in to {} for this command", d.name(), d.server());
        }
        for n in &notes {
            eprintln!("gm: {n}");
        }
        for s in &protected {
            eprintln!("gm: {} is a placeholder: gm puts the value into HTTPS requests to {}", s.name, s.hosts());
        }
    }
    let (prog, args) = cmd.split_first().ok_or_else(|| anyhow!("no command: gm run -- <command>"))?;
    let mut c = Command::new(prog);
    c.args(args).env("PATH", crate::toolchain::path_env()).env("GITTEM_SECRETS_STAGE", &stage);
    for (k, i) in &items {
        c.env(k, &i.value);
    }
    if let Some(p) = &proxy {
        c.envs(p.env());
    }
    if let Some(f) = &file {
        c.env("GITTEM_ENV_FILE", f.path());
    }
    if !redact {
        let st = c.status().with_context(|| format!("running {prog}"))?;
        return Ok(st.code().unwrap_or(1));
    }
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().with_context(|| format!("running {prog}"))?;
    let red = std::sync::Arc::new(Redactor::new(&with_values(items, &protected, &databases)));
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let r1 = red.clone();
    let t1 = std::thread::spawn(move || r1.pipe(out, std::io::stdout()));
    let r2 = red;
    let t2 = std::thread::spawn(move || r2.pipe(err, std::io::stderr()));
    let st = child.wait()?;
    let _ = t1.join();
    let _ = t2.join();
    Ok(st.code().unwrap_or(1))
}

/// What to redact: the values given, and those behind placeholders. A placeholder is no secret.
pub(super) fn with_values(
    mut items: BTreeMap<String, Item>,
    protected: &[Protected],
    databases: &[Database],
) -> BTreeMap<String, Item> {
    let passwords = || databases.iter().map(|d| &d.password);
    items.retain(|_, i| protected.iter().chain(passwords()).all(|s| s.placeholder != i.value));
    items.extend(passwords().map(|s| (s.name.clone(), s.item())));
    items.extend(protected.iter().map(|s| (s.name.clone(), s.item())));
    items
}

/// Replaces secret values (and each line of multi-line ones) in text. Values shorter than 6
/// characters are left alone: they'd match ordinary text (ports, "true").
pub struct Redactor {
    ac: Option<aho_corasick::AhoCorasick>,
    /// (value, the secret's name), longest value first.
    pats: Vec<(String, String)>,
}

impl Redactor {
    pub fn new(items: &BTreeMap<String, Item>) -> Self {
        let mut pats: Vec<(String, String)> = Vec::new();
        for (k, i) in items {
            if i.kind == "value" {
                continue;
            }
            let v = i.value.trim();
            let mut add = |s: &str| {
                if s.len() >= 6 {
                    pats.push((s.to_string(), k.clone()));
                }
            };
            add(v);
            // Encoded forms that turn up by accident: Basic-auth headers, URLs in logs.
            if v.len() >= 8 {
                use base64::Engine;
                let b = base64::engine::general_purpose::STANDARD.encode(v);
                add(b.trim_end_matches('='));
                let u: String = v
                    .bytes()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) {
                            (c as char).to_string()
                        } else {
                            format!("%{c:02X}")
                        }
                    })
                    .collect();
                if u != v {
                    add(&u);
                }
            }
            if v.contains('\n') {
                v.lines().map(str::trim).for_each(&mut add);
            }
        }
        // Longest first, so a value containing another is replaced whole.
        pats.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
        pats.dedup_by(|a, b| a.0 == b.0);
        let ac = (!pats.is_empty())
            .then(|| {
                aho_corasick::AhoCorasick::builder()
                    .match_kind(aho_corasick::MatchKind::LeftmostLongest)
                    .build(pats.iter().map(|p| &p.0))
                    .ok()
            })
            .flatten();
        Redactor { ac, pats }
    }

    /// Take what can be written from `pending`, values replaced and every other byte as it was. A
    /// tail that could be the start of a value stays there, unless this is the `end`.
    pub fn take(&self, pending: &mut Vec<u8>, end: bool) -> Vec<u8> {
        let Some(ac) = &self.ac else { return std::mem::take(pending) };
        let longest = self.pats.first().map_or(0, |p| p.0.len());
        // Where the rest of `pending` is the start of a value, and more of it could come.
        let mut open = (pending.len().saturating_sub(longest)..pending.len()).filter(|at| {
            let rest = &pending[*at..];
            !end && self.pats.iter().any(|(v, _)| v.len() > rest.len() && v.as_bytes().starts_with(rest))
        });
        let mut hold = open.next().unwrap_or(pending.len());
        let mut out = Vec::with_capacity(pending.len());
        let mut last = 0;
        for m in ac.find_iter(pending.as_slice()) {
            // One that starts at or after the hold could still turn out longer, or be another.
            if m.start() >= hold {
                break;
            }
            out.extend_from_slice(&pending[last..m.start()]);
            out.extend_from_slice(format!("[secret:{}]", self.pats[m.pattern().as_usize()].1).as_bytes());
            last = m.end();
            while hold < last {
                hold = open.next().unwrap_or(pending.len());
            }
        }
        out.extend_from_slice(&pending[last..hold]);
        pending.drain(..hold);
        out
    }

    /// Copy `r` to `w` as it comes, redacted.
    pub(super) fn pipe<R: Read, W: Write>(&self, mut r: R, mut w: W) {
        let mut chunk = vec![0; 64 << 10];
        let mut pending = Vec::new();
        loop {
            let n = match r.read(&mut chunk) {
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => 0,
            };
            pending.extend_from_slice(&chunk[..n]);
            let out = self.take(&mut pending, n == 0);
            if !out.is_empty() {
                // A reader that went away doesn't stop the command: keep draining its output.
                let _ = w.write_all(&out);
                let _ = w.flush();
            }
            if n == 0 {
                break;
            }
        }
    }
}
