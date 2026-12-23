//! `gm ext`: validate.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde_json::json;

use super::manifest::warnings;
use super::version::{self, Version};
use super::{FOLDER, MANIFEST, Place, permissions};

#[derive(clap::Subcommand)]
pub enum Cmd {
    /// Check an extension's manifest, without running anything.
    Validate {
        /// An extension's id, or a folder with a gittem-extension.yaml (default: all of them).
        extension: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

pub async fn cli(repo: &Path, cmd: Cmd) -> Result<i32> {
    match cmd {
        Cmd::Validate { extension, json } => validate(repo, extension, json),
    }
}

fn validate(repo: &Path, which: Option<String>, as_json: bool) -> Result<i32> {
    let folder = which.as_ref().map(PathBuf::from).filter(|p| p.join(MANIFEST).is_file());
    let found: Vec<(String, Version)> = match (folder, which) {
        (Some(f), _) => vec![(f.display().to_string(), version::in_folder(&f)?)],
        (None, which) => {
            let mut all = version::working(&Place::of(repo)?.checkout)?;
            match which {
                Some(id) => match all.remove(&id) {
                    Some(v) => vec![(id, v)],
                    None => bail!("no extension `{id}` in {FOLDER}"),
                },
                None => all.into_iter().collect(),
            }
        }
    };
    let ok = found.iter().all(|(_, v)| v.manifest.is_ok());
    if as_json {
        let list: Vec<_> = found
            .iter()
            .map(|(id, v)| {
                let m = v.manifest.as_ref().ok();
                json!({
                    "extension": id,
                    "hash": v.hash,
                    "ok": m.is_some(),
                    "problems": v.manifest.as_ref().err(),
                    "warnings": m.map(warnings),
                    "permissions": m.map(permissions::describe),
                    "note": m.map(|_| permissions::NO_SANDBOX),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&json!({ "ok": ok, "extensions": list }))?);
        return Ok(i32::from(!ok));
    }
    if found.is_empty() {
        println!("No extensions in {FOLDER}.");
    }
    for (id, v) in &found {
        match &v.manifest {
            Ok(m) => {
                println!("{id} {}: the manifest is valid ({} files)", m.version, v.files.len());
                warnings(m).iter().for_each(|w| println!("  note: {w}"));
                print!("{}", permissions::render(m));
                println!("  {}", permissions::NO_SANDBOX);
            }
            Err(problems) => {
                println!("{id}: {}", if problems.len() == 1 { "1 problem" } else { "problems" });
                problems.iter().for_each(|p| println!("  {p}"));
            }
        }
    }
    Ok(i32::from(!ok))
}
