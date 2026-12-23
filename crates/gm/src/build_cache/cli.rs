//! `gm cache builds | on | off | env`: the compile caches worktrees share. They need no hub.

use std::path::Path;

use super::detect::{Cache, Report, State, report};
use super::{RepoSettings, Settings, TOOLS, Tool, load, repo_settings, save, valid_size, wanted};

#[derive(clap::Subcommand)]
pub(crate) enum Cmd {
    /// The compile and package caches this repository's tools have: which are on and shared
    /// between worktrees, their size and hits, and how to turn on the others.
    Builds {
        #[arg(long)]
        json: bool,
    },
    /// Turn on a compile cache shared by every worktree, for commands gittem runs: `sccache`
    /// (Rust) or `ccache` (C and C++ with CMake). Without a name, those this repository can use.
    On {
        #[arg(value_parser = ["sccache", "ccache"])]
        tool: Option<String>,
        /// The most each cache may take on disk, such as 10G (default 5G).
        #[arg(long)]
        size: Option<String>,
    },
    /// Turn compile caches off for you, whatever the repository says. The files stay.
    Off {
        #[arg(value_parser = ["sccache", "ccache"])]
        tool: Option<String>,
    },
    /// Print the variables that turn the caches on, for a shell: eval "$(gm cache env)"
    Env,
}

pub(crate) fn run(cmd: Cmd) -> anyhow::Result<()> {
    let cwd = std::env::current_dir()?;
    let root = crate::up::git_root(&cwd).unwrap_or(cwd);
    match cmd {
        Cmd::Builds { json } => {
            let r = report(&root);
            if json {
                let mut v = serde_json::to_value(&r)?;
                v["text"] = text(&r).into();
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                print!("{}", text(&r));
            }
        }
        Cmd::On { tool, size } => println!("{}", switch(&root, tool.as_deref(), true, size)?),
        Cmd::Off { tool } => println!("{}", switch(&root, tool.as_deref(), false, None)?),
        Cmd::Env => {
            let env = super::env(&root);
            if env.is_empty() {
                eprintln!("gm: no compile cache is on for this repository (`gm cache builds` says why)");
            }
            for (k, v) in env {
                println!("export {k}='{}'", v.replace('\'', "'\\''"));
            }
        }
    }
    Ok(())
}

/// Turn a cache (or, with no name, those the repository can use) on or off in the person's
/// settings. What to tell them.
pub fn switch(root: &Path, tool: Option<&str>, on: bool, size: Option<String>) -> anyhow::Result<String> {
    let home = crate::sysdetect::gittem_dir();
    let (mut s, error) = load(&home);
    if let Some(e) = error {
        anyhow::bail!("{e}. Fix or remove {} first", crate::config::user_file(&home).display());
    }
    if let Some(size) = &size {
        anyhow::ensure!(valid_size(size), "`{size}` isn't a size: a whole number with K, M, G or T, such as 5G");
    }
    let tools: Vec<Tool> = match tool {
        Some(t) => vec![Tool::parse(t).ok_or_else(|| anyhow::anyhow!("no compile cache `{t}`: sccache or ccache"))?],
        None if !on => TOOLS.to_vec(),
        None => {
            let caches = report(root).caches;
            TOOLS.into_iter().filter(|t| caches.iter().any(|c| c.managed && c.tool == t.name())).collect()
        }
    };
    anyhow::ensure!(!tools.is_empty(), "nothing here to turn on: gittem runs sccache for Rust and ccache for CMake");
    for t in &tools {
        anyhow::ensure!(
            !on || t.bin().is_some(),
            "{0} isn't installed. {1}",
            t.name(),
            super::detect::how_to_install(*t)
        );
        let field = match t {
            Tool::Sccache => &mut s.sccache,
            Tool::Ccache => &mut s.ccache,
        };
        *field = Some(on);
    }
    s.size = size.or(s.size);
    save(&home, &s).map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(said(&tools, on, &s, &repo_settings(root)))
}

fn said(tools: &[Tool], on: bool, s: &Settings, repo: &RepoSettings) -> String {
    let names = tools.iter().map(|t| t.name()).collect::<Vec<_>>().join(" and ");
    if !on {
        return format!("{names}: off for you, in every repository. `gm cache builds` shows what's left on disk.");
    }
    if let Some(t) = tools.iter().find(|t| !wanted(**t, s, repo)) {
        return format!("{} is on for you, but this repository turns it off in gittem.toml.", t.name());
    }
    format!(
        "{names}: on, at most {} each, for worktree setup, local services, jobs and agents gittem starts, and `gm run` without secrets.\nFor this shell: eval \"$(gm cache env)\"",
        s.size.as_deref().unwrap_or(super::SIZE)
    )
}

/// In the units the settings use: 1 GB is 1024 MB.
pub fn size(b: u64) -> String {
    match b {
        0..=0xF_FFFF => format!("{} kB", b >> 10),
        0x10_0000..=0x3FFF_FFFF => format!("{} MB", b >> 20),
        _ => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
    }
}

fn line(c: &Cache) -> String {
    let state = match c.state {
        State::On => "on",
        State::PerWorktree => "one per worktree",
        State::Off => "off",
        State::NotInstalled => "not installed",
    };
    let mut out = format!("{} ({}): {state}. {}\n", c.title, c.keeps, c.why);
    if let Some(n) = &c.counts {
        let mut parts = Vec::new();
        if let Some(rate) = (100 * n.hits).checked_div(n.hits + n.misses) {
            parts.push(format!("{} hits, {} misses ({rate} %)", n.hits, n.misses));
        }
        if let Some(ms) = n.saved_ms.filter(|ms| *ms >= 1000) {
            parts.push(format!("about {} of compiling saved", crate::text::secs(ms as f64 / 1000.0)));
        }
        let limit = c.limit.map(|l| format!(" of at most {}", size(l))).unwrap_or_default();
        parts.push(format!("{}{limit} on disk", size(c.bytes.unwrap_or(0))));
        out.push_str(&format!("  {}\n", parts.join(", ")));
    }
    if !c.fix.is_empty() {
        let fix = if c.fix.starts_with("gm ") { format!("`{}`", c.fix) } else { c.fix.clone() };
        out.push_str(&format!("  To turn it on: {fix}\n"));
    }
    out
}

/// The report as the CLI prints it and agents read it.
pub fn text(r: &Report) -> String {
    let mut out = String::new();
    if let Some(e) = &r.config_error {
        out.push_str(&format!("{e}\nCompile caches are off until it's fixed.\n\n"));
    }
    if r.caches.is_empty() {
        out.push_str("No compile or package cache applies here: gittem found no build tool it knows.\n");
    }
    for c in &r.caches {
        out.push_str(&line(c));
    }
    out
}
