//! `gm --help`: the commands in groups, a line each. `gm <command> --help` has the rest.

use clap::CommandFactory;

/// Every command, by what it's for. A test keeps this and the commands in step.
const GROUPS: &[(&str, &[&str])] = &[
    ("Setup", &["up", "down", "init", "onboard", "config", "context"]),
    ("Code", &["explore", "notes", "docs", "design", "deps", "sbom", "index", "tool"]),
    (
        "Your change",
        &[
            "generate",
            "check",
            "diag",
            "test",
            "coverage",
            "verify",
            "verified",
            "failures",
            "deploy",
            "base",
            "changelog",
            "tools",
        ],
    ),
    ("CI and pull requests", &["wait", "ci", "github"]),
    ("Work in flight", &["worktree", "similar", "team", "inbox", "send"]),
    ("This machine", &["run", "secrets", "ext", "services", "resources", "effects", "cache"]),
    ("gittem itself", &["hub", "node", "mcp", "feedback"]),
];

/// The command line, with its help in groups: clap prints subcommands as one list.
pub(crate) fn command() -> clap::Command {
    let cmd = super::Cli::command();
    let mut out = String::new();
    for (title, names) in GROUPS {
        out.push_str(&format!("{title}:\n"));
        for name in *names {
            let about = cmd.find_subcommand(name).and_then(|c| c.get_about()).map(|a| a.to_string());
            out.push_str(&format!("  {name:<10} {}\n", about.unwrap_or_default()));
        }
        out.push('\n');
    }
    out.push_str("`gm help <command>` says more about one.");
    cmd.help_template("{about}\n\n{usage-heading} {usage}{after-help}\n\nOptions:\n{options}\n").after_help(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Run `f` with the stack a program's main thread has. A test's thread has a quarter of it,
    /// and in a debug build putting all the commands together takes more than that.
    pub(crate) fn on_a_main_stack(f: fn()) {
        let t = std::thread::Builder::new().stack_size(8 << 20).spawn(f).unwrap();
        if let Err(e) = t.join() {
            std::panic::resume_unwind(e);
        }
    }

    /// Clap checks a subcommand's flags only once that subcommand runs, and panics then.
    #[test]
    fn every_command_is_put_together_right() {
        on_a_main_stack(|| command().debug_assert());
    }

    #[test]
    fn the_help_lists_every_command_once_in_a_few_words() {
        on_a_main_stack(|| {
            let mut cmd = command();
            let mut grouped: Vec<&str> = GROUPS.iter().flat_map(|(_, n)| n.iter().copied()).collect();
            grouped.sort_unstable();
            let mut all: Vec<String> = cmd.get_subcommands().map(|c| c.get_name().to_string()).collect();
            all.sort_unstable();
            assert_eq!(grouped, all, "each command belongs in one group of cli/help.rs");
            for c in cmd.get_subcommands() {
                let about = c.get_about().map(|a| a.to_string()).unwrap_or_default();
                assert!(
                    about.split_whitespace().count() <= 10,
                    "`gm {}`: the first line of its doc comment is its line in `gm --help`; keep it to ten words",
                    c.get_name()
                );
            }
            let help = cmd.render_help().to_string();
            assert!(help.len() < 3_500, "{} characters", help.len());
            assert!(help.contains("Setup:\n  up ") && help.contains("--version"), "{help}");
        });
    }
}
