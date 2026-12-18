//! `gittem`: gittem's command by its full name. It runs the `gm` installed next to it, with the
//! same arguments, so `gittem verify` and `gm verify` are the same command. A program of its own
//! rather than a second build of `gm`: installing both costs one build.
use std::process::{Command, exit};

fn main() {
    let name = if cfg!(windows) { "gm.exe" } else { "gm" };
    let gm = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join(name))).filter(|p| p.is_file());
    let Some(gm) = gm else {
        eprintln!(
            "gittem: no {name} next to this program; install both with `cargo install --path crates/gm` from the gittem repository"
        );
        exit(127);
    };
    let mut cmd = Command::new(&gm);
    cmd.args(std::env::args_os().skip(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = cmd.exec();
        eprintln!("gittem: couldn't run {}: {err}", gm.display());
        exit(126);
    }
    #[cfg(not(unix))]
    match cmd.status() {
        Ok(s) => exit(s.code().unwrap_or(1)),
        Err(err) => {
            eprintln!("gittem: couldn't run {}: {err}", gm.display());
            exit(126);
        }
    }
}
