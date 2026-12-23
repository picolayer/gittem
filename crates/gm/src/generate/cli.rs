//! `gm generate`.

use std::path::{Path, PathBuf};

use super::run::{Ask, brief, some_of};
use super::{CONFIG_FILE, Files, Mode, Outcome, Report, load, merges, run};

#[derive(clap::Args)]
pub struct Args {
    /// Run these, whatever their state (default: each one the change needs).
    names: Vec<String>,
    /// Change nothing: exit with 1 when generated files aren't what their generators write.
    #[arg(long, conflicts_with = "list")]
    check: bool,
    /// List the generators in the order they run, and which have to.
    #[arg(long)]
    list: bool,
    /// Run every generator, not only the ones the change needs.
    #[arg(long, conflicts_with_all = ["names", "list"])]
    all: bool,
    /// Turn on or off, for this repository: conflicts in generated files resolve themselves, and
    /// their generators run once the merge or rebase is done.
    #[arg(long, value_name = "on|off", value_parser = ["on", "off"], conflicts_with_all = ["names", "check", "list", "all"])]
    merges: Option<String>,
    /// What git runs for a generated file both sides changed.
    #[arg(long, hide = true, num_args = 4, value_names = ["BASE", "OURS", "THEIRS", "PATH"])]
    merge_driver: Option<Vec<String>>,
    /// What the hooks run after a merge or rebase.
    #[arg(long, hide = true)]
    after_merge: bool,
    /// Compare with the merge-base of this ref (default: the base branch).
    #[arg(long)]
    base: Option<String>,
    /// Repository path (default: current directory).
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    #[arg(long)]
    json: bool,
}

/// The checkout's top folder: outputs in it are named from there.
fn top(repo: &Path) -> anyhow::Result<PathBuf> {
    let dir = repo.canonicalize()?;
    let top = crate::git::read_trimmed(&dir, &["rev-parse", "--show-toplevel"]);
    top.map(PathBuf::from).ok_or_else(|| anyhow::anyhow!("{} isn't in a git repository", dir.display()))
}

/// The report for a checkout, as whoever asks may see it.
pub fn report(root: &Path, ask: &Ask, agent: bool, log: &dyn Fn(&str)) -> Result<Report, String> {
    let found = load(root, &Files::read(root), agent)?;
    if ask.mode == Mode::Write {
        merges::refresh(root, &found.generators);
    }
    let mut r = run(root, &found.generators, ask, log)?;
    r.note = found.note;
    Ok(r)
}

pub fn main(a: Args) -> anyhow::Result<i32> {
    let root = top(&a.repo)?;
    let mode = match (a.list, a.check) {
        (true, _) => Mode::List,
        (_, true) => Mode::Check,
        _ => Mode::Write,
    };
    let ask = Ask { mode, names: &a.names, all: a.all, base: a.base.as_deref() };
    let agent = crate::secrets::detect_agent().is_some();
    if a.merges.is_some() || a.merge_driver.is_some() || a.after_merge {
        return merging(&root, &a, agent);
    }
    let r = report(&root, &ask, agent, &|s| eprintln!("{s}")).map_err(|e| anyhow::anyhow!(e))?;
    if a.json {
        println!("{}", serde_json::to_string_pretty(&r)?);
    } else {
        print!("{}", text(&r, mode));
    }
    Ok(if r.ok { 0 } else { 1 })
}

fn merging(root: &Path, a: &Args, agent: bool) -> anyhow::Result<i32> {
    if agent && a.merges.is_some() {
        anyhow::bail!("this changes the repository's git configuration and hooks: a person turns it on or off");
    }
    if a.merges.as_deref() == Some("off") {
        merges::off(root)?;
        println!("Off: git merges generated files as any other. Its configuration and hooks are as they were.");
        return Ok(0);
    }
    let all = load(root, &Files::read(root), agent).map_err(|e| anyhow::anyhow!(e))?.generators;
    if let Some(d) = &a.merge_driver {
        let four: [&str; 4] = d.iter().map(String::as_str).collect::<Vec<_>>().try_into().unwrap_or_default();
        return merges::drive(root, &all, four);
    }
    if a.after_merge {
        merges::after(root, &all)?;
        return Ok(0);
    }
    let left = merges::on(root, &all)?;
    println!(
        "On, for this clone and its worktrees: a conflict in a generated file keeps one side, and its generator runs once the merge or rebase is done. `gm generate --merges off` undoes it."
    );
    left.iter().for_each(|l| println!("To do: {l}."));
    Ok(0)
}

fn list_line(o: &Outcome) -> String {
    let dir = if o.dir.is_empty() { String::new() } else { format!(" (in `{}`)", o.dir) };
    let after = if o.after.is_empty() { String::new() } else { format!("\n    after: {}", o.after.join(", ")) };
    let files = if o.outputs.is_empty() {
        String::new()
    } else {
        format!("\n    {} -> {}", some_of(&o.inputs), some_of(&o.outputs))
    };
    let why = o.why.as_ref().map(|w| format!(": {w}")).unwrap_or_default();
    format!("{}: {}{why}\n    `{}`{dir}, from `{}`{files}{after}\n", o.name, o.status, brief(&o.run), o.from)
}

pub fn text(r: &Report, mode: Mode) -> String {
    let mut out = String::new();
    if let Some(n) = &r.note {
        out.push_str(&format!("Note: {n}.\n"));
    }
    if r.generators.is_empty() {
        out.push_str(&format!("No generators here. Declare them in `{CONFIG_FILE}`: name, run, inputs, outputs.\n"));
        return out;
    }
    if mode == Mode::List {
        r.generators.iter().for_each(|o| out.push_str(&list_line(o)));
        return out;
    }
    for o in &r.generators {
        let secs = o.ms.map(|ms| format!(" in {:.1}s", ms as f64 / 1000.0)).unwrap_or_default();
        let why = o.why.as_deref().unwrap_or_default();
        match o.status {
            "generated" if o.changed.is_empty() => out.push_str(&format!("{}: ran{secs}, no file changed\n", o.name)),
            "generated" => out.push_str(&format!("{}: wrote {}{secs}\n", o.name, some_of(&o.changed))),
            "stale" => out.push_str(&format!(
                "{}: {} {} out of date ({why}). Run `gm generate` and commit what it writes.\n",
                o.name,
                some_of(&o.changed),
                if o.changed.len() == 1 { "is" } else { "are" },
            )),
            "failed" => out.push_str(&format!(
                "{}: `{}` failed{secs}:\n    {}\n",
                o.name,
                brief(&o.run),
                why.trim_end().replace('\n', "\n    ")
            )),
            "skipped" => out.push_str(&format!("{}: not run: {why}\n", o.name)),
            _ => {}
        }
        if !o.undeclared.is_empty() {
            out.push_str(&format!(
                "{}: also wrote {}, not in its outputs. Add them in `{CONFIG_FILE}`.\n",
                o.name,
                some_of(&o.undeclared)
            ));
        }
    }
    let cannot = r.generators.iter().filter(|o| o.status == "cannot").count();
    if cannot > 0 {
        out.push_str(&format!("{cannot} can't run as set up: `gm generate --list` says why.\n"));
    }
    let current = r.generators.iter().filter(|o| o.status == "current").count();
    if current > 0 && current + cannot == r.generators.len() {
        out.push_str(&format!(
            "Generated files are up to date ({current} generator{}).\n",
            if current == 1 { "" } else { "s" }
        ));
    } else if current > 0 {
        out.push_str(&format!("{current} more up to date.\n"));
    }
    out
}
