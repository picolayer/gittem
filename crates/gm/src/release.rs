//! What a release changes besides its CHANGELOG.md section: the version in the project's
//! manifests (`release: files:` in gittem.toml), the compare links at the end of
//! CHANGELOG.md, and whether the commits since the last release (read as Conventional Commits)
//! ask for a bigger version than the entries do.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::changelog::Bump;
use crate::git;

#[derive(Debug, Default, Deserialize)]
struct ProjectFile {
    release: Option<Settings>,
}

/// `[release]` in gittem.toml.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Files whose version a release sets: Cargo.toml, pyproject.toml, package.json or any JSON
    /// file with a top-level `"version"`. A Cargo package's entry in Cargo.lock follows.
    #[serde(default)]
    pub files: Vec<String>,
    /// The tag of a release, with `{version}` in it. Default `v{version}`.
    #[serde(default)]
    pub tag: Option<String>,
}

pub fn settings(root: &Path) -> Result<Settings> {
    let bad = |e: String| anyhow::anyhow!("{e}").context("`release` in gittem.toml");
    let Some(y) = crate::config::try_project(root, None, "release").map_err(bad)? else {
        return Ok(Settings::default());
    };
    let f: ProjectFile = crate::config::yaml(&y).map_err(bad)?;
    Ok(f.release.unwrap_or_default())
}

pub fn tag(s: &Settings, version: &str) -> String {
    s.tag.as_deref().unwrap_or("v{version}").replace("{version}", version)
}

/// The version a manifest (TOML or JSON) gives, where a release would set it.
pub fn version_in(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    if path.extension().is_some_and(|e| e == "json") {
        return serde_json::from_str::<serde_json::Value>(&text).ok()?["version"].as_str().map(String::from);
    }
    let doc: toml_edit::DocumentMut = text.parse().ok()?;
    let tables: [&[&str]; 4] = [&["package"], &["workspace", "package"], &["project"], &["tool", "poetry"]];
    tables.iter().find_map(|path| {
        let table = path.iter().try_fold(doc.as_item(), |i, k| i.get(k))?;
        table.get("version")?.as_str().map(String::from)
    })
}

/// The newest release tag HEAD contains.
pub fn last_tag(root: &Path, s: &Settings) -> Option<String> {
    let pattern = tag(s, "[0-9]*");
    git::read_trimmed(root, &["describe", "--tags", "--abbrev=0", "--match", &pattern, "HEAD"])
        .filter(|t| !t.is_empty())
}

/// A file a release set: its path and the version it had.
#[derive(Debug, Clone, Serialize)]
pub struct Set {
    pub path: String,
    pub was: String,
}

/// Set `version` in each file (and Cargo.lock for Cargo packages). With `dry_run`, only say what
/// would change. Fails before writing anything when a file can't take a version.
pub fn set_versions(root: &Path, files: &[String], version: &str, dry_run: bool) -> Result<Vec<Set>> {
    let mut writes: Vec<(std::path::PathBuf, String, Set)> = Vec::new();
    let mut crates: Vec<(String, std::path::PathBuf)> = Vec::new();
    for f in files {
        let p = root.join(f);
        let text = std::fs::read_to_string(&p).with_context(|| format!("release file {f}"))?;
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let (out, was) = if name.ends_with(".toml") {
            let mut doc: toml_edit::DocumentMut = text.parse().with_context(|| format!("{f}: not TOML"))?;
            let tables: &[&[&str]] = &[&["package"], &["workspace", "package"], &["project"], &["tool", "poetry"]];
            let package = doc.get("package").and_then(|t| t.get("name")).and_then(|n| n.as_str()).map(String::from);
            let mut was = None;
            for path in tables {
                // `get_mut`, not indexing: indexing adds the tables it doesn't find.
                let mut item = Some(doc.as_item_mut());
                for k in path.iter() {
                    item = item.and_then(|i| i.get_mut(*k));
                }
                if let Some(v) =
                    item.and_then(|i| i.get_mut("version")).and_then(|v| v.as_value_mut()).filter(|v| v.is_str())
                {
                    was = v.as_str().map(String::from);
                    let decor = v.decor().clone();
                    *v = version.into();
                    *v.decor_mut() = decor;
                    if let (["package"], Some(n)) = (*path, &package) {
                        crates.push((n.clone(), p.parent().unwrap_or(root).to_path_buf()));
                    }
                    break;
                }
            }
            let Some(was) = was else {
                bail!(
                    "{f}: no version to set ([package], [workspace.package], [project] or [tool.poetry] `version = \"...\"`)"
                )
            };
            (doc.to_string(), was)
        } else if name.ends_with(".json") {
            let Some((out, was)) = set_json_version(&text, version) else {
                bail!("{f}: no top-level \"version\" to set")
            };
            (out, was)
        } else {
            bail!("{f}: a release sets versions in Cargo.toml, pyproject.toml and JSON files");
        };
        writes.push((p, out, Set { path: f.clone(), was }));
    }
    // Cargo.lock lists each workspace package with its version. It is the one beside the
    // workspace's Cargo.toml (the nearest with a `[workspace]` table), else the package's own.
    for (name, dir) in crates {
        let is_workspace = |d: &Path| {
            std::fs::read_to_string(d.join("Cargo.toml"))
                .ok()
                .and_then(|t| t.parse::<toml_edit::DocumentMut>().ok())
                .is_some_and(|doc| doc.contains_key("workspace"))
        };
        let home = dir.ancestors().take_while(|d| d.starts_with(root)).find(|d| is_workspace(d)).unwrap_or(&dir);
        let lock = home.join("Cargo.lock");
        if !lock.is_file() {
            continue;
        }
        let at = writes.iter().position(|(p, _, _)| *p == lock);
        let text = match at {
            Some(i) => writes[i].1.clone(),
            None => std::fs::read_to_string(&lock)?,
        };
        let mut doc: toml_edit::DocumentMut = text.parse().context("Cargo.lock: not TOML")?;
        let mut was = None;
        if let Some(pkgs) = doc.get_mut("package").and_then(|p| p.as_array_of_tables_mut()) {
            for t in pkgs.iter_mut() {
                if t.get("name").and_then(|n| n.as_str()) == Some(name.as_str())
                    && t.get("source").is_none()
                    && let Some(v) = t.get_mut("version").and_then(|v| v.as_value_mut())
                {
                    was = v.as_str().map(String::from);
                    let decor = v.decor().clone();
                    *v = version.into();
                    *v.decor_mut() = decor;
                }
            }
        }
        let Some(was) = was else { continue };
        let rel = lock.strip_prefix(root).unwrap_or(&lock).to_string_lossy().into_owned();
        match at {
            Some(i) => writes[i].1 = doc.to_string(),
            None => writes.push((lock, doc.to_string(), Set { path: rel, was })),
        }
    }
    if !dry_run {
        for (p, out, _) in &writes {
            std::fs::write(p, out).with_context(|| format!("writing {}", p.display()))?;
        }
    }
    Ok(writes.into_iter().map(|(_, _, s)| s).collect())
}

/// Replace the string value of the top-level `"version"` key, keeping the file as it is otherwise.
pub fn set_json_version(text: &str, version: &str) -> Option<(String, String)> {
    let b = text.as_bytes();
    let (mut i, mut depth) = (0usize, 0i32);
    // The end of the string that starts at `s` (on its opening quote): the index after the closing one.
    let string_end = |s: usize| -> Option<usize> {
        let mut j = s + 1;
        while j < b.len() {
            match b[j] {
                b'\\' => j += 2,
                b'"' => return Some(j + 1),
                _ => j += 1,
            }
        }
        None
    };
    let skip_ws = |mut j: usize| {
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        j
    };
    while i < b.len() {
        match b[i] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b'"' => {
                let end = string_end(i)?;
                let key = &text[i + 1..end - 1];
                let after = skip_ws(end);
                if depth == 1 && key == "version" && b.get(after) == Some(&b':') {
                    let v = skip_ws(after + 1);
                    if b.get(v) != Some(&b'"') {
                        return None;
                    }
                    let vend = string_end(v)?;
                    let was = text[v + 1..vend - 1].to_string();
                    return Some((format!("{}\"{version}\"{}", &text[..v], &text[vend..]), was));
                }
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Keep the compare links at the end of a changelog current: `[Unreleased]: …/compare/A...HEAD`
/// becomes `…/compare/TAG...HEAD`, with `[VERSION]: …/compare/A...TAG` below it. A changelog
/// without those links is left as it is.
pub fn link_refs(changelog: &str, version: &str, tag: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut done = false;
    for l in changelog.lines() {
        if !done && l.to_ascii_lowercase().starts_with("[unreleased]:") {
            let url = l.split_once(':').map(|(_, u)| u.trim()).unwrap_or("");
            if let Some((base, range)) = url.split_once("/compare/")
                && let Some(from) = range.strip_suffix("...HEAD")
            {
                let key = &l[..l.find(':').unwrap_or(0)];
                out.push(format!("{key}: {base}/compare/{tag}...HEAD"));
                out.push(format!("[{version}]: {base}/compare/{from}...{tag}"));
                done = true;
                continue;
            }
        }
        out.push(l.to_string());
    }
    let mut s = out.join("\n");
    if changelog.ends_with('\n') {
        s.push('\n');
    }
    s
}

/// The commits since the last release, read as Conventional Commits.
#[derive(Debug, Clone, Serialize)]
pub struct Commits {
    pub since: String,
    pub count: usize,
    pub bump: Bump,
    /// Commits whose message isn't in the form: they say nothing about the version.
    pub unreadable: usize,
    /// First lines of the commits marked breaking.
    pub breaking: Vec<String>,
    /// First lines of `feat` commits.
    pub features: Vec<String>,
}

pub fn commits(root: &Path, s: &Settings) -> Option<Commits> {
    let since = last_tag(root, s)?;
    let any = crate::commits::Rules { types: vec![], max_header: usize::MAX };
    let log = crate::commits::log(root, &format!("{since}..HEAD"), &any).ok()?;
    let ms: Vec<&crate::commits::Message> = log.iter().filter_map(|l| l.message.as_ref()).collect();
    Some(Commits {
        count: log.len(),
        bump: crate::commits::bump(ms.iter().copied()),
        unreadable: log.iter().filter(|l| l.message.is_none()).count(),
        breaking: log
            .iter()
            .filter(|l| l.message.as_ref().is_some_and(|m| m.breaking))
            .map(|l| l.header.clone())
            .collect(),
        features: log
            .iter()
            .filter(|l| l.message.as_ref().is_some_and(|m| m.kind == "feat"))
            .map(|l| l.header.clone())
            .collect(),
        since,
    })
}

/// Where the commits and the entries disagree about the version.
pub fn disagreements(c: &Commits, entries: Bump) -> Vec<String> {
    let mut v = Vec::new();
    if c.bump == Bump::Major && entries < Bump::Major {
        v.push(format!(
            "{} commit{} since {} {} breaking (`{}`), but no entry is: mark the entry `breaking: true`, or `breaking: false` if callers keep working",
            c.breaking.len(),
            if c.breaking.len() == 1 { "" } else { "s" },
            c.since,
            if c.breaking.len() == 1 { "is marked" } else { "are marked" },
            c.breaking[0]
        ));
    } else if c.bump == Bump::Minor && entries < Bump::Minor {
        v.push(format!("{} `feat` commit{} since {} (`{}`) but the entries ask only for a {}: add an `added` entry for what users get", c.features.len(), if c.features.len() == 1 { "" } else { "s" }, c.since, c.features[0], entries.name()));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_a_json_version_and_nothing_else() {
        let src = "{\n  \"name\": \"x\",\n  \"deps\": { \"version\": \"9\" },\n  \"version\": \"0.1.0\", \"k\": \"\\\"version\\\"\"\n}\n";
        let (out, was) = set_json_version(src, "0.2.0").unwrap();
        assert_eq!(was, "0.1.0");
        assert_eq!(out, src.replace("\"version\": \"0.1.0\"", "\"version\": \"0.2.0\""));
        assert!(set_json_version("{\"a\": {\"version\": \"1\"}}", "2").is_none());
    }

    #[test]
    fn sets_manifest_versions_and_the_lock() {
        let t = std::env::temp_dir().join(format!("gm-release-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(t.join("crates/a")).unwrap();
        std::fs::write(t.join("crates/a/Cargo.toml"), "[package]\nname = \"a\"\nversion = \"0.1.0\" # the crate\nedition = \"2024\"\n\n[dependencies]\nserde = { version = \"1\" }\n").unwrap();
        std::fs::write(t.join("Cargo.toml"), "[workspace]\nmembers = [\"crates/a\"]\n").unwrap();
        // A lock left over in the crate's folder isn't the one Cargo reads.
        std::fs::write(
            t.join("crates/a/Cargo.lock"),
            "version = 4\n\n[[package]]\nname = \"a\"\nversion = \"0.0.9\"\n",
        )
        .unwrap();
        std::fs::write(t.join("Cargo.lock"), "version = 4\n\n[[package]]\nname = \"a\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"a\"\nversion = \"0.1.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n").unwrap();
        std::fs::write(t.join("package.json"), "{\n  \"version\": \"0.0.1\"\n}\n").unwrap();
        std::fs::write(t.join("notes.txt"), "v1\n").unwrap();
        let files = vec!["crates/a/Cargo.toml".to_string(), "package.json".to_string()];
        let set = set_versions(&t, &files, "0.2.0", true).unwrap();
        assert_eq!(
            set.iter().map(|s| (s.path.as_str(), s.was.as_str())).collect::<Vec<_>>(),
            [("crates/a/Cargo.toml", "0.1.0"), ("package.json", "0.0.1"), ("Cargo.lock", "0.1.0")]
        );
        assert!(std::fs::read_to_string(t.join("package.json")).unwrap().contains("0.0.1"), "a dry run writes nothing");
        set_versions(&t, &files, "0.2.0", false).unwrap();
        let toml = std::fs::read_to_string(t.join("crates/a/Cargo.toml")).unwrap();
        assert!(
            toml.contains("version = \"0.2.0\" # the crate") && toml.contains("serde = { version = \"1\" }"),
            "{toml}"
        );
        let lock = std::fs::read_to_string(t.join("Cargo.lock")).unwrap();
        assert_eq!(lock.matches("version = \"0.2.0\"").count(), 1, "only the local package: {lock}");
        assert!(set_versions(&t, &["notes.txt".to_string()], "1", true).is_err());
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn keeps_the_compare_links_current() {
        let c = "## [0.1.0] - 2026-12-16\n\n[Unreleased]: https://github.com/o/r/compare/v0.1.0...HEAD\n[0.1.0]: https://github.com/o/r/releases/tag/v0.1.0\n";
        let out = link_refs(c, "0.2.0", "v0.2.0");
        assert!(out.contains("[Unreleased]: https://github.com/o/r/compare/v0.2.0...HEAD\n[0.2.0]: https://github.com/o/r/compare/v0.1.0...v0.2.0\n[0.1.0]:"), "{out}");
        assert_eq!(link_refs("no links\n", "1.0.0", "v1.0.0"), "no links\n");
    }
}
