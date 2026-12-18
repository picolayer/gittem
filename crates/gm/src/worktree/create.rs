//! `new`: make a worktree for a branch, from the template's ready copy, a copy of its tree or
//! disk image, or a plain checkout; then put it on its branch and run the steps still needed.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Result, anyhow, bail};

use super::register::{clone_image, copy_template, register_copy, register_image, unique_admin};
use super::setup::{copy_files, run_steps};
use super::spare::take_spare;
use super::{
    Created, Meta, NewOpts, Repo, Step, build_template_with, folder_name, image, lock, refill_in_background, steps,
    valid_branch_name, write_json,
};
use crate::git;
use crate::sysdetect::now_ms;

/// Whether checking out runs a hook (husky's folder of hooks counts).
/// Where the worktree at `path` keeps its post-checkout hook, when it has one.
fn post_checkout_hook(repo: &Repo, path: &Path) -> Option<PathBuf> {
    let dir = match git::read_trimmed(path, &["config", "--get", "core.hooksPath"]) {
        Some(h) if Path::new(&h).is_absolute() => PathBuf::from(h),
        Some(h) => path.join(h),
        None => repo.common.join("hooks"),
    };
    Some(dir.join("post-checkout")).filter(|h| h.is_file())
}

/// Put a copy of the template (detached at `at`) on its branch. When the branch starts at `at`,
/// files and index are right already and only HEAD moves: `git checkout` would first look at every
/// file (0.1–0.4 s, more on a volume just mounted). A post-checkout hook then runs as `git checkout`
/// would run it. Returns a note when the hook failed.
fn switch(
    repo: &Repo,
    path: &Path,
    checkout: &[String],
    start: Option<&str>,
    at: &str,
    base: &str,
) -> Result<Option<String>> {
    if start == Some(at) {
        let to_branch = |b: &str| {
            git::run(
                path,
                &[
                    "symbolic-ref",
                    "-m",
                    &format!("checkout: moving from {at} to {b}"),
                    "HEAD",
                    &format!("refs/heads/{b}"),
                ],
            )
        };
        let moved = match checkout {
            [b] => to_branch(b).map(|_| true)?,
            [nt, dash_b, b, _] if nt == "--no-track" && dash_b == "-b" => {
                git::run(
                    path,
                    &["update-ref", "-m", &format!("branch: Created from {base}"), &format!("refs/heads/{b}"), at, ""],
                )?;
                to_branch(b).map(|_| true)?
            }
            _ => false,
        };
        if moved {
            if post_checkout_hook(repo, path).is_none() {
                return Ok(None);
            }
            // The arguments `git checkout` gives it: previous HEAD, new HEAD, 1 for a branch.
            return Ok(git::run(path, &["hook", "run", "--ignore-missing", "post-checkout", "--", at, at, "1"])
                .err()
                .map(|e| {
                    format!("the post-checkout hook failed: {}", e.to_string().lines().last().unwrap_or_default())
                }));
        }
    }
    let mut args: Vec<&str> = vec!["checkout", "-q", "-f"];
    args.extend(checkout.iter().map(String::as_str));
    git::run(path, &args).map(|_| None)
}

/// Where `branch` is checked out, if anywhere.
pub(super) fn checked_out_at(repo: &Repo, branch: &str) -> Option<PathBuf> {
    crate::hub::worktrees::list(&repo.main).into_iter().find(|w| w.branch.as_deref() == Some(branch)).map(|w| w.path)
}

/// Make a worktree for `o.branch`.
pub fn new(repo: &Repo, o: &NewOpts, log: &dyn Fn(&str)) -> Result<Created> {
    let t0 = Instant::now();
    let (cfg, from) = repo.config(o.agent)?;
    let branch = o.branch.trim().to_string();
    if !valid_branch_name(&branch) {
        bail!("{branch:?} is not a valid branch name");
    }
    // Which of the branch and its remote counterpart exist: one git call.
    let remote = format!("origin/{branch}");
    let (local_ref, remote_ref) = (format!("refs/heads/{branch}"), format!("refs/remotes/{remote}"));
    let refs =
        git::read_trimmed(&repo.main, &["for-each-ref", "--format=%(refname) %(objectname)", &local_ref, &remote_ref])
            .unwrap_or_default();
    let tip = |r: &str| refs.lines().find_map(|l| l.strip_prefix(r)?.strip_prefix(' ').map(String::from));
    let local_tip = tip(&local_ref);
    let (local, on_remote) = (local_tip.is_some(), tip(&remote_ref).is_some());
    if local && let Some(at) = checked_out_at(repo, &branch) {
        bail!("{branch} is already checked out at {}", at.display());
    }
    let name = folder_name(&branch);
    let path = match &o.path {
        Some(p) if p.is_absolute() => p.clone(),
        Some(p) => std::env::current_dir()?.join(p),
        None => repo.root(&cfg).join(&name),
    };
    if path.exists() {
        let empty = std::fs::read_dir(&path).map(|mut d| d.next().is_none()).unwrap_or(false);
        if !empty {
            bail!("{} already exists and isn't empty", path.display());
        }
        std::fs::remove_dir(&path)?;
    }
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    // What to check out: the branch if it exists here or on the remote, else a new one from base.
    // `start` is the commit it starts at, when known.
    let (checkout, base, start): (Vec<String>, String, Option<String>) = if local {
        (vec![branch.clone()], branch.clone(), local_tip)
    } else if on_remote {
        (vec!["-b".into(), branch.clone(), "--track".into(), remote.clone()], remote.clone(), None)
    } else {
        let base = o.base.clone().filter(|b| !b.trim().is_empty()).unwrap_or_else(|| repo.base());
        let at = git::run(&repo.main, &["rev-parse", "--verify", "--quiet", &format!("{base}^{{commit}}")])
            .map_err(|_| anyhow!("base {base} doesn't exist"))?;
        (vec!["--no-track".into(), "-b".into(), branch.clone(), base.clone()], base, Some(at.trim().to_string()))
    };
    let mut notes = vec![format!("configuration: {from}")];
    let mut phases: Vec<(String, u64)> = Vec::new();
    let mut lap = Instant::now();
    let mut mark = |name: &str, phases: &mut Vec<(String, u64)>| {
        phases.push((name.to_string(), lap.elapsed().as_millis() as u64));
        lap = Instant::now();
    };
    let mut template = repo.template();
    if template.is_none() && !o.no_setup && !steps::steps(&repo.main, &cfg).is_empty() {
        log(
            "building this repository's template once: a checkout with its packages installed, which every new worktree copies",
        );
        // Build caches (`warm`) are filled later, in the background.
        match build_template_with(repo, &cfg, false, log) {
            Ok(t) => template = Some(t),
            Err(e) => notes.push(format!("no template: {e}")),
        }
    }
    let mut how = "checkout";
    // This worktree's steps, worked out once it's checked out (listing tracked files costs tens
    // of milliseconds in a big repository).
    let mut wt_steps: Option<Vec<Step>> = None;
    // The worktree's disk image, when it's a mounted copy of the template's.
    let mut img: Option<PathBuf> = None;
    if let Some(t) = &template {
        let admin_name = unique_admin(&repo.common, &name);
        let admin = repo.common.join("worktrees").join(&admin_name);
        // Undo a copy that didn't work out.
        let undo = |img: &Option<PathBuf>| {
            match img {
                Some(f) => image::detach_in_background(&path, std::slice::from_ref(f)),
                None => {
                    let _ = std::fs::remove_dir_all(&path);
                }
            }
            let _ = std::fs::remove_dir_all(&admin);
        };
        let copied: Result<(), String> = if let Some(taken) = take_spare(repo, t, &path, &admin) {
            img = taken;
            mark("spare", &mut phases);
            notes.push("took the ready copy".into());
            Ok(())
        } else if let Some(timg) = &t.image {
            match clone_image(repo, Path::new(timg), &name) {
                Err(e) => Err(format!("copying the template's disk image: {e:#}")),
                Ok(file) => {
                    mark("clone image", &mut phases);
                    match image::attach(&file, &path, false) {
                        Err(e) => {
                            let _ = std::fs::remove_file(&file);
                            let _ = std::fs::remove_dir(&path);
                            Err(format!("mounting the template's disk image: {e:#}"))
                        }
                        Ok(()) => {
                            mark("mount", &mut phases);
                            img = Some(file);
                            let note = register_image(repo, &path, &admin, &t.commit, &t.admin().join("index"), false)
                                .inspect_err(|_| undo(&img))?;
                            notes.push(note);
                            mark("register", &mut phases);
                            Ok(())
                        }
                    }
                }
            }
        } else {
            let _shared = lock(&repo.template_dir().join("use.lock"), false, true);
            let c = copy_template(Path::new(&t.root), &path);
            mark("copy", &mut phases);
            if c.is_ok() {
                let r = register_copy(repo, &path, &admin, &t.commit, &t.admin().join("index"), false);
                drop(_shared);
                let note = r.inspect_err(|_| undo(&None))?;
                notes.push(note);
                mark("register", &mut phases);
            }
            c.map_err(|e| e.to_string())
        };
        match copied {
            Ok(()) => {
                match switch(repo, &path, &checkout, start.as_deref(), &t.commit, &base) {
                    Ok(note) => notes.extend(note),
                    Err(e) => {
                        undo(&img);
                        return Err(e);
                    }
                }
                mark("checkout", &mut phases);
                let st = steps::steps(&path, &cfg);
                let moved = steps::relocate_venvs(&path, Path::new(&t.root), &st);
                wt_steps = Some(st);
                if moved > 0 {
                    notes.push(format!("{moved} virtualenv(s) moved"));
                }
                mark("relocate", &mut phases);
                how = "copy";
            }
            Err(e) => notes.push(format!("plain checkout: {e}")),
        }
    }
    if how == "checkout" {
        let p = path.to_string_lossy().into_owned();
        let mut args: Vec<&str> = vec!["worktree", "add", "-q"];
        if checkout.len() == 1 {
            args.extend([p.as_str(), checkout[0].as_str()]);
        } else if checkout.contains(&"--track".to_string()) {
            args.extend(["--track", "-b", &branch, p.as_str(), remote.as_str()]);
        } else {
            args.extend(["--no-track", "-b", &branch, p.as_str(), base.as_str()]);
        }
        git::run(&repo.main, &args)?;
        mark("checkout", &mut phases);
    }
    let copied = copy_files(repo, &path, &cfg);
    mark("local files", &mut phases);
    if copied > 0 {
        notes.push(format!("{copied} local file(s) copied from the main checkout"));
    }
    let ran = if o.no_setup {
        Vec::new()
    } else {
        let st = wt_steps.unwrap_or_else(|| steps::steps(&path, &cfg));
        run_steps(repo, &path, &cfg, &st, template.as_ref().filter(|_| how == "copy"), log)
    };
    mark("setup steps", &mut phases);
    let slot = repo.slot(&path);
    let ms = t0.elapsed().as_millis() as u64;
    let meta = Meta {
        name: name.clone(),
        path: path.to_string_lossy().into_owned(),
        branch: Some(branch.clone()),
        base,
        created: now_ms(),
        by: o.by.clone(),
        how: how.into(),
        ms,
        steps: ran.clone(),
        slot,
        image: img.map(|p| p.to_string_lossy().into_owned()),
    };
    let _ = write_json(&repo.meta_path(&folder_name(&meta.path)), &meta);
    // The next ready copy, once this one's writes are done (an APFS clone slows writes meanwhile).
    if how == "copy" {
        refill_in_background(repo);
    }
    Ok(Created {
        path: meta.path,
        branch,
        how: how.into(),
        ms,
        steps: ran,
        port_offset: repo.port_offset(&path, &cfg),
        notes,
        phases,
    })
}
