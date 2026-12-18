//! Setting a worktree up: the setup steps that need to run, local files from the main checkout,
//! and adopting a worktree another tool made.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::Result;

use super::{Config, Created, Meta, Ran, Repo, Step, Template, cow, folder_name, local, lock, steps, write_json};
use crate::git;
use crate::sysdetect::now_ms;

/// Env for setup steps and teardown commands.
pub(super) fn step_env(repo: &Repo, path: &Path, cfg: &Config) -> BTreeMap<String, String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let id = blake3::hash(path.to_string_lossy().as_bytes()).to_hex()[..8].to_string();
    BTreeMap::from([
        ("GITTEM_WORKTREE".to_string(), path.to_string_lossy().into_owned()),
        ("GITTEM_WORKTREE_NAME".to_string(), name),
        ("GITTEM_WORKTREE_ID".to_string(), id),
        ("GITTEM_MAIN_CHECKOUT".to_string(), repo.main.to_string_lossy().into_owned()),
        // The template takes no slot.
        (
            "GITTEM_PORT_OFFSET".to_string(),
            if path.starts_with(repo.template_dir()) { 0 } else { repo.port_offset(path, cfg) }.to_string(),
        ),
    ])
}

/// Run the steps that are needed: all without a template, else those whose inputs differ from the
/// template's or whose outputs are missing.
pub(super) fn run_steps(
    repo: &Repo,
    path: &Path,
    cfg: &Config,
    steps: &[Step],
    template: Option<&Template>,
    log: &dyn Fn(&str),
) -> Vec<Ran> {
    let env = step_env(repo, path, cfg);
    let mut out = Vec::new();
    let hashes = steps::input_hashes(path, steps);
    // A template recorded by an older gm hashed differently: hash its tree again, once.
    let rehashed: Option<BTreeMap<String, String>> = template
        .filter(|t| t.image.is_none() && t.hashes.values().any(|h| !h.starts_with(steps::HASH_VERSION)))
        .map(|t| {
            let st: Vec<Step> = steps.iter().filter(|s| t.hashes.contains_key(&s.name)).cloned().collect();
            st.iter().map(|s| s.name.clone()).zip(steps::input_hashes(Path::new(&t.root), &st)).collect()
        });
    for (s, hash) in steps.iter().zip(hashes) {
        let why = match template.and_then(|t| rehashed.as_ref().unwrap_or(&t.hashes).get(&s.name)) {
            _ if s.always && template.is_some() => Some("runs in every worktree"),
            None if template.is_some() => Some("not in the template"),
            None => Some("new"),
            Some(h) if *h != hash => Some("inputs changed"),
            Some(_) if !s.outputs.is_empty() && !steps::has_outputs(path, s) => Some("outputs missing"),
            Some(_) => None,
        };
        if let Some(why) = why {
            log(&format!("{}: {} ({why})", s.name, s.run));
            let r = steps::run(path, s, why, &env);
            log(&format!("{}: {} in {:.1}s", s.name, if r.ok { "done" } else { "FAILED" }, r.ms as f64 / 1000.0));
            out.push(r);
        }
    }
    out
}

/// Copy untracked files (local env files by default) from the main checkout.
pub(super) fn copy_files(repo: &Repo, path: &Path, cfg: &Config) -> usize {
    let patterns: Vec<String> = match &cfg.copy {
        Some(p) => p.clone(),
        // A repo whose secrets gittem manages has them in the store, for every checkout: copying
        // .env files would hand them to agents.
        None if repo.main.join(crate::secrets::POLICY_FILE).is_file() => Vec::new(),
        None => steps::DEFAULT_COPY.iter().map(|s| s.to_string()).collect(),
    };
    if patterns.is_empty() {
        return 0;
    }
    let found = local::find(&repo.main, &patterns, &repo.state.join("local-files.json"));
    let mut n = 0;
    for rel in found {
        let (src, dst) = (repo.main.join(&rel), path.join(&rel));
        if dst.exists() {
            continue;
        }
        if let Some(p) = dst.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        if cow::copy(&src, &dst).is_ok() || std::fs::copy(&src, &dst).is_ok() {
            n += 1;
        }
    }
    n
}

/// Set up a worktree another tool made: copy the template's installed folders in, then run the
/// steps that are still needed.
pub fn setup(path: &Path, by: Option<String>, agent: bool, log: &dyn Fn(&str)) -> Result<Created> {
    let path = path.canonicalize()?;
    let top = PathBuf::from(git::run(&path, &["rev-parse", "--show-toplevel"])?.trim());
    let repo = Repo::discover(&top)?;
    // One setup of a worktree at a time: the hub may be setting up one another tool just made.
    let _l = lock(&setup_lock(&repo, &top), true, true);
    setup_in(&repo, &top, by, agent, log)
}

fn setup_lock(repo: &Repo, top: &Path) -> PathBuf {
    repo.state.join("setup").join(format!("{}.lock", folder_name(&top.to_string_lossy())))
}

/// Set up a worktree another tool just made, as the hub does: with the committed configuration,
/// and only if nothing else has set it up or is setting it up. `None` when it was left alone.
pub fn setup_new(repo: &Repo, path: &Path, by: &str) -> Result<Option<Created>> {
    let top = path.canonicalize()?;
    let Some(_l) = lock(&setup_lock(repo, &top), true, false) else { return Ok(None) };
    if repo.meta_for(&top).is_some() || top == repo.main {
        return Ok(None);
    }
    setup_in(repo, &top, Some(by.to_string()), true, &|_| {}).map(Some)
}

pub(super) fn setup_in(
    repo: &Repo,
    top: &Path,
    by: Option<String>,
    agent: bool,
    log: &dyn Fn(&str),
) -> Result<Created> {
    let t0 = Instant::now();
    let top = top.to_path_buf();
    let (cfg, from) = repo.config(agent)?;
    let mut notes = vec![format!("configuration: {from}")];
    let mut phases: Vec<(String, u64)> = Vec::new();
    let mut lap = Instant::now();
    let mut mark = |name: &str, phases: &mut Vec<(String, u64)>| {
        phases.push((name.to_string(), lap.elapsed().as_millis() as u64));
        lap = Instant::now();
    };
    let template = repo.template();
    let top_steps = steps::steps(&top, &cfg);
    let mut copied = 0;
    if template.as_ref().is_some_and(|t| t.image.is_some()) && top != repo.main {
        // Files can share blocks only within one volume, and the template's is a disk image.
        notes.push("the template is on a disk image, so its installed folders can't be shared with a worktree made elsewhere: the setup steps run here (worktrees made by `gm worktree new` don't need them)".into());
    } else if let Some(t) = &template
        && top != repo.main
    {
        let troot = Path::new(&t.root);
        let _shared = lock(&repo.template_dir().join("use.lock"), false, true);
        let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
        for s in steps::steps(troot, &cfg) {
            for out in steps::output_dirs(troot, &s) {
                let Ok(rel) = out.strip_prefix(troot) else { continue };
                let dst = top.join(rel);
                if !dst.exists() && dst.parent().is_some_and(Path::exists) && !pairs.iter().any(|p| p.1 == dst) {
                    pairs.push((out, dst));
                }
            }
        }
        // Each in pieces where it's big (see `cow`): the template's plan covers its folders.
        let plan = if cfg!(target_os = "macos") { cow::Plan::cached(troot, &cow::plan_path(troot)).ok() } else { None };
        let results: Vec<Result<(), cow::Unsupported>> = pairs
            .iter()
            .map(|(src, dst)| {
                let rel = src.strip_prefix(troot).map(|r| r.to_string_lossy().into_owned()).unwrap_or_default();
                match plan.as_ref().and_then(|p| p.under(&rel)) {
                    Some(sub) => cow::copy_tree(src, dst, &sub),
                    None => cow::copy(src, dst),
                }
            })
            .collect();
        copied = results.iter().filter(|r| r.is_ok()).count();
        if let Some(Err(e)) = results.iter().find(|r| r.is_err()) {
            notes.push(format!("can't copy installed folders: {e}"));
        }
        drop(_shared);
        mark("copy installed folders", &mut phases);
        let moved = steps::relocate_venvs(&top, troot, &top_steps);
        if copied > 0 {
            notes.push(format!(
                "{copied} installed folder(s) copied from the template{}",
                if moved > 0 { format!(", {moved} virtualenv(s) moved") } else { String::new() }
            ));
        }
    }
    mark("relocate", &mut phases);
    let files = copy_files(repo, &top, &cfg);
    mark("local files", &mut phases);
    if files > 0 {
        notes.push(format!("{files} local file(s) copied from the main checkout"));
    }
    let ran = run_steps(repo, &top, &cfg, &top_steps, template.as_ref().filter(|_| copied > 0), log);
    mark("setup steps", &mut phases);
    let branch = git::read_trimmed(&top, &["symbolic-ref", "--quiet", "--short", "HEAD"]);
    let slot = repo.slot(&top);
    let ms = t0.elapsed().as_millis() as u64;
    if top != repo.main {
        let meta = Meta {
            name: folder_name(&top.file_name().unwrap_or_default().to_string_lossy()),
            path: top.to_string_lossy().into_owned(),
            branch: branch.clone(),
            base: repo.base(),
            created: now_ms(),
            by,
            how: "adopted".into(),
            ms,
            steps: ran.clone(),
            slot,
            image: None,
        };
        let _ = write_json(&repo.meta_path(&folder_name(&meta.path)), &meta);
    }
    Ok(Created {
        path: top.to_string_lossy().into_owned(),
        branch: branch.unwrap_or_default(),
        how: "adopted".into(),
        ms,
        steps: ran,
        port_offset: repo.port_offset(&top, &cfg),
        notes,
        phases,
    })
}
