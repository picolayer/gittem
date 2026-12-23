//! `gm secrets import`: a first `gittem.toml` from the script, `.env.example` or mapping
//! file a team has today. It only reads the text: nothing is run, no secret manager is asked, and
//! neither a `.env` file nor a value written in a script is repeated.

mod files;
mod propose;
mod script;
mod text;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::{POLICY, Policy};
use text::{Lang, rx};

/// One variable, and the secret it comes from: `{STAGE}_API_KEY` is each stage's own.
#[derive(Clone, Debug, PartialEq)]
struct Give {
    env: String,
    secret: String,
    /// The folder of the env file it was written to; empty for the root.
    folder: String,
    line: usize,
}

/// What the inputs say.
#[derive(Default, Debug)]
struct Found {
    gives: Vec<Give>,
    stages: Vec<String>,
    default_stage: Option<String>,
    region: Option<String>,
    profile: Option<String>,
    /// (folder, variable, value) for values that can't be secrets.
    values: Vec<(String, String, String)>,
    /// What couldn't be worked out.
    notes: Vec<String>,
}

/// Print the proposal, or write it with `write`.
pub(super) fn cli(root: &Path, files: &[PathBuf], write: bool) -> Result<i32> {
    let mut found = Found::default();
    for f in files {
        let one = read(root, f)?;
        found.gives.extend(one.gives);
        for s in one.stages {
            if !found.stages.contains(&s) {
                found.stages.push(s);
            }
        }
        found.default_stage = found.default_stage.or(one.default_stage);
        found.region = found.region.or(one.region);
        found.profile = found.profile.or(one.profile);
        found.values.extend(one.values);
        let name = f.display();
        found.notes.extend(one.notes.into_iter().map(|n| if files.len() > 1 { format!("{name}: {n}") } else { n }));
    }
    if found.gives.is_empty() {
        for n in &found.notes {
            eprintln!("· couldn't work out {n}");
        }
        bail!(
            "no secret and the variable it goes to found there: write {POLICY} by hand (https://gittem.com/docs/guide/secrets/)"
        );
    }
    let names: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
    let p = propose::propose(&found, &names.join(", "));
    Policy::parse(&p.yaml).context("the proposal isn't a valid policy: please report this")?;
    let bad = |e: String| anyhow::anyhow!("{e}");
    let toml = crate::config::cli::as_toml(crate::config::Section::Secrets, &p.yaml).map_err(bad)?;
    if write {
        if crate::config::has(root, crate::config::Section::Secrets) {
            bail!("{POLICY} is there already: run without --write and merge what you need by hand");
        }
        let (name, text) = crate::config::to_write(root, crate::config::Section::Secrets.old()).map_err(bad)?;
        crate::config::write(root, name, &crate::config::with(&text, &toml)).map_err(bad)?;
        println!("✓ wrote the policy to {name}: {}", p.summary);
    } else {
        print!("{toml}");
        eprintln!("\n{}", p.summary);
    }
    if !p.notes.is_empty() {
        eprintln!("\nCouldn't work out, so look at these yourself:");
        for n in &p.notes {
            eprintln!("  · {n}");
        }
    }
    eprintln!(
        "\nNext: {}compare with `gm secrets sync --dry-run`, then have it reviewed: agents get nothing until it is merged.",
        if write { "" } else { "save it with --write, " }
    );
    Ok(0)
}

fn read(root: &Path, file: &Path) -> Result<Found> {
    let real = file.canonicalize().with_context(|| format!("{}", file.display()))?;
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    // By both names: a link to `.env` is `.env`.
    if [name(file), name(&real)].iter().any(|n| holds_values(n)) {
        bail!(
            "{} holds values, and gm doesn't open it: give the script that writes it, or its .env.example",
            file.display()
        );
    }
    if std::fs::metadata(&real)?.len() > 1 << 20 {
        bail!("{} is too large to be a script", file.display());
    }
    let text = std::fs::read_to_string(&real).with_context(|| format!("{}", file.display()))?;
    let (name, ext) = (name(&real), real.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default());
    if is_example(&name) {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let dir = real.parent().and_then(|d| d.strip_prefix(root).ok()).unwrap_or(Path::new(""));
        return Ok(example(&text, &dir.to_string_lossy()));
    }
    let first = text.lines().next().unwrap_or("");
    let shebang = |s: &str| first.starts_with("#!") && first.contains(s);
    let lang = match ext.as_str() {
        "sh" | "bash" | "zsh" => Lang::Shell,
        "py" => Lang::Python,
        "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" => Lang::Js,
        "json" | "yaml" | "yml" => {
            let v = serde_yaml_ng::from_str(&text).with_context(|| format!("reading {}", file.display()))?;
            return Ok(mapping(&v));
        }
        _ if shebang("python") => Lang::Python,
        _ if shebang("node") => Lang::Js,
        _ if shebang("sh") => Lang::Shell,
        _ => bail!(
            "{}: gm reads shell, Python and JavaScript or TypeScript scripts, JSON and YAML mappings, and .env.example files",
            file.display()
        ),
    };
    Ok(script::read(lang, &text))
}

fn is_example(name: &str) -> bool {
    name.contains("env") && ["example", "sample", "template", "dist"].iter().any(|e| name.split('.').any(|p| p == *e))
}

/// Whether a file of this name is an env file with real values.
fn holds_values(name: &str) -> bool {
    (name == ".env" || name.starts_with(".env.") || name.ends_with(".env") || name == ".envrc") && !is_example(name)
}

/// The names in a `.env.example`. What it has as values isn't looked at.
fn example(text: &str, folder: &str) -> Found {
    let line = rx(r"^\s*(?:export\s+)?([A-Za-z_]\w*)\s*=");
    let gives = text.lines().enumerate().filter_map(|(i, l)| {
        let env = line.captures(l)?[1].to_string();
        Some(Give { secret: format!("{{STAGE}}_{env}"), env, folder: folder.into(), line: i + 1 })
    });
    Found {
        gives: gives.collect(),
        notes: vec![
            "where the values come from: the file has only names. Set source.region and profile".into(),
            "which of these are secrets: move plain settings to `values`".into(),
        ],
        ..Default::default()
    }
}

/// A mapping of variables to secret names, under stages and folders in any order.
fn mapping(v: &serde_yaml_ng::Value) -> Found {
    let mut found = Found::default();
    let words = stage_words();
    walk(v, None, "", &words, &mut found);
    if found.stages.is_empty() {
        found.notes.push("the stages".into());
    }
    found.notes.push("the AWS region: set source.region, or AWS_REGION where you sync".into());
    found.notes.dedup();
    found
}

fn walk(v: &serde_yaml_ng::Value, stage: Option<&str>, folder: &str, words: &[&str], found: &mut Found) {
    use serde_yaml_ng::Value;
    let give = |env: &str, secret: &str, found: &mut Found| {
        let secret = rx(r"\$?\{+\s*(?i:stage|env|environment)\s*\}+").replace_all(secret, "{STAGE}").into_owned();
        // `{STAGE}_X` in every stage, or each stage's own written out.
        let own = stage.and_then(|s| secret.strip_prefix(&format!("{}_", s.to_uppercase())));
        let secret = own.map(|n| format!("{{STAGE}}_{n}")).unwrap_or(secret);
        let g = Give { env: env.into(), secret, folder: folder.into(), line: 0 };
        if !found.gives.contains(&g) {
            found.gives.push(g);
        }
    };
    match v {
        Value::Mapping(m) => {
            for (k, v) in m {
                let Some(k) = k.as_str() else { continue };
                match v {
                    Value::String(s) if k == "region" => found.region = Some(s.clone()),
                    Value::String(s) if k == "profile" => found.profile = Some(s.clone()),
                    Value::String(s) if is_env_name(k) => {
                        // Written like a variable: anything else could be a value, and isn't repeated.
                        if rx(r"^[A-Z0-9$]*(\{+ *\w+ *\}+)?[A-Z0-9]*_[A-Z0-9_]+$").is_match(s) {
                            give(k, s, found);
                        } else {
                            found.notes.push(format!("{k}: what it is set to doesn't look like a secret's name"));
                        }
                    }
                    Value::String(_) | Value::Number(_) | Value::Bool(_) | Value::Null => {}
                    _ => {
                        let k_low = k.to_lowercase();
                        if words.contains(&k_low.as_str()) {
                            if !found.stages.contains(&k_low) {
                                found.stages.push(k_low.clone());
                            }
                            walk(v, Some(&k_low), folder, words, found);
                        } else if k.contains(".env") || k.contains('/') {
                            let dir = k.trim_start_matches("./");
                            let dir = if k.contains(".env") { dir.rsplit_once('/').map_or("", |d| d.0) } else { dir };
                            walk(v, stage, dir.trim_end_matches('/'), words, found);
                        } else {
                            walk(v, stage, folder, words, found);
                        }
                    }
                }
            }
        }
        Value::Sequence(l) => {
            for i in l {
                match i.as_str() {
                    Some(n) if words.contains(&n) && !found.stages.iter().any(|s| s == n) => {
                        found.stages.push(n.into())
                    }
                    Some(n) if is_env_name(n) => {
                        let g =
                            Give { env: n.into(), secret: format!("{{STAGE}}_{n}"), folder: folder.into(), line: 0 };
                        if !found.gives.contains(&g) {
                            found.gives.push(g);
                        }
                    }
                    Some(_) => {}
                    None => walk(i, stage, folder, words, found),
                }
            }
        }
        _ => {}
    }
}

fn stage_words() -> Vec<&'static str> {
    vec!["development", "dev", "testing", "test", "staging", "preview", "sandbox", "qa", "uat", "production", "prod"]
}

fn is_env_name(n: &str) -> bool {
    n.len() > 1
        && n.starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
        && n.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// `v` if it can't be a secret: a local URL without a user, a port, a switch.
fn literal_value(v: &str) -> Option<String> {
    rx(r"^(https?://(localhost|127\.0\.0\.1)(:\d+)?(/[a-z0-9/-]{0,30})?|localhost|127\.0\.0\.1|\d{1,5}|true|false)$")
        .is_match(v)
        .then(|| v.to_string())
}

#[cfg(test)]
mod tests;
