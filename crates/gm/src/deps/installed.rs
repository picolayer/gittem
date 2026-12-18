//! Licenses from locally installed package metadata: Python virtualenvs, node_modules, the
//! Cargo registry, the Go module cache and the NuGet cache. Nothing is looked up online here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::lockfiles::pep503;
use crate::licenses;

pub(super) fn python_licenses(dir: &Path, into: &mut HashMap<String, String>) {
    for venv in [".venv", "venv"] {
        let lib = dir.join(venv).join("lib");
        let Ok(pys) = std::fs::read_dir(&lib) else { continue };
        for py in pys.flatten() {
            let sp = py.path().join("site-packages");
            let Ok(entries) = std::fs::read_dir(&sp) else { continue };
            for e in entries.flatten() {
                let f = e.file_name().to_string_lossy().to_string();
                let Some(stem) = f.strip_suffix(".dist-info") else { continue };
                let Some((name, version)) = stem.rsplit_once('-') else { continue };
                let Ok(meta) = std::fs::read_to_string(e.path().join("METADATA")) else { continue };
                if let Some(l) = python_metadata_license(&meta, &e.path()) {
                    into.insert(format!("{}@{version}", pep503(name)), l);
                }
            }
        }
    }
}

fn python_metadata_license(meta: &str, dist_info: &Path) -> Option<String> {
    let header = meta.split("\n\n").next().unwrap_or(meta);
    let field = |k: &str| header.lines().find_map(|l| l.strip_prefix(k)).map(|s| s.trim().to_string());
    if let Some(l) = field("License-Expression:").and_then(|l| licenses::normalize(&l)) {
        return Some(l);
    }
    let classifiers: Vec<String> = header
        .lines()
        .filter_map(|l| l.strip_prefix("Classifier: License :: "))
        .filter_map(|c| licenses::normalize(&format!("License :: {c}")))
        .collect();
    if let Some(l) = field("License:").filter(|l| l.len() < 100).and_then(|l| licenses::normalize(&l)) {
        return Some(l);
    }
    if !classifiers.is_empty() {
        let mut c = classifiers;
        c.dedup();
        return Some(c.join(" OR "));
    }
    // License-File: in the dist-info's licenses/ dir, or a free-text License: field.
    for lf in header.lines().filter_map(|l| l.strip_prefix("License-File:")) {
        let lf = lf.trim();
        for p in [dist_info.join("licenses").join(lf), dist_info.join(lf)] {
            if let Some(l) = std::fs::read_to_string(&p).ok().and_then(|t| licenses::detect_text(&t)) {
                return Some(l);
            }
        }
    }
    field("License:").and_then(|l| licenses::normalize(&l))
}

pub(super) fn npm_license(dir: &Path, name: &str, version: &str) -> Option<String> {
    let flat = name.replace('/', "+");
    let candidates = [
        dir.join("node_modules").join(name).join("package.json"),
        dir.join("node_modules/.pnpm")
            .join(format!("{flat}@{version}"))
            .join("node_modules")
            .join(name)
            .join("package.json"),
    ];
    for c in candidates {
        let Ok(t) = std::fs::read_to_string(&c) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
        if v["version"].as_str().is_some_and(|x| x != version) {
            continue;
        }
        let l = v["license"]
            .as_str()
            .map(String::from)
            .or_else(|| v["license"]["type"].as_str().map(String::from))
            .or_else(|| {
                v["licenses"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|x| x["type"].as_str()).collect::<Vec<_>>().join(" OR "))
            });
        if let Some(l) = l.and_then(|l| licenses::normalize(&l)) {
            return Some(l);
        }
    }
    None
}

pub(super) fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

pub(super) fn cargo_license(registry_src: &[PathBuf], name: &str, version: &str) -> Option<String> {
    for d in registry_src {
        let p = d.join(format!("{name}-{version}")).join("Cargo.toml");
        if let Ok(Ok(t)) = std::fs::read_to_string(&p).map(|s| s.parse::<toml::Table>())
            && let Some(l) =
                t.get("package").and_then(|p| p.get("license")).and_then(|l| l.as_str()).and_then(licenses::normalize)
        {
            return Some(l);
        }
    }
    None
}

pub(super) fn go_license(name: &str, version: &str) -> Option<String> {
    let gopath = std::env::var_os("GOPATH").map(PathBuf::from).unwrap_or_else(|| home().join("go"));
    // Module cache escapes upper-case letters as !lower.
    let esc: String = name
        .chars()
        .map(|c| if c.is_ascii_uppercase() { format!("!{}", c.to_ascii_lowercase()) } else { c.to_string() })
        .collect();
    let dir = gopath.join("pkg/mod").join(format!("{esc}@{version}"));
    for f in ["LICENSE", "LICENSE.md", "LICENSE.txt", "COPYING", "LICENCE"] {
        if let Some(l) = std::fs::read_to_string(dir.join(f)).ok().and_then(|t| licenses::detect_text(&t)) {
            return Some(l);
        }
    }
    None
}

pub(super) fn nuget_license(name: &str, version: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let p = home().join(".nuget/packages").join(&lower).join(version).join(format!("{lower}.nuspec"));
    let t = std::fs::read_to_string(p).ok()?;
    let start = t.find("<license type=\"expression\">")? + "<license type=\"expression\">".len();
    let end = t[start..].find("</license>")? + start;
    licenses::normalize(&t[start..end])
}
