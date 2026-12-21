//! A release: the next version from the entries, and the entries folded into `CHANGELOG.md` under
//! it.

use std::path::Path;

use anyhow::{Result, bail};

use super::entries::entries;
use super::{Bump, DIR, Entry, FILE, Release, TYPES};

/// `x.y.z` from the newest `## [x.y.z]` heading.
pub fn current_version(changelog: &str) -> Option<(u64, u64, u64)> {
    changelog.lines().filter_map(|l| l.strip_prefix("## [")).filter_map(|l| l.split(']').next()).find_map(|v| {
        let mut p = v.trim_start_matches('v').split('.').map(|x| x.parse::<u64>().ok());
        Some((p.next()??, p.next()??, p.next().flatten().unwrap_or(0)))
    })
}

/// `x.y.z` in a tag or a manifest's version, without what surrounds it.
fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let v = v.trim().trim_start_matches('v').split(['-', '+']).next()?;
    let mut p = v.split('.').map(|x| x.parse::<u64>().ok());
    Some((p.next()??, p.next()??, p.next().flatten().unwrap_or(0)))
}

/// The version the project is at, and where it says so: the changelog's newest section, else the
/// newest release tag, else its manifest.
pub fn version_now(root: &Path, changelog: &str, s: &crate::release::Settings) -> Option<((u64, u64, u64), String)> {
    if let Some(v) = current_version(changelog) {
        return Some((v, FILE.into()));
    }
    if let Some(tag) = crate::release::last_tag(root, s) {
        let shape = crate::release::tag(s, "\0");
        let (before, after) = shape.split_once('\0').unwrap_or((&shape, ""));
        let v = tag.strip_prefix(before).and_then(|t| t.strip_suffix(after)).and_then(parse_version);
        if let Some(v) = v {
            return Some((v, format!("the tag {tag}")));
        }
    }
    let named = s.files.iter().map(String::as_str);
    named.chain(["package.json", "Cargo.toml", "pyproject.toml"]).find_map(|f| {
        let v = crate::release::version_in(&root.join(f))?;
        Some((parse_version(&v)?, f.to_string()))
    })
}

/// The next version for a bump. Before 1.0 a breaking change bumps the minor version.
pub fn next_version((ma, mi, pa): (u64, u64, u64), bump: Bump) -> (u64, u64, u64) {
    match bump {
        Bump::Major if ma == 0 => (0, mi + 1, 0),
        Bump::Major => (ma + 1, 0, 0),
        Bump::Minor if ma == 0 && mi == 0 => (0, 1, 0),
        Bump::Minor => (ma, mi + 1, 0),
        Bump::Patch => (ma, mi, pa + 1),
        Bump::None => (ma, mi, pa),
    }
}

pub(crate) fn today() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut tm) };
    format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}

const HEADER: &str = "# Changelog\n\nAll notable changes to this project are documented in this file.\n\nThe format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).\n\n## [Unreleased]\n";

/// The section a release adds.
pub fn render_section(version: &str, date: &str, entries: &[Entry]) -> String {
    let mut s = format!("## [{version}] - {date}\n");
    for t in TYPES {
        let of: Vec<&Entry> = entries.iter().filter(|e| e.kind == *t).collect();
        if of.is_empty() {
            continue;
        }
        let mut title = t.to_string();
        title[..1].make_ascii_uppercase();
        s.push_str(&format!("\n### {title}\n\n"));
        // Breaking first.
        let brk = |e: &&&Entry| e.breaking == Some(true);
        for e in of.iter().filter(brk).chain(of.iter().filter(|e| !brk(e))) {
            let scope = e.scope.as_deref().map(|s| format!("**{s}:** ")).unwrap_or_default();
            let brk = if e.breaking == Some(true) { "**Breaking:** " } else { "" };
            let mut lines = e.text.lines();
            s.push_str(&format!("- {brk}{scope}{}\n", lines.next().unwrap_or("")));
            for l in lines {
                s.push_str(&format!("  {l}\n"));
            }
        }
    }
    s
}

/// Fold the waiting entries into `CHANGELOG.md` under the next version (or `version`), and delete
/// them. With `dry_run`, only say what it would write.
pub fn release(root: &Path, version: Option<&str>, dry_run: bool) -> Result<Release> {
    let (es, bad) = entries(root);
    if !bad.is_empty() {
        bail!("fix these entries first:\n  {}", bad.join("\n  "));
    }
    if es.is_empty() {
        bail!("no entries in {DIR}: nothing to release");
    }
    let path = root.join(FILE);
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let bump = es.iter().map(Entry::bump).max().unwrap_or(Bump::Patch);
    let settings = crate::release::settings(root)?;
    let version = match version {
        Some(v) => v.trim_start_matches('v').to_string(),
        None => {
            let now = version_now(root, &existing, &settings).map_or((0, 0, 0), |(v, _)| v);
            let (a, b, c) = next_version(now, bump);
            format!("{a}.{b}.{c}")
        }
    };
    if existing.contains(&format!("## [{version}]")) {
        bail!("{FILE} already has a section for {version}");
    }
    let tag = crate::release::tag(&settings, &version);
    // Every version file must take the version before anything is written.
    let files = crate::release::set_versions(root, &settings.files, &version, true)?;
    let commits = crate::release::commits(root, &settings);
    let notes = commits.as_ref().map(|c| crate::release::disagreements(c, bump)).unwrap_or_default();
    let section = render_section(&version, &today(), &es);
    if !dry_run {
        let base = if existing.trim().is_empty() { HEADER.to_string() } else { existing };
        let out = match base.find("## [Unreleased]") {
            Some(i) => {
                // After the Unreleased heading and anything written under it by hand.
                let end = base[i + 1..].find("\n## [").map(|j| i + 1 + j + 1).unwrap_or(base.len());
                format!("{}\n\n{section}\n{}", base[..end].trim_end(), &base[end..])
            }
            None => match base.find("\n## [") {
                Some(i) => format!("{}\n\n{section}\n{}", base[..i].trim_end(), &base[i + 1..]),
                None => format!("{}\n\n{section}", base.trim_end()),
            },
        };
        let out = crate::release::link_refs(&(out.trim_end().to_string() + "\n"), &version, &tag);
        std::fs::write(&path, out)?;
        crate::release::set_versions(root, &settings.files, &version, false)?;
        for e in &es {
            let _ = std::fs::remove_file(root.join(DIR).join(format!("{}.md", e.id)));
        }
    }
    Ok(Release { version, tag, bump, section, entries: es.len(), written: !dry_run, files, commits, notes })
}
