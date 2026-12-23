//! Conflicts in generated files that resolve themselves, for a repository whose owner asks for it
//! (`gm generate --merges on`): git keeps either side of an output, and the generator writes it
//! again from the merged inputs once the merge or rebase is done.
//!
//! Everything is in the repository's git folder, never committed: a block in `info/attributes`,
//! a merge driver in its configuration, and two hooks. `--merges off` takes all of it out.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::edited::owns;
use super::{Mode, Ready};
use crate::git;

const DRIVER: &str = "gittem-generated";
const BEGIN: &str = "# >>> gittem generate";
const END: &str = "# <<< gittem generate";
const HOOKS: &[&str] = &["post-merge", "post-rewrite"];

fn git_path(root: &Path, what: &str) -> Option<PathBuf> {
    git::read_trimmed(root, &["rev-parse", "--git-path", what]).map(|p| root.join(p))
}

/// The gm to run later: the one on PATH, which an update replaces, else this one.
fn gm() -> String {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "gm".into());
    if crate::sysdetect::on_path("gm") && !exe.contains("/target/") {
        "gm".into()
    } else {
        crate::impact::shell_quote(&exe)
    }
}

/// `text` without gittem's block.
fn without_block(text: &str) -> String {
    let mut out = String::new();
    let mut ours = false;
    for l in text.lines() {
        match l.trim() {
            BEGIN => ours = true,
            END => ours = false,
            _ if ours => {}
            _ => {
                out.push_str(l);
                out.push('\n');
            }
        }
    }
    out
}

/// `a/{b,c}` as `a/b` and `a/c`: attributes have no braces.
fn braces(p: &str) -> Vec<String> {
    let Some(open) = p.find('{') else { return vec![p.to_string()] };
    let Some(close) = p[open..].find('}').map(|i| open + i) else { return vec![p.to_string()] };
    p[open + 1..close].split(',').flat_map(|x| braces(&format!("{}{x}{}", &p[..open], &p[close + 1..]))).collect()
}

fn attributes(all: &[Ready]) -> String {
    let mut out = format!("{BEGIN}\n");
    for g in all.iter().map(|r| &r.g).filter(|g| g.cannot.is_none()) {
        // What is left out comes last: the last line that matches counts.
        for (leave, value) in [(false, format!("merge={DRIVER}")), (true, "!merge".to_string())] {
            for p in g.outputs.iter().filter(|o| o.starts_with('!') == leave) {
                for p in braces(p.trim_start_matches('!')) {
                    for p in [format!("/{p}"), format!("/{p}/**")] {
                        let p = if p.contains([' ', '"']) { format!("{p:?}") } else { p };
                        out.push_str(&format!("{p} {value}\n"));
                    }
                }
            }
        }
    }
    out + END + "\n"
}

/// Whether the repository asked for it.
pub fn installed(root: &Path) -> bool {
    git::read(root, &["config", "--get", &format!("merge.{DRIVER}.driver")]).is_some()
}

fn write_attributes(root: &Path, block: &str) -> anyhow::Result<()> {
    let f = git_path(root, "info/attributes").ok_or_else(|| anyhow::anyhow!("not a git repository"))?;
    let was = std::fs::read_to_string(&f).unwrap_or_default();
    let now = without_block(&was) + block;
    if now == was {
        return Ok(());
    }
    if now.is_empty() {
        return Ok(std::fs::remove_file(&f)?);
    }
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    Ok(std::fs::write(&f, now)?)
}

/// Follow the generators as they change, where it's on.
pub fn refresh(root: &Path, all: &[Ready]) {
    if installed(root) {
        let _ = write_attributes(root, &attributes(all));
    }
}

fn line(gm: &str, hook: &str) -> String {
    let run = format!("{gm} generate --after-merge </dev/null || true");
    // git also runs post-rewrite after `commit --amend`.
    if hook == "post-rewrite" { format!("[ \"$1\" != rebase ] || {run}") } else { run }
}

/// Put gittem's block in a hook, before what is there: that may end with `exit` or `exec`.
fn add_hook(root: &Path, gm: &str, hook: &str) -> anyhow::Result<Option<String>> {
    let line = line(gm, hook);
    if let Some(p) = git::read_trimmed(root, &["config", "--get", "core.hooksPath"]) {
        return Ok(Some(format!("git runs this repository's hooks from `{p}`: add `{line}` to its {hook} hook")));
    }
    let f = git_path(root, &format!("hooks/{hook}")).ok_or_else(|| anyhow::anyhow!("not a git repository"))?;
    let was = without_block(&std::fs::read_to_string(&f).unwrap_or_default());
    let (first, rest) = was.split_once('\n').unwrap_or((was.as_str(), ""));
    let shell = first.starts_with("#!") && ["sh", "bash", "zsh", "dash"].iter().any(|s| first.trim_end().ends_with(s));
    if !was.is_empty() && !shell {
        return Ok(Some(format!("the {hook} hook isn't a shell script: have it run `{line}`")));
    }
    let first = if was.is_empty() { "#!/bin/sh" } else { first };
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&f, format!("{first}\n{BEGIN}\n{line}\n{END}\n{rest}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(None)
}

/// Turn it on: what is left for a person to do, if anything.
pub fn on(root: &Path, all: &[Ready]) -> anyhow::Result<Vec<String>> {
    on_with(root, all, &gm())
}

pub(super) fn on_with(root: &Path, all: &[Ready], gm: &str) -> anyhow::Result<Vec<String>> {
    if !all.iter().any(|r| r.g.cannot.is_none()) {
        anyhow::bail!("no generators here that gittem can run: declare them in `{}` first", super::CONFIG_FILE);
    }
    write_attributes(root, &attributes(all))?;
    let driver = format!("{gm} generate --merge-driver %O %A %B %P");
    git::run(root, &["config", &format!("merge.{DRIVER}.name"), "keep one side, then gm generate"])?;
    git::run(root, &["config", &format!("merge.{DRIVER}.driver"), &driver])?;
    let mut left = Vec::new();
    for h in HOOKS {
        left.extend(add_hook(root, gm, h)?);
    }
    Ok(left)
}

/// Take all of it out, and leave what others wrote in the same files.
pub fn off(root: &Path) -> anyhow::Result<()> {
    write_attributes(root, "")?;
    if installed(root) {
        git::run(root, &["config", "--remove-section", &format!("merge.{DRIVER}")])?;
    }
    for h in HOOKS {
        let Some(f) = git_path(root, &format!("hooks/{h}")) else { continue };
        let Ok(was) = std::fs::read_to_string(&f) else { continue };
        let now = without_block(&was);
        if now == was {
            continue;
        }
        if now.trim() == "#!/bin/sh" { std::fs::remove_file(&f)? } else { std::fs::write(&f, now)? }
    }
    Ok(())
}

/// Outputs a merge took one side of, waiting for their generator. In the worktree's git folder.
fn pending_file(root: &Path) -> Option<PathBuf> {
    git::read_trimmed(root, &["rev-parse", "--absolute-git-dir"]).map(|d| Path::new(&d).join("gittem-regenerate"))
}

pub fn pending(root: &Path) -> BTreeSet<String> {
    let text = pending_file(root).and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    text.lines().filter(|l| !l.is_empty()).map(String::from).collect()
}

/// Forget the ones a generator has written since.
pub(super) fn settled(root: &Path, r: &Ready) {
    let was = pending(root);
    let left: Vec<&str> = was.iter().map(String::as_str).filter(|p| !r.outputs.is_match(p)).collect();
    if left.len() == was.len() {
        return;
    }
    if let Some(f) = pending_file(root) {
        let _ = if left.is_empty() { std::fs::remove_file(&f) } else { std::fs::write(&f, left.join("\n") + "\n") };
    }
}

/// The merge driver git runs for a file both sides changed: keep ours and note it. A file no
/// generator writes any more is merged as git would.
pub fn drive(root: &Path, all: &[Ready], [base, ours, theirs, path]: [&str; 4]) -> anyhow::Result<i32> {
    if all.iter().any(|r| r.g.cannot.is_none() && owns(root, r, path)) {
        use std::io::Write;
        let f = pending_file(root).ok_or_else(|| anyhow::anyhow!("not a git repository"))?;
        writeln!(std::fs::OpenOptions::new().create(true).append(true).open(f)?, "{path}")?;
        return Ok(0);
    }
    let s = git::command(root)
        .args(["merge-file", "-L", "ours", "-L", "base", "-L", "theirs", ours, base, theirs])
        .status()?;
    Ok(if s.success() { 0 } else { 1 })
}

/// What the hooks run once a merge or rebase is done.
pub fn after(root: &Path, all: &[Ready]) -> anyhow::Result<()> {
    let waiting = pending(root);
    if waiting.is_empty() {
        return Ok(());
    }
    let names: Vec<String> = all
        .iter()
        .filter(|r| r.g.cannot.is_none() && waiting.iter().any(|p| r.outputs.is_match(p)))
        .map(|r| r.g.name.clone())
        .collect();
    let ask = super::Ask { mode: Mode::Write, names: &names, all: false, base: None };
    let r = super::run(root, all, &ask, &|s| eprintln!("{s}")).map_err(|e| anyhow::anyhow!(e))?;
    let changed: BTreeSet<&str> = r.generators.iter().flat_map(|o| o.changed.iter().map(String::as_str)).collect();
    if !r.ok {
        eprint!("{}", super::cli::text(&r, Mode::Write));
        eprintln!("gm generate: generated files are from one side of the merge until `gm generate` succeeds");
        return Ok(());
    }
    if changed.is_empty() {
        return Ok(());
    }
    let mut args = vec!["--literal-pathspecs", "add", "-A", "--"];
    args.extend(&changed);
    // Ignored ones aren't for committing.
    let _ = git::run(root, &args);
    eprintln!(
        "gm generate: regenerated {} from the merged inputs and staged it. Commit it: `git commit --amend --no-edit`",
        super::run::some_of(&changed.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    );
    Ok(())
}
