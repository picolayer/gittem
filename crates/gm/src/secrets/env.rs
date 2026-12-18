//! The environment a command gets: the stage's set (or an app's), and `gm run`, which hands it
//! to a command with what agents may not have left out and its output redacted.

use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use super::audit::audit;
use super::store::{Item, read_items};
use super::{POLICY_FILE, Policy, PolicyFrom, detect_agent, load_policy, read_meta};
use anyhow::{Context, Result, anyhow, bail};

/// The variables a command run from `cwd` gets in `stage`: the root set, or an app's set when
/// `cwd` is inside that app's folder. Returns (variables, app path).
pub fn env_for(root: &Path, p: &Policy, stage: &str, cwd: &Path) -> Result<(BTreeMap<String, Item>, Option<String>)> {
    let items = read_items(root, stage)?;
    let rel = cwd.strip_prefix(root).ok().map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    Ok(scope(items, p, stage, &rel))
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

fn glob_match(pat: &str, s: &str) -> bool {
    globset::GlobBuilder::new(pat)
        .literal_separator(false)
        .build()
        .map(|g| g.compile_matcher().is_match(s))
        .unwrap_or(false)
}

/// Run a command with the stage's secrets in its environment. Agents: only stages and commands
/// the reviewed policy allows, denied names left out, output redacted.
pub fn run(root: &Path, stage: Option<String>, redact: bool, cmd: &[String]) -> Result<i32> {
    let agent = detect_agent();
    let (p, from) = match load_policy(root, agent.is_some()) {
        Ok(x) => x,
        Err(e) => {
            audit(root, &agent, "run", "", &cmd.join(" "), 0, false);
            return Err(e);
        }
    };
    let stage = stage.unwrap_or_else(|| p.default_stage());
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
    let (mut items, app) = env_for(root, &p, &stage, &cwd)?;
    if items.is_empty() {
        let m = read_meta(root, &stage);
        if m.is_none() {
            bail!("no {stage} secrets on this machine yet: run gm secrets sync --stage {stage}");
        }
    }
    let mut withheld = 0;
    if agent.is_some() {
        let before = items.len();
        items.retain(|k, _| !p.agents.deny.iter().any(|g| glob_match(g, k)));
        withheld = before - items.len();
    }
    let redact = redact || agent.is_some();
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
    }
    let (prog, args) = cmd.split_first().ok_or_else(|| anyhow!("no command: gm run -- <command>"))?;
    let mut c = Command::new(prog);
    c.args(args).env("PATH", crate::toolchain::path_env()).env("GITTEM_SECRETS_STAGE", &stage);
    for (k, i) in &items {
        c.env(k, &i.value);
    }
    if !redact {
        let st = c.status().with_context(|| format!("running {prog}"))?;
        return Ok(st.code().unwrap_or(1));
    }
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().with_context(|| format!("running {prog}"))?;
    let red = std::sync::Arc::new(Redactor::new(&items));
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let r1 = red.clone();
    let t1 = std::thread::spawn(move || r1.pipe(out, std::io::stdout()));
    let r2 = red.clone();
    let t2 = std::thread::spawn(move || r2.pipe(err, std::io::stderr()));
    let st = child.wait()?;
    let _ = t1.join();
    let _ = t2.join();
    Ok(st.code().unwrap_or(1))
}

/// Replaces secret values (and each line of multi-line ones) in text. Values shorter than 6
/// characters are left alone: they'd match ordinary text (ports, "true").
pub struct Redactor {
    ac: Option<aho_corasick::AhoCorasick>,
    names: Vec<String>,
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
        Redactor { ac, names: pats.into_iter().map(|p| p.1).collect() }
    }

    pub fn redact(&self, s: &str) -> String {
        let Some(ac) = &self.ac else { return s.to_string() };
        let mut out = String::with_capacity(s.len());
        let mut last = 0;
        for m in ac.find_iter(s) {
            out.push_str(&s[last..m.start()]);
            out.push_str(&format!("[secret:{}]", self.names[m.pattern().as_usize()]));
            last = m.end();
        }
        out.push_str(&s[last..]);
        out
    }

    fn pipe<R: Read, W: Write>(&self, r: R, mut w: W) {
        let mut br = std::io::BufReader::new(r);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match br.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let _ = w.write_all(self.redact(&String::from_utf8_lossy(&buf)).as_bytes());
                    let _ = w.flush();
                }
            }
        }
    }
}
