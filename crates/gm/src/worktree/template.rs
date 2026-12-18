//! Building the template: a new generation at the remote's default branch, copied from the
//! previous one (or checked out), with its setup steps run and build caches warmed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Result, anyhow};

use super::register::{copy_template, register_copy, register_image};
use super::setup::{run_steps, step_env};
use super::{
    Config, Ran, Repo, Step, Template, cow, delete_in_background, image, lock, refill_in_background, steps, write_json,
};
use crate::git;
use crate::sysdetect::now_ms;

/// Build (or bring up to date) the template at the remote's default branch. Another build already
/// running makes this one return that build's result when it's done.
pub fn build_template(repo: &Repo, cfg: &Config, log: &dyn Fn(&str)) -> Result<Template> {
    build_template_with(repo, cfg, true, log)
}

/// Build the template; with `warm`, the steps' warm commands run too.
pub fn build_template_with(repo: &Repo, cfg: &Config, warm: bool, log: &dyn Fn(&str)) -> Result<Template> {
    let t0 = Instant::now();
    let dir = repo.template_dir();
    if !dir.exists() {
        std::fs::create_dir_all(&dir)?;
        image::keep_out_of_backups(&dir);
    }
    let Some(_build) = lock(&dir.join("build.lock"), true, false) else {
        log("another template build is running: waiting for it");
        let _w = lock(&dir.join("build.lock"), true, true);
        return repo.template().ok_or_else(|| anyhow!("the other build made no template"));
    };
    let base = repo.base();
    let commit = git::read_trimmed(&repo.main, &["rev-parse", "--verify", "--quiet", &format!("{base}^{{commit}}")])
        .ok_or_else(|| anyhow!("{base} doesn't exist"))?;
    let prev = repo.template();
    let on_image = image::wanted(cfg.store.as_deref(), &repo.main);
    // Up to date, unless it's to move into a disk image (or out of one), or to be warmed.
    if prev.as_ref().is_some_and(|t| t.commit == commit && t.image.is_some() == on_image && !(warm && t.unwarmed)) {
        return Ok(prev.unwrap());
    }
    let generation = prev.as_ref().map(|t| t.generation + 1).unwrap_or(1);
    // On a disk image, the tree is the image's volume, mounted while it's built.
    let file = image::format().filter(|_| on_image).map(|f| dir.join(format!("gen-{generation}.{}", f.ext())));
    let root = dir.join(if file.is_some() { format!("gen-{generation}.mnt") } else { format!("gen-{generation}") });
    let admin = PathBuf::from(format!("{}.admin", root.display()));
    // What a build that died left behind.
    let _ = image::detach(&root, true);
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&admin);
    if let Some(f) = &file {
        let _ = std::fs::remove_file(f);
        image::exclude_volume_files(&repo.common);
    }
    let g = Generation { file: file.as_deref(), root: &root, admin: &admin, commit: &commit, base: &base };
    let built = build_tree(repo, cfg, prev.as_ref(), &g, warm, log);
    // An image is detached once built, so copies of its file are whole.
    if file.is_some() {
        let sealed = image::detach(&root, true);
        if built.is_ok() {
            sealed?;
        }
    }
    let Built { how, ran, hashes, unwarmed } = built?;
    // How to copy it in pieces, worked out now rather than on the first `new`.
    if cfg!(target_os = "macos") && file.is_none() {
        let _ = std::fs::remove_file(cow::plan_path(&root));
        let _ = cow::Plan::cached(&root, &cow::plan_path(&root));
    }
    let t = Template {
        generation,
        root: root.to_string_lossy().into_owned(),
        commit,
        base,
        built: now_ms(),
        ms: t0.elapsed().as_millis() as u64,
        hashes,
        steps: ran,
        how: how.into(),
        image: file.map(|f| f.to_string_lossy().into_owned()),
        unwarmed,
    };
    write_json(&dir.join(format!("gen-{generation}.json")), &t)?;
    // Switch, and move older generations aside once nobody is copying from them (a rename, so
    // new worktrees wait only a moment); delete them after letting go.
    let old = dir.join("old");
    {
        let _x = lock(&dir.join("use.lock"), true, true);
        std::fs::write(dir.join("current"), format!("{generation}\n"))?;
        std::fs::create_dir_all(&old)?;
        for e in std::fs::read_dir(&dir)?.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let g: Option<u32> = n.strip_prefix("gen-").and_then(|r| r.split('.').next()).and_then(|r| r.parse().ok());
            if g.is_some_and(|g| g < generation) {
                // A mount point can't move to another folder (nor should its volume be deleted).
                let _ = image::detach(&e.path(), true);
                let _ = std::fs::rename(e.path(), old.join(&n));
            }
        }
    }
    if old.exists() {
        let _ = delete_in_background(&old);
    }
    refill_in_background(repo);
    Ok(t)
}

/// Where a new template generation goes, and what it holds.
struct Generation<'a> {
    /// Its disk image, when it's on one.
    file: Option<&'a Path>,
    /// Its tree: the image's volume, or a folder.
    root: &'a Path,
    /// Its `.git/worktrees`-style admin folder.
    admin: &'a Path,
    commit: &'a str,
    /// The branch `commit` is the tip of.
    base: &'a str,
}

/// How a generation's tree was made.
struct Built {
    /// "copy" or "checkout".
    how: &'static str,
    ran: Vec<Ran>,
    /// Each ready step's input hash.
    hashes: BTreeMap<String, String>,
    /// Build caches weren't filled.
    unwarmed: bool,
}

/// Make the template's tree at `g.root` (in the image `g.file`, when there is one): a copy of the
/// previous generation moved to `g.commit`, else a checkout of it, then the setup steps that need
/// to run.
fn build_tree(
    repo: &Repo,
    cfg: &Config,
    prev: Option<&Template>,
    g: &Generation,
    warm: bool,
    log: &dyn Fn(&str),
) -> Result<Built> {
    let Generation { file, root, admin, commit, base } = *g;
    let mut how = "checkout";
    // The previous generation, when it's of the same kind.
    let from = prev.filter(|p| p.image.is_some() == file.is_some());
    if let Some(p) = from {
        let copied = match (file, &p.image) {
            (Some(f), Some(pimg)) => cow::copy(Path::new(pimg), f).is_ok() && image::attach(f, root, false).is_ok(),
            _ => copy_template(Path::new(&p.root), root).is_ok(),
        };
        if copied {
            let index = p.admin().join("index");
            if file.is_some() {
                register_image(repo, root, admin, &p.commit, &index, true)?;
            } else {
                register_copy(repo, root, admin, &p.commit, &index, true)?;
            }
            git::run(root, &["checkout", "-q", "-f", "--detach", commit])?;
            how = "copy";
        }
    }
    if how == "checkout" {
        let _ = image::detach(root, true);
        let _ = std::fs::remove_dir_all(root);
        match file {
            Some(f) => {
                let _ = std::fs::remove_file(f);
                image::create(f, &format!("{}-gittem", repo.name))?;
                image::attach(f, root, false)?;
                // Spotlight leaves the volume alone (git ignores the file, see image::VOLUME_FILES).
                let _ = std::fs::write(root.join(".metadata_never_index"), "");
            }
            None => std::fs::create_dir_all(root)?,
        }
        std::fs::create_dir_all(admin)?;
        std::fs::write(admin.join("commondir"), format!("{}\n", repo.common.display()))?;
        std::fs::write(admin.join("gitdir"), format!("{}\n", root.join(".git").display()))?;
        std::fs::write(admin.join("HEAD"), format!("{commit}\n"))?;
        std::fs::write(root.join(".git"), format!("gitdir: {}\n", admin.display()))?;
        log(&format!("checking out {base} ({})", &commit[..commit.len().min(10)]));
        git::run(root, &["reset", "-q", "--hard", commit])?;
    }
    let st = steps::steps(root, cfg);
    if let Some(p) = from.filter(|_| how == "copy") {
        steps::relocate_venvs(root, Path::new(&p.root), &st);
    }
    let mut ran = run_steps(repo, root, cfg, &st, from.filter(|_| how == "copy"), log);
    // Build caches every copy inherits; a failure leaves what was built and changes nothing else.
    let warms: Vec<&Step> =
        st.iter().filter(|s| s.warm.is_some() && ran.iter().all(|r| r.name != s.name || r.ok)).collect();
    if warm && !warms.is_empty() {
        let env = step_env(repo, root, cfg);
        for s in warms.iter().copied() {
            let w = Step {
                name: format!("{} (warm)", s.name),
                run: s.warm.clone().unwrap_or_default(),
                always: false,
                warm: None,
                ..s.clone()
            };
            log(&format!("{}: {}", w.name, w.run));
            let r = steps::run(root, &w, "fills the build cache", &env);
            log(&format!(
                "{}: {} in {:.1}s",
                w.name,
                if r.ok { "done" } else { "FAILED (copies get what was built)" },
                r.ms as f64 / 1000.0
            ));
            ran.push(r);
        }
    }
    let unwarmed = !warm && !warms.is_empty();
    // Hashes: carried over for steps that didn't need to run, new for those that ran and worked.
    let mut hashes = BTreeMap::new();
    for (s, h) in st.iter().zip(steps::input_hashes(root, &st)) {
        let ran_ok = ran.iter().find(|r| r.name == s.name).map(|r| r.ok);
        let carried =
            from.and_then(|p| p.hashes.get(&s.name)).is_some_and(|p| *p == h || !p.starts_with(steps::HASH_VERSION));
        if ran_ok == Some(true) || (ran_ok.is_none() && carried) {
            hashes.insert(s.name.clone(), h);
        }
    }
    // The index's stat data must match the files the steps touched, or every copy hashes them
    // again on its first `git status` (0.3 s more on cal.com).
    let _ = git::run(root, &["update-index", "-q", "--refresh"]);
    Ok(Built { how, ran, hashes, unwarmed })
}
