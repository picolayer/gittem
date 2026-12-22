//! Re-embeds the web GUI when it's rebuilt, and records which build this is (`GM_VERSION`).

use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../../web/dist");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-env=GM_VERSION={}", version());
}

/// The crate's version for the commit a release tag names, else the version with the commits
/// since the tag, the commit and `dirty` for uncommitted changes: `0.1.1-153-g18fa8df-dirty`.
/// Without a git checkout (a source archive, `cargo install`) it's the crate's version. A debug
/// build says `0.1.1-dev`: recording the commit there would recompile gm after every commit.
fn version() -> String {
    let krate = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    if std::env::var("PROFILE").as_deref() != Ok("release") {
        return format!("{krate}-dev");
    }
    let root = Path::new("../..");
    // Only gittem's own checkout: not a repository that happens to hold a copy of the source.
    if !root.join(".git").exists() {
        return krate;
    }
    let git = |args: &[&str]| {
        let out = Command::new("git").arg("-C").arg(root).args(args).output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
    };
    // The log changes with every commit and checkout, the sources with every edit.
    if let Some(log) = git(&["rev-parse", "--path-format=absolute", "--git-path", "logs/HEAD"]) {
        println!("cargo:rerun-if-changed={log}");
    }
    println!("cargo:rerun-if-changed=src");
    let tag = format!("v{krate}");
    let Some(told) = git(&["describe", "--tags", "--always", "--dirty", "--match", &tag]) else { return krate };
    match told.strip_prefix(&tag) {
        Some(rest) => format!("{krate}{rest}"),
        // No such tag here (a shallow clone, or a version not released yet): the commit alone.
        None => format!("{krate}-g{told}"),
    }
}
