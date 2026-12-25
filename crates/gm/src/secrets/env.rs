//! The environment a command gets: the stage's set (or an app's), and `gm run`, which hands it
//! to a command with what agents may not have left out and its output redacted.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use super::approval::{self, Ask};
use super::audit::audit;
use super::command;
use super::copies;
use super::database::{self, Database, Databases};
use super::envfile::{EnvFile, ambiguous};
use super::protect::{Protected, protect};
use super::proxy::Proxy;
use super::redact::Redactor;
use super::store::{Item, read_items};
use super::sync::places;
use super::{Every, POLICY, Policy, PolicyFrom, detect_agent, load_policy, read_meta};
use crate::text::command_line;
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
    let (items, strange): (BTreeMap<_, _>, BTreeMap<_, _>) =
        items.into_iter().partition(|(k, i)| places(p, stage, k, &i.kind, &i.from));
    let allowed: BTreeMap<String, Item> = items.into_iter().filter(|(k, _)| !p.withheld(k)).collect();
    let (mut kept, app) = scope(allowed.clone(), p, stage, rel);
    kept.retain(|k, _| !p.withheld(k));
    let withheld = all.len() - kept.len();
    let waiting = hold_back(p, &allowed, &mut kept, approved);
    let (databases, mut notes) = database::plan(p, &allowed, &mut kept);
    if !strange.is_empty() {
        let names = strange.into_keys().collect::<Vec<_>>().join(", ");
        notes.push(format!(
            "left out, because the reviewed policy doesn't put them in {stage} under these names: {names}. \
             If it should now, run gm secrets sync --stage {stage}"
        ));
    }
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
        let hits = asked.iter().filter(|(v, _)| copies::holds(&i.value, v));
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

pub(super) fn glob(pat: &str) -> Result<globset::Glob, globset::Error> {
    globset::GlobBuilder::new(pat).literal_separator(false).build()
}

/// `Policy::parse` refuses a pattern that isn't one.
pub(super) fn glob_match(pat: &str, s: &str) -> bool {
    glob(pat).is_ok_and(|g| g.compile_matcher().is_match(s))
}

/// Set for what gittem runs and keeps the output of (jobs, services, worktree steps): agents can
/// read it later, so every `gm run` in there redacts, whoever asked for it.
pub const KEPT_OUTPUT: &str = "GITTEM_REDACT";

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
    /// Give the command only this secret, and fail when it can't have it. Repeat for more.
    #[arg(long, value_name = "NAME", value_delimiter = ',')]
    only: Vec<String>,
    /// Also put the variables in a file, for programs that only read .env files: $GITTEM_ENV_FILE,
    /// and a link to it at PATH. It is outside the repository and removed when the command ends.
    /// E.g. gm run --env-file .env.local -- pnpm dev
    #[arg(long, value_name = "PATH", num_args = 0..=1)]
    env_file: Option<Option<PathBuf>>,
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
    command: Vec<String>,
}

/// The stages stored for this repository, whatever its policy says.
fn stored_stages(root: &Path) -> Vec<String> {
    let files = std::fs::read_dir(super::store::dir(root)).into_iter().flatten().flatten();
    files.filter_map(|f| Some(f.file_name().to_str()?.strip_suffix(".enc")?.to_string())).collect()
}

/// A command line for the log and for a person who approves it, without the values of these stages.
fn no_values(root: &Path, stages: &[String], cmd: &[String]) -> String {
    without(cmd, &hiding(root, stages))
}

/// What finds the values of each stage kept for this repository. Empty when it keeps none.
pub fn stored_values(root: &Path) -> Vec<Redactor> {
    stored_stages(root).iter().filter_map(|s| Some(Redactor::new(&read_items(root, s).ok()?))).collect()
}

/// What takes the values of these stages out of a text.
fn hiding(root: &Path, stages: &[String]) -> impl Fn(&str) -> String + use<> {
    let all: Vec<Redactor> = stages.iter().map(|s| Redactor::new(&read_items(root, s).unwrap_or_default())).collect();
    move |t| all.iter().fold(t.to_string(), |t, r| r.text(&t))
}

/// `cmd` as typed into a shell, with `hide` applied.
pub(super) fn without(cmd: &[String], hide: &dyn Fn(&str) -> String) -> String {
    let words: Vec<String> = cmd.iter().map(|w| hide(w)).collect();
    // A value with spaces, typed without quotes, is in several words: only the plain line shows it.
    let plain = hide(&cmd.join(" "));
    if plain == words.join(" ") { hide(&command_line(&words)) } else { plain }
}

/// Text for a file or a page, without the values of any secret kept here for this repository.
pub fn without_values(root: &Path, text: &str) -> String {
    hiding(root, &stored_stages(root))(text)
}

/// Leave a command only the secrets in `only`, and refuse one that can't be given: a program that
/// names what it needs is told why it didn't get it, instead of failing later without it.
pub(super) fn narrow(set: &mut Given, only: &[String], stage: &str) -> Result<()> {
    if only.is_empty() {
        return Ok(());
    }
    // One database can be under several names.
    let has = |d: &Database, n: &str| d.name().split(", ").any(|x| x == n);
    for n in only {
        if set.waiting.contains_key(n) {
            bail!("{n} needs a person's approval ({POLICY}, agents.approve): gm run --ask {n}");
        }
        let given = set.items.contains_key(n) || set.databases.iter().any(|d| has(d, n));
        if !given {
            bail!("no {n} in {stage} here, or it is withheld from agents (see `gm secrets list`)");
        }
    }
    set.items.retain(|n, _| only.contains(n));
    // A placeholder can be in a variable of another name.
    set.protected.retain(|p| set.items.values().any(|i| i.value.contains(&p.placeholder)));
    set.databases.retain(|d| only.iter().any(|n| has(d, n)));
    set.waiting.clear();
    Ok(())
}

/// Run a command with the stage's secrets in its environment, or `only` some of them. Agents: only
/// stages and commands the reviewed policy allows, denied names left out, output redacted.
pub fn run(root: &Path, args: &RunArgs) -> Result<i32> {
    let RunArgs { stage, redact, ask: wanted, only, env_file, command: cmd } = args;
    let agent = detect_agent();
    let (p, from) = match load_policy(root, agent.is_some()) {
        Ok(x) => x,
        Err(e) => {
            audit(root, &agent, "run", "", &no_values(root, &stored_stages(root), cmd), 0, false);
            return Err(e);
        }
    };
    if agent.is_none() {
        super::warn_about_policy(root);
    }
    let stage = stage.clone().unwrap_or_else(|| p.default_stage());
    let typed = cmd.join(" ");
    // A shell may have put a value into the command, and the log and requests are shown to others.
    let line = no_values(root, std::slice::from_ref(&stage), cmd);
    if agent.is_some() {
        let deny = |why: String| -> Result<i32> {
            audit(root, &agent, "run", &stage, &no_values(root, &stored_stages(root), cmd), 0, false);
            bail!("{why}")
        };
        if !p.agent_stages().contains(&stage) {
            return deny(format!(
                "agents may not use {stage} secrets here ({POLICY}, agents.stages: {})",
                p.agent_stages().join(", ")
            ));
        }
        if !p.agents.commands.is_empty() && !p.agents.commands.iter().any(|g| glob_match(g, &typed)) {
            return deny(format!(
                "this command isn't one agents may run with secrets (agents.commands in {POLICY}): ask a person to add it, through review"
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
    if let Err(e) = narrow(&mut set, only, &stage) {
        audit(root, &agent, "run", &stage, &line, 0, false);
        return Err(e);
    }
    let Given { mut items, app, withheld, protected, databases, waiting, notes } = set;
    if items.is_empty() && withheld == 0 && waiting.is_empty() {
        let m = read_meta(root, &stage);
        if m.is_none() {
            bail!("no {stage} secrets on this machine yet: run gm secrets sync --stage {stage}");
        }
    }
    let kept = std::env::var_os(KEPT_OUTPUT).is_some_and(|v| !v.is_empty());
    let redact = *redact || agent.is_some() || kept;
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
    if no_secrets(&items, &protected, &databases) && file.is_none() {
        c.envs(crate::build_cache::env(&std::env::current_dir().unwrap_or_default()));
    } else {
        crate::build_cache::without(&mut c);
    }
    if !redact && file.is_none() && proxy.is_none() && serving.is_none() {
        return Err(command::replace(c)).with_context(|| format!("running {prog}"));
    }
    if redact {
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
    }
    let mut running = command::start(&mut c)?;
    let red = Arc::new(Redactor::new(&with_values(items, &protected, &databases)));
    let out = running.child.stdout.take().map(|o| {
        let r = red.clone();
        std::thread::spawn(move || r.pipe(o, std::io::stdout()))
    });
    let err = running.child.stderr.take().map(|e| std::thread::spawn(move || red.pipe(e, std::io::stderr())));
    let st = running.wait()?;
    for t in [out, err].into_iter().flatten() {
        let _ = t.join();
    }
    // Before gm ends: it may end by a signal, which cleans nothing up.
    drop((file, proxy, serving));
    if let Some(sig) = running.ended_by(st) {
        command::end_with(sig);
    }
    Ok(command::exit_code(st))
}

/// Whether a command is given no secret at all: only then may it use the shared compile cache. A
/// crate that compiles a secret in (`env!`) would leave it there for every worktree.
pub(super) fn no_secrets(items: &BTreeMap<String, Item>, protected: &[Protected], databases: &[Database]) -> bool {
    items.values().all(|i| i.kind == "value") && protected.is_empty() && databases.is_empty()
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
